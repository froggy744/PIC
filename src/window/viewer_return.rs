//! Viewer return: where the gallery lands when the viewer closes
//! (candidate 86).
//!
//! Two routes. A photo opened from search results, or a search typed over
//! the viewer and left half way (issue #268), returns to the viewed photo's
//! folder: the gallery navigates there while the viewer still covers it, and
//! the viewer's close waits until the folder has revealed the photo. Every
//! other close restores the gallery's activated photo and viewport: during
//! the close animation when it can (the close is then *prepared*), else
//! 25 ms after the viewer has gone, unless something newer happened by then.
//!
//! [`ViewerReturn`] is the reducer behind both routes. It never touches GTK;
//! `window::viewer_return_widgets` is its adapter on the lightbox's close
//! hooks, and the folder navigation in `layout.rs` reports to it.

/// The viewed photo as the close sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ViewedPhoto {
    pub(super) id: i64,
    pub(super) folder_id: i64,
}

/// What to do while the close animation runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClosePlan {
    /// No photo is shown: nothing to stage.
    Nothing,
    /// Return to the photo's folder. Call the navigation, then
    /// [`ViewerReturn::folder_navigation_started`].
    NavigateToFolder { folder_id: i64, photo_id: i64 },
    /// Restore the gallery's activated photo. Report the result to
    /// [`ViewerReturn::restore_requested`].
    RestoreActivated { photo_id: i64 },
}

/// What to do once the viewer is hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HiddenPlan {
    /// The close animation already staged selection, viewport and focus;
    /// restoring again would make a second movement.
    AlreadyRestored,
    /// Restore after a short delay, if [`ViewerReturn::restore_still_due`]
    /// still holds for this ticket then.
    RestoreLater(RestoreTicket),
}

/// Identifies one hide of the viewer. A later show or hide outdates it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RestoreTicket {
    generation: u64,
}

/// What the window looks like when a delayed restore comes due.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct RestoreFacts {
    /// The viewer is shown again, or gone.
    pub(super) viewer_visible: bool,
    /// The sidebar destination is not the one at close.
    pub(super) filter_changed: bool,
    /// The search text is not the one at close.
    pub(super) query_changed: bool,
    /// The search entry has focus: the user closed the viewer to type.
    pub(super) search_focused: bool,
}

#[derive(Debug, Default)]
pub(super) struct ViewerReturn {
    /// The next close returns to the viewed photo's folder.
    folder_on_close: bool,
    /// The close waits until the folder navigation revealed the photo.
    close_waiting: bool,
    /// The folder navigation is running for the close: it must not close
    /// the viewer it is preparing.
    navigating_for_close: bool,
    /// The close animation staged the gallery's return.
    prepared: bool,
    /// Bumped by every show and hide of the viewer.
    generation: u64,
}

impl ViewerReturn {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// The search text was cleared because the viewer took over from it: a
    /// result was opened, or the viewer is closing over a typed search.
    pub(super) fn search_cleared_for_viewer(&mut self) {
        self.folder_on_close = true;
    }

    /// The close animation starts. `photo` is the photo the viewer shows.
    pub(super) fn prepare_close(&mut self, photo: Option<ViewedPhoto>) -> ClosePlan {
        self.prepared = false;
        let Some(photo) = photo else {
            return ClosePlan::Nothing;
        };
        if std::mem::take(&mut self.folder_on_close) && photo.folder_id > 0 {
            self.close_waiting = true;
            self.navigating_for_close = true;
            return ClosePlan::NavigateToFolder {
                folder_id: photo.folder_id,
                photo_id: photo.id,
            };
        }
        ClosePlan::RestoreActivated { photo_id: photo.id }
    }

    /// The folder navigation of a [`ClosePlan::NavigateToFolder`] has
    /// started; the gallery is prepared.
    pub(super) fn folder_navigation_started(&mut self) {
        self.navigating_for_close = false;
        self.prepared = true;
    }

    /// The restore of a [`ClosePlan::RestoreActivated`] was requested;
    /// `found` is whether the gallery could stage it.
    pub(super) fn restore_requested(&mut self, found: bool) {
        self.prepared = found;
    }

    /// The viewer asks whether its close may finish.
    pub(super) fn close_ready(&self) -> bool {
        !self.close_waiting
    }

    /// Whether a folder navigation is running for the close.
    pub(super) fn navigating_for_close(&self) -> bool {
        self.navigating_for_close
    }

    /// A sidebar navigation starts. It clears the search, so no search
    /// return is pending any more. Returns whether the navigation should
    /// close the viewer: not when it is the close's own folder return.
    pub(super) fn navigation_started(&mut self) -> bool {
        self.folder_on_close = false;
        if self.navigating_for_close {
            return false;
        }
        self.close_waiting = false;
        true
    }

    /// A folder navigation stopped waiting for its photo: revealed, given
    /// up, or replaced by another target.
    pub(super) fn folder_reveal_finished(&mut self) {
        self.close_waiting = false;
    }

    /// Whether a close is waiting for a folder reveal (for traces).
    pub(super) fn close_waiting(&self) -> bool {
        self.close_waiting
    }

    /// The viewer was shown.
    pub(super) fn viewer_shown(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.prepared = false;
        self.close_waiting = false;
    }

