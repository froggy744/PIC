//! Zoom settle: how a thumbnail eases to its new size after a zoom step.
//!
//! The new tile size, columns and positions are in place at once; only the
//! scale each image is painted at moves, from the size it had on screen to 1.
//! Positions are never interpolated: that made thumbnails fly.
//! This is plain data; the surfaces own the frame callback and the tiles.

use std::cell::Cell;
use std::cmp::Ordering;

const SETTLE_US: i64 = 180_000;
/// Thumbnails that join or leave with a column settle a little longer.
const COLUMN_SETTLE_US: i64 = 220_000;
const COLUMN_GROW_START: f32 = 0.88;
const COLUMN_SHRINK_START: f32 = 1.12;
/// The walls start 3% oversize in either direction: the image is clipped to
/// its cell, so no background shows.
const WALL_START: f32 = 1.03;

pub(super) struct ZoomSettle {
    /// The new tile width; 1 in a wall, where every tile has the same scale.
    to_width: f32,
    /// Where a thumbnail without a size of its own from before starts.
    start: f32,
    columns_changed: bool,
    started: Cell<Option<i64>>,
}

impl ZoomSettle {
    /// A Grid step between two tile widths and column counts.
    pub(super) fn grid(from_width: i32, to_width: i32, from_columns: u32, to_columns: u32) -> Self {
        let to_width = to_width.max(1) as f32;
        Self {
            to_width,
            start: match to_columns.cmp(&from_columns) {
                Ordering::Greater => COLUMN_GROW_START,
                Ordering::Less => COLUMN_SHRINK_START,
                Ordering::Equal => start_scale(from_width.max(1) as f32, to_width),
            },
            columns_changed: from_columns != to_columns,
            started: Cell::new(None),
        }
    }

    /// A step in a wall layout. `current` is the scale of a settle still
    /// under way, which a burst of steps goes on from.
    pub(super) fn wall(current: Option<f32>) -> Self {
        Self {
            to_width: 1.0,
            start: current.unwrap_or(WALL_START),
            columns_changed: false,
            started: Cell::new(None),
        }
    }

    pub(super) fn columns_changed(&self) -> bool {
        self.columns_changed
    }

    /// The time since the first frame that asked, for a frame clock's time.
    pub(super) fn elapsed(&self, frame_time: i64) -> i64 {
        let started = self.started.get().unwrap_or(frame_time);
        self.started.set(Some(started));
        frame_time.saturating_sub(started)
    }

    /// The scale to paint a thumbnail at. `old_px` is the width it had on
    /// screen before the step, if it was there.
    pub(super) fn scale(&self, old_px: Option<f32>, elapsed: i64) -> f32 {
        let (start, duration) = match old_px {
            Some(px) => (start_scale(px, self.to_width), SETTLE_US),
            None if self.columns_changed => (self.start, COLUMN_SETTLE_US),
            None => (self.start, SETTLE_US),
        };
        // Exactly 1 at the end, not a rounding error beside it.
        if elapsed >= duration {
            return 1.0;
        }
        let t = elapsed as f64 / duration as f64;
        start + (1.0 - start) * ease_in_out_cubic(t) as f32
    }

    pub(super) fn finished(&self, elapsed: i64) -> bool {
        elapsed >= self.duration()
    }

    pub(super) fn duration(&self) -> i64 {
        if self.columns_changed {
            COLUMN_SETTLE_US
        } else {
            SETTLE_US
        }
    }
}

/// The scale that keeps an image `old_px` wide its size in a new cell.
fn start_scale(old_px: f32, to_width: f32) -> f32 {
    (old_px / to_width).clamp(0.25, 4.0)
}

fn ease_in_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_zoom_starts_at_the_size_on_screen_and_ends_at_its_own() {
        let same = || ZoomSettle::grid(100, 200, 5, 5);
        let grow = || ZoomSettle::grid(200, 100, 5, 9);
        let shrink = || ZoomSettle::grid(100, 200, 9, 5);
        // Halfway through its time a thumbnail is halfway; a quarter through,
        // 1/16 of the way: it starts and stops gently.
        for (name, settle, old_px, scales, duration) in [
            (
                "same columns",
                same(),
                None,
                [0.5, 0.531_25, 0.75, 1.0],
                180_000,
            ),
            (
                "seen before",
                same(),
                Some(150.0),
                [0.75, 0.765_625, 0.875, 1.0],
                180_000,
            ),
            (
                "new column",
                grow(),
                None,
                [0.88, 0.8875, 0.94, 1.0],
                220_000,
            ),
            (
                "lost column",
                shrink(),
                None,
                [1.12, 1.1125, 1.06, 1.0],
                220_000,
            ),
            (
                "extreme step",
                same(),
                Some(4000.0),
                [4.0, 3.8125, 2.5, 1.0],
                180_000,
            ),
            (
                "wall",
                ZoomSettle::wall(None),
                None,
                [1.03, 1.028_125, 1.015, 1.0],
                180_000,
            ),
            (
                "wall burst",
                ZoomSettle::wall(Some(1.01)),
                None,
                [1.01, 1.009_375, 1.005, 1.0],
                180_000,
            ),
        ] {
            for (quarter, expected) in [0, 1, 2, 4].into_iter().zip(scales) {
                let scale = settle.scale(old_px, duration * quarter / 4);
                assert!(
                    (scale - expected).abs() < 1e-5,
                    "{name} at {quarter}/4: {scale}"
                );
            }
        }
    }

    #[test]
    fn a_settle_ends_with_its_last_thumbnail() {
        for (settle, last) in [
            (ZoomSettle::grid(100, 200, 5, 5), 180_000),
            (ZoomSettle::grid(100, 200, 9, 5), 220_000),
            (ZoomSettle::wall(None), 180_000),
        ] {
            assert_eq!(settle.elapsed(1_000), 0, "time starts at the first frame");
            assert!(!settle.finished(settle.elapsed(999 + last)));
            assert!(settle.finished(settle.elapsed(1_000 + last)));
        }
    }
}
