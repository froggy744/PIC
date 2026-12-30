//! Sidebar section heights (#296): what the user chose for the Library,
//! Albums and Shared sections, and which divider positions show that choice.
//!
//! Library shows all its rows until its divider is dragged; Albums and Shared keep the height the
//! user dragged them to, and Folders takes whatever is left. GTK's own
//! `GtkPaned` clamping does the squeezing in a short window: the Albums
//! divider is applied first and the Folders|Shared divider second, so Folders
//! gives way down to its minimum, then Shared, then Albums. A squeeze is only
//! what is shown; the saved heights change only when a divider drag ends (or
//! on an explicit Reveal All), so a taller window brings the choice back.

/// Saved heights above this are treated as this (an 8K-tall display).
pub(crate) const MAX_SECTION_HEIGHT: i32 = 4320;

/// The section heights the user chose, in pixels of rows below each heading.
/// `None` means nothing was chosen yet; the section opens at its default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SectionHeights {
    pub(crate) library: Option<i32>,
    pub(crate) albums: Option<i32>,
    pub(crate) shared: Option<i32>,
}

/// Which sections are expanded (rows shown) or collapsed to their heading.
/// Collapsing never touches [`SectionHeights`]: expanding returns to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SectionsOpen {
    pub(crate) library: bool,
    pub(crate) albums: bool,
    pub(crate) folders: bool,
    pub(crate) shared: bool,
}

impl Default for SectionsOpen {
    fn default() -> Self {
        Self {
            library: true,
            albums: true,
            folders: true,
            shared: true,
        }
    }
}

/// One of the three section dividers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Divider {
    /// Below Library: the Library rows height.
    Library,
    /// Below Albums: the position is the Albums rows height.
    Albums,
    /// Above Shared: the Shared rows height is measured from the bottom.
    Shared,
}

/// What the adapter measured for one layout pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaneSpace {
    /// Albums is visible and expanded (its pane is attached).
    pub(crate) albums_open: bool,
    /// Folders is visible and expanded (its pane is attached).
    pub(crate) folders_open: bool,
    /// Shared is visible (its section is shown below Folders).
    pub(crate) shared_visible: bool,
    /// Shared's rows are expanded.
    pub(crate) shared_expanded: bool,
    /// Rows height for each section when nothing is saved.
    pub(crate) albums_default: i32,
    pub(crate) shared_default: i32,
    /// `GtkPaned::max-position` of the Folders|Shared divider: where Shared
    /// shows only its heading.
    pub(crate) folder_share_max: i32,
}

/// The divider positions to ask GTK for. `None` leaves a divider alone: its
/// pane is detached or hidden, so it has no position worth setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PanePositions {
    pub(crate) albums: Option<i32>,
    pub(crate) folder_share: Option<i32>,
}

impl SectionHeights {
    /// Saved values as loaded from settings, kept to a sane range.
    pub(crate) fn saved(albums: Option<i32>, shared: Option<i32>) -> Self {
        Self {
            albums: albums.map(clamp_height),
            // Clicks used to save 0 by mistake; hiding Shared is collapsing it.
            shared: shared.map(clamp_height).filter(|height| *height > 0),
            ..Self::default()
        }
    }

    /// The same, with Library's saved height.
    pub(crate) fn with_library(self, library: Option<i32>) -> Self {
        Self {
            library: library.map(clamp_height),
            ..self
        }
    }

    /// The least and the natural height Library's rows ask for; `all_rows` is
    /// what shows them all. Room below the last row gives way in a short
    /// window; the rows themselves do not.
    pub(crate) fn library_request(self, all_rows: i32) -> (i32, i32) {
        let height = self.library.unwrap_or(all_rows);
        (height.min(all_rows), height)
    }

    /// The user double-clicked `divider`: the section above it shows all its
    /// `rows` and nothing more. Above Shared that is Folders, so Shared gets
    /// what is left of `room`. Library goes back to showing all its rows,
    /// also when it gets more of them.
    pub(crate) fn fitted(self, divider: Divider, rows: i32, room: i32) -> Self {
        match divider {
            Divider::Library => self.with_library(None),
            Divider::Albums => self.with(divider, rows),
            Divider::Shared => self.with(divider, room.saturating_sub(rows)),
        }
    }