    /// The viewer was hidden.
    pub(super) fn viewer_hidden(&mut self) -> HiddenPlan {
        self.generation = self.generation.wrapping_add(1);
        if std::mem::take(&mut self.prepared) {
            return HiddenPlan::AlreadyRestored;
        }
        HiddenPlan::RestoreLater(RestoreTicket {
            generation: self.generation,
        })
    }

    /// Whether a delayed restore should still run: nothing newer happened
    /// since the hide that gave `ticket`.
    pub(super) fn restore_still_due(&self, ticket: RestoreTicket, facts: RestoreFacts) -> bool {
        ticket.generation == self.generation
            && !facts.viewer_visible
            && !facts.filter_changed
            && !facts.query_changed
            && !facts.search_focused
    }
}

/// After a delayed restore: focus the gallery container unless the virtual
/// gallery's restore callback will focus the selected tile itself. Focusing
/// the container makes GTK choose its first tile and scroll toward it, which
/// can race and overwrite the return.
pub(super) fn focus_gallery_after_restore(restore_scheduled: bool, virtual_surface: bool) -> bool {
    !restore_scheduled || !virtual_surface
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTO: ViewedPhoto = ViewedPhoto {
        id: 7,
        folder_id: 3,
    };

    fn ticket_after_unprepared_close(state: &mut ViewerReturn) -> RestoreTicket {
        state.viewer_shown();
        assert_eq!(
            state.prepare_close(Some(PHOTO)),
            ClosePlan::RestoreActivated { photo_id: 7 }
        );
        state.restore_requested(false);
        match state.viewer_hidden() {
            HiddenPlan::RestoreLater(ticket) => ticket,
            plan => panic!("expected a delayed restore, got {plan:?}"),
        }
    }

    #[test]
    fn a_search_cleared_for_the_viewer_returns_to_the_photos_folder_once_revealed() {
        let mut state = ViewerReturn::new();
        state.viewer_shown();
        state.search_cleared_for_viewer();

        assert_eq!(
            state.prepare_close(Some(PHOTO)),
            ClosePlan::NavigateToFolder {
                folder_id: 3,
                photo_id: 7
            }
        );
        // The navigation it starts keeps the viewer open and the close waiting.
        assert!(!state.navigation_started());
        assert!(!state.close_ready());
        state.folder_navigation_started();
        state.folder_reveal_finished();
        assert!(state.close_ready());
        assert_eq!(state.viewer_hidden(), HiddenPlan::AlreadyRestored);

        // The search return is used up: the next close restores in place.
        state.viewer_shown();
        assert_eq!(
            state.prepare_close(Some(PHOTO)),
            ClosePlan::RestoreActivated { photo_id: 7 }
        );
    }

    #[test]
    fn a_sidebar_navigation_cancels_the_search_return_and_closes_the_viewer() {
        let mut state = ViewerReturn::new();
        state.viewer_shown();
        state.search_cleared_for_viewer();

        assert!(state.navigation_started());
        assert_eq!(
            state.prepare_close(Some(PHOTO)),
            ClosePlan::RestoreActivated { photo_id: 7 }
        );
    }

    #[test]
    fn a_photo_without_a_folder_is_restored_in_place() {
        let mut state = ViewerReturn::new();
        state.search_cleared_for_viewer();

        let outside = ViewedPhoto {
            id: 9,
            folder_id: 0,
        };
        assert_eq!(
            state.prepare_close(Some(outside)),
            ClosePlan::RestoreActivated { photo_id: 9 }
        );
        assert!(state.close_ready());
    }

    #[test]
    fn a_close_staged_during_the_animation_is_not_restored_again() {
        let mut state = ViewerReturn::new();
        state.viewer_shown();
        state.prepare_close(Some(PHOTO));
        state.restore_requested(true);

        assert_eq!(state.viewer_hidden(), HiddenPlan::AlreadyRestored);
    }

    #[test]
    fn a_delayed_restore_runs_when_nothing_changed() {
        let mut state = ViewerReturn::new();
        let ticket = ticket_after_unprepared_close(&mut state);

        assert!(state.restore_still_due(ticket, RestoreFacts::default()));
    }

    #[test]
    fn a_delayed_restore_is_cancelled_by_anything_newer() {
        let mut state = ViewerReturn::new();
        let ticket = ticket_after_unprepared_close(&mut state);
        for facts in [
            RestoreFacts {
                viewer_visible: true,
                ..RestoreFacts::default()
            },
            RestoreFacts {
                filter_changed: true,
                ..RestoreFacts::default()
            },
            RestoreFacts {
                query_changed: true,
                ..RestoreFacts::default()
            },
            RestoreFacts {
                search_focused: true,
                ..RestoreFacts::default()
            },
        ] {
            assert!(!state.restore_still_due(ticket, facts), "{facts:?}");
        }

        // The viewer reopening outdates the ticket.
        state.viewer_shown();
        assert!(!state.restore_still_due(ticket, RestoreFacts::default()));
    }

    #[test]
    fn the_gallery_is_focused_unless_the_virtual_restore_focuses_the_tile() {
        assert!(focus_gallery_after_restore(false, true));
        assert!(focus_gallery_after_restore(true, false));
        assert!(!focus_gallery_after_restore(true, true));
    }
}
