//! The one highlight that glides between the rows of a menu or a sidebar
//! list: where it is and how far it has faded in, from plain values.
//! `row_glide` draws it.

use crate::spring::Spring;

/// How fast the highlight follows, per second. Higher is quicker.
const FOLLOW: f64 = 26.0;
/// How fast it fades in, and out, as `FOLLOW`: with a soft start, all there
/// after about a quarter of a second, and gone a little later than that.
const FADE_IN: f64 = 18.0;
const FADE_OUT: f64 = 13.0;
/// The fades run in percent: a spring has arrived when it is within a quarter.
const FULL: f64 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) top: f64,
    pub(crate) height: f64,
}

/// What to draw now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shown {
    pub(crate) top: f64,
    pub(crate) height: f64,
    pub(crate) opacity: f64,
}

#[derive(Clone, Copy, Debug)]
struct Place {
    top: Spring,
    height: Spring,
    /// In percent.
    opacity: Spring,
}

#[derive(Debug, Default)]
pub(crate) struct RowHighlight {
    /// The row to be on. None: fading out.
    goal: Option<Row>,
    place: Option<Place>,
}

impl RowHighlight {
    /// Go to `row`; None leaves. A highlight that is not shown yet appears on
    /// the row itself.
    pub(crate) fn go(&mut self, row: Option<Row>) {
        self.goal = row;
        if let (Some(row), None) = (row, self.place) {
            self.place = Some(Place {
                top: Spring::at(row.top),
                height: Spring::at(row.height),
                opacity: Spring::at(0.0),
            });
        }
    }

    /// `seconds` later. Without `animate` it is at its goal at once. True
    /// while there is more to move.
    pub(crate) fn step(&mut self, seconds: f64, animate: bool) -> bool {
        let Some(place) = &mut self.place else {
            return false;
        };
        if !animate {
            self.place = self.goal.map(|row| Place {
                top: Spring::at(row.top),
                height: Spring::at(row.height),
                opacity: Spring::at(FULL),
            });
            return false;
        }
        let Some(row) = self.goal else {
            let gone = place.opacity.step(0.0, seconds, FADE_OUT);
            if gone {
                self.place = None;
            }
            return !gone;
        };
        let mut arrived = place.top.step(row.top, seconds, FOLLOW);
        arrived &= place.height.step(row.height, seconds, FOLLOW);
        arrived &= place.opacity.step(FULL, seconds, FADE_IN);
        !arrived
    }

    pub(crate) fn shown(&self) -> Option<Shown> {
        self.place.map(|place| Shown {
            top: place.top.value,
            height: place.height.value,
            opacity: (place.opacity.value / FULL).clamp(0.0, 1.0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f64 = 1.0 / 60.0;
    const FIRST: Row = Row {
        top: 0.0,
        height: 32.0,
    };
    const THIRD: Row = Row {
        top: 64.0,
        height: 40.0,
    };

    fn settle(highlight: &mut RowHighlight) -> usize {
        (1..600)
            .find(|_| !highlight.step(FRAME, true))
            .expect("it never settles")
    }

    #[test]
    fn it_appears_on_the_row_and_glides_to_the_next() {
        let mut highlight = RowHighlight::default();
        assert_eq!(highlight.shown(), None);
        highlight.go(Some(THIRD));
        highlight.step(FRAME, true);
        let shown = highlight.shown().unwrap();
        assert_eq!(shown.top, 64.0, "it flew in");
        assert!(
            shown.opacity > 0.0 && shown.opacity < 0.1,
            "it starts softly: {}",
            shown.opacity
        );
        settle(&mut highlight);
        assert_eq!(highlight.shown().unwrap().opacity, 1.0);

        highlight.go(Some(FIRST));
        let mut last = 64.0;
        while highlight.step(FRAME, true) {
            let top = highlight.shown().unwrap().top;
            assert!(top <= last && top >= 0.0, "{last} then {top}");
            last = top;
        }
        assert_eq!(
            highlight.shown(),
            Some(Shown {
                top: 0.0,
                height: 32.0,
                opacity: 1.0,
            })
        );
    }

    #[test]
    fn it_fades_out_where_it_is_and_slower_than_it_came() {
        let mut highlight = RowHighlight::default();
        highlight.go(Some(THIRD));
        let arriving = settle(&mut highlight);
        highlight.go(None);
        highlight.step(FRAME, true);
        assert_eq!(highlight.shown().unwrap().top, 64.0);
        assert!(settle(&mut highlight) > arriving);
        assert_eq!(highlight.shown(), None);
    }

    #[test]
    fn without_animations_it_jumps() {
        let mut highlight = RowHighlight::default();
        highlight.go(Some(FIRST));
        assert!(!highlight.step(FRAME, false));
        assert_eq!(highlight.shown().unwrap().opacity, 1.0);
        highlight.go(Some(THIRD));
        assert!(!highlight.step(FRAME, false));
        assert_eq!(highlight.shown().unwrap().top, 64.0);
        highlight.go(None);
        assert!(!highlight.step(FRAME, false));
        assert_eq!(highlight.shown(), None);
    }
}
