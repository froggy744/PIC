//! Sidebar section heights (#296): what the user chose for the Albums and
//! Shared sections, and which native divider positions show that choice.
//!
//! Library keeps its natural height, Albums and Shared keep the height the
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

/// One of the two section dividers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Divider {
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
            shared: shared.map(clamp_height),
        }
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
            Divider::Albums => to,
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
                albums: Some(230),
                shared: None,
            })
        );
        assert_eq!(
            heights.dragged(Divider::Shared, 410, 350, 500),
            Some(SectionHeights {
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