    /// Reveal All in Library or Albums, the section above `divider`: all its
    /// `rows` show. It never gets smaller, and Library goes back to following
    /// its rows.
    pub(crate) fn revealed(self, divider: Divider, rows: i32) -> Self {
        let saved = match divider {
            Divider::Library => self.library.unwrap_or(rows),
            Divider::Albums => self.albums.unwrap_or(0),
            // Shared rests at the bottom: see `SharedNow`.
            Divider::Shared => return self,
        };
        match divider {
            _ if saved >= rows => self,
            Divider::Library => self.with_library(None),
            _ => self.with(divider, rows),
        }
    }

    /// These heights with `height` for the section `divider` sizes.
    pub(crate) fn with(self, divider: Divider, height: i32) -> Self {
        self.chosen(divider, height).unwrap_or(self)
    }

    /// The positions that show these heights in `space`. GTK clamps each
    /// position to the room it has, which never changes what is saved.
    pub(crate) fn positions(self, space: PaneSpace) -> PanePositions {
        let albums = space
            .albums_open
            .then(|| self.albums.unwrap_or(space.albums_default).max(0));
        let folder_share = (space.folders_open && space.shared_visible).then(|| {
            let shared = if space.shared_expanded {
                self.shared.unwrap_or(space.shared_default).max(0)
            } else {
                0
            };
            space.folder_share_max.saturating_sub(shared).max(0)
        });
        PanePositions {
            albums,
            folder_share,
        }
    }

    /// A drag of `divider` ended at `to`, having started at `from`.
    /// `max_position` is that divider's `GtkPaned::max-position`. Returns the
    /// new heights to save, or `None` when nothing changed (a click on the
    /// pane without moving the divider is not a choice).
    pub(crate) fn dragged(
        self,
        divider: Divider,
        from: i32,
        to: i32,
        max_position: i32,
    ) -> Option<Self> {
        if from == to {
            return None;
        }
        let height = match divider {
            Divider::Library | Divider::Albums => to,
            Divider::Shared => max_position.saturating_sub(to),
        };
        self.chosen(divider, height)
    }

    /// The user chose `height` for the section above (Albums) or below
    /// (Shared) `divider` some other way, such as Reveal All. Returns the new
    /// heights to save, or `None` when nothing changed.
    pub(crate) fn chosen(self, divider: Divider, height: i32) -> Option<Self> {
        let height = Some(clamp_height(height));
        let next = match divider {
            Divider::Library => Self {
                library: height,
                ..self
            },
            Divider::Albums => Self {
                albums: height,
                ..self
            },
            Divider::Shared => Self {
                shared: height,
                ..self
            },
        };
        (next != self).then_some(next)
    }
}

/// What Folders and Shared, which share `room`, have to show. Shared rests at
/// the height the user chose, small, and is only taller while it is in use:
/// what these return is shown, never saved.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SharedNow {
    /// Shared's height when it is not in use.
    pub(crate) rest: i32,
    pub(crate) shared_rows: i32,
    pub(crate) folder_rows: i32,
    pub(crate) room: i32,
}

impl SharedNow {
    /// With a share's branch open Shared shows its rows. Folders gives up what
    /// it does not need, and keeps half the room when it needs more. `None`:
    /// its own height is enough.
    pub(crate) fn in_use(self) -> Option<i32> {
        let kept = self.folder_rows.min(self.room / 2);
        self.taller(self.shared_rows.min(self.room - kept))
    }

    /// Reveal All in Shared: all its rows, as far as there is room.
    pub(crate) fn revealed(self) -> Option<i32> {
        self.taller(self.shared_rows.min(self.room))
    }

    /// Reveal All in Folders: Shared, now `shown` high, gives way for the
    /// folder rows, but not below `least`.
    pub(crate) fn gives_way(self, shown: i32, least: i32) -> i32 {
        shown.min((self.room - self.folder_rows).max(least))
    }

    fn taller(self, height: i32) -> Option<i32> {
        (height > self.rest).then_some(height)
    }
}

fn clamp_height(height: i32) -> i32 {
    height.clamp(0, MAX_SECTION_HEIGHT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_space() -> PaneSpace {
        PaneSpace {
            albums_open: true,
            folders_open: true,
            shared_visible: true,
            shared_expanded: true,
            albums_default: 150,
            shared_default: 90,
            folder_share_max: 500,
        }
    }

    #[test]
    fn nothing_saved_opens_each_section_at_its_default() {
        let positions = SectionHeights::default().positions(open_space());
        assert_eq!(
            positions,
            PanePositions {
                albums: Some(150),
                folder_share: Some(500 - 90),
            }
        );
    }

    #[test]
    fn saved_heights_win_over_defaults() {
        let heights = SectionHeights::saved(Some(220), Some(40));
        let positions = heights.positions(open_space());
        assert_eq!(positions.albums, Some(220));
        assert_eq!(positions.folder_share, Some(460));
    }

    #[test]
    fn library_asks_for_all_its_rows_until_it_is_dragged() {
        let heights = SectionHeights::saved(Some(200), None);
        let cases = [
            (None, (210, 210)),
            (Some(90), (90, 90)),
            (Some(280), (210, 280)),
        ];
        for (library, expected) in cases {
            let heights = heights.with_library(library);
            assert_eq!(heights.library_request(210), expected, "{library:?}");
        }
    }

    #[test]
    fn reveal_all_shows_every_row_and_never_shrinks_a_section() {
        let heights = SectionHeights::saved(Some(100), Some(80)).with_library(Some(90));
        let cases = [
            (Divider::Library, 210, heights.with_library(None)),
            (Divider::Library, 60, heights),
            (Divider::Albums, 300, heights.with(Divider::Albums, 300)),
            (Divider::Albums, 40, heights),
        ];
        for (divider, rows, expected) in cases {
            assert_eq!(
                heights.revealed(divider, rows),
                expected,
                "{divider:?} {rows}"
            );
        }
    }

    #[test]
    fn shared_grows_while_it_is_used_and_rests_small() {
        let now = |shared_rows, folder_rows| SharedNow {
            rest: 80,
            shared_rows,
            folder_rows,
            room: 400,
        };
        // Its rows, Folders' rows, then Shared in use and after Reveal All.
        for (shared, folders, in_use, revealed) in [
            (60, 100, None, None),
            (200, 100, Some(200), Some(200)),
            (900, 100, Some(300), Some(400)),
            (900, 900, Some(200), Some(400)),
        ] {
            let now = now(shared, folders);
            assert_eq!(now.in_use(), in_use, "{shared} {folders}");
            assert_eq!(now.revealed(), revealed, "{shared} {folders}");
        }
        assert_eq!(now(900, 100).gives_way(400, 90), 300);
        assert_eq!(now(900, 900).gives_way(400, 90), 90);
        assert_eq!(now(900, 900).gives_way(70, 90), 70);
    }

    #[test]
    fn a_saved_shared_height_of_nothing_is_no_choice() {
        assert_eq!(SectionHeights::saved(None, Some(0)).shared, None);
        assert_eq!(SectionHeights::saved(None, Some(40)).shared, Some(40));
    }

    #[test]
    fn a_double_click_fits_the_section_above_the_divider() {
        let heights = SectionHeights::saved(Some(200), Some(80)).with_library(Some(300));
        let cases = [
            (Divider::Library, 210, heights.with_library(None)),
            (
                Divider::Albums,
                120,
                SectionHeights {
                    albums: Some(120),
                    ..heights
                },
            ),
            (
                Divider::Shared,
                350,
                SectionHeights {
                    shared: Some(150),
                    ..heights
                },
            ),
            (
                Divider::Shared,
                900,
                SectionHeights {
                    shared: Some(0),
                    ..heights
                },
            ),
        ];
        for (divider, rows, expected) in cases {
            assert_eq!(
                heights.fitted(divider, rows, 500),
                expected,
                "{divider:?} {rows}"
            );
        }
    }

    #[test]
    fn shared_stays_anchored_to_the_bottom_as_folders_absorbs_space() {
        let heights = SectionHeights::saved(None, Some(120));
        for max in [300, 500, 900] {
            let space = PaneSpace {
                folder_share_max: max,
                ..open_space()
            };
            assert_eq!(heights.positions(space).folder_share, Some(max - 120));
        }
    }

    #[test]
    fn a_squeeze_asks_for_zero_folders_rows_and_lets_gtk_clamp() {
        // Folders' own minimum is GTK's min-position; the request never
        // goes negative and the saved height is untouched.
        let heights = SectionHeights::saved(None, Some(400));
        let space = PaneSpace {
            folder_share_max: 250,
            ..open_space()
        };
        assert_eq!(heights.positions(space).folder_share, Some(0));
        assert_eq!(heights.shared, Some(400));
    }

    #[test]
    fn collapsed_shared_shows_only_its_heading_and_keeps_its_height() {
        let heights = SectionHeights::saved(None, Some(120));
        let space = PaneSpace {
            shared_expanded: false,
            ..open_space()
        };
        assert_eq!(heights.positions(space).folder_share, Some(500));
        assert_eq!(heights.shared, Some(120));
    }

    #[test]
    fn detached_or_hidden_panes_are_left_alone() {
        let heights = SectionHeights::saved(Some(200), Some(100));
        let cases = [
            (
                PaneSpace {
                    albums_open: false,
                    ..open_space()
                },
                PanePositions {
                    albums: None,
                    folder_share: Some(400),
                },
            ),
            (
                PaneSpace {
                    folders_open: false,
                    ..open_space()
                },
                PanePositions {
                    albums: Some(200),
                    folder_share: None,
                },
            ),
            (
                PaneSpace {
                    shared_visible: false,
                    ..open_space()
                },
                PanePositions {
                    albums: Some(200),
                    folder_share: None,
                },
            ),
        ];
        for (space, expected) in cases {
            assert_eq!(heights.positions(space), expected, "{space:?}");
        }
    }

    #[test]
    fn a_drag_saves_the_section_height_it_ended_at() {
        let heights = SectionHeights::default();
        assert_eq!(
            heights.dragged(Divider::Albums, 150, 230, 600),
            Some(SectionHeights {
                library: None,
                albums: Some(230),
                shared: None,
            })
        );
        assert_eq!(
            heights.dragged(Divider::Shared, 410, 350, 500),
            Some(SectionHeights {
                library: None,
                albums: None,
                shared: Some(150),
            })
        );
    }

    #[test]
    fn a_press_without_movement_saves_nothing() {
        let heights = SectionHeights::saved(Some(200), None);
        assert_eq!(heights.dragged(Divider::Albums, 180, 180, 600), None);
        assert_eq!(heights.dragged(Divider::Shared, 300, 300, 500), None);
    }

    #[test]
    fn a_drag_back_to_the_saved_height_changes_nothing() {
        let heights = SectionHeights::saved(Some(200), None);
        assert_eq!(heights.dragged(Divider::Albums, 260, 200, 600), None);
    }

    #[test]
    fn a_drag_changes_only_its_own_section() {
        let heights = SectionHeights::saved(Some(200), Some(80));
        let next = heights.dragged(Divider::Shared, 420, 400, 500).unwrap();
        assert_eq!(next.albums, Some(200));
        assert_eq!(next.shared, Some(100));
    }

    #[test]
    fn reveal_all_is_a_choice() {
        let heights = SectionHeights::saved(Some(120), Some(80));
        assert_eq!(
            heights.chosen(Divider::Albums, 340),
            Some(SectionHeights::saved(Some(340), Some(80)))
        );
        assert_eq!(heights.chosen(Divider::Albums, 120), None);
    }

    #[test]
    fn saved_and_chosen_heights_are_clamped() {
        assert_eq!(
            SectionHeights::saved(Some(-5), Some(99_999)),
            SectionHeights {
                library: None,
                albums: Some(0),
                shared: Some(MAX_SECTION_HEIGHT),
            }
        );
        assert_eq!(
            SectionHeights::default()
                .dragged(Divider::Shared, 100, 700, 500)
                .unwrap()
                .shared,
            Some(0)
        );
    }
}
