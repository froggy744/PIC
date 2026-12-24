#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum VisitPhase {
    /// The viewer is in use, or hidden.
    #[default]
    Open,
    /// The user closed it: it fades out over the gallery.
    Closing,
    /// It keeps its last frame over the editor until that page has drawn.
    HandingOver,
}

/// **Viewer visit** (candidate 139): from opening the viewer to leaving it.
/// Every open and every way out starts a new serial, so a fade that was
/// overtaken sees that it is no longer current and stops.
#[derive(Default)]
struct ViewerVisit {
    phase: Cell<VisitPhase>,
    serial: Cell<u64>,
    /// Overlays above the viewer that fade out with it.
    companions: RefCell<Vec<gtk::Widget>>,
}

impl ViewerVisit {
    fn enter(&self, phase: VisitPhase) -> u64 {
        self.phase.set(phase);
        self.serial.set(self.serial.get().wrapping_add(1));
        self.serial.get()
    }

    /// The user closes the viewer. `None` when it is already on its way out.
    fn start_closing(&self) -> Option<u64> {
        (self.phase.get() == VisitPhase::Open).then(|| self.enter(VisitPhase::Closing))
    }

    /// Hand the screen, and all input, to the page under `root`. Takes over
    /// from a close still fading.
    fn hand_over(&self, root: &gtk::Overlay, companions: &[gtk::Widget]) -> u64 {
        self.end(root);
        root.set_can_target(false);
        for companion in companions {
            companion.set_can_target(false);
        }
        self.companions.replace(companions.to_vec());
        self.enter(VisitPhase::HandingOver)
    }

    /// The viewer was hidden, by whatever path. A hand-over keeps its
    /// companions until [`ViewerVisit::end`]: they may still have to hide.
    fn hidden(&self) {
        let handing_over = self.is_handing_over();
        self.enter(if handing_over {
            VisitPhase::HandingOver
        } else {
            VisitPhase::Open
        });
    }

    /// Leave no trace of the way out, for the next time the viewer opens.
    fn end(&self, root: &gtk::Overlay) {
        if self.is_handing_over() {
            root.set_can_target(true);
            for companion in self.companions.take() {
                companion.set_opacity(1.0);
                companion.set_can_target(true);
            }
        }
        self.enter(VisitPhase::Open);
    }

    fn is_current(&self, serial: u64) -> bool {
        self.serial.get() == serial
    }

    /// On its way out, by either road.
    fn is_leaving(&self) -> bool {
        self.phase.get() != VisitPhase::Open
    }

    fn is_handing_over(&self) -> bool {
        self.phase.get() == VisitPhase::HandingOver
    }

    fn fade(&self, root: &gtk::Overlay, opacity: f64) {
        root.set_opacity(opacity);
        for companion in self.companions.borrow().iter() {
            companion.set_opacity(opacity);
        }
    }
}

#[cfg(test)]
mod viewer_visit_rules {
    use super::*;

    #[test]
    fn a_viewer_closes_once_and_a_reopened_one_stops_the_old_fade() {
        let visit = ViewerVisit::default();
        let closing = visit.start_closing().unwrap();
        assert!(visit.is_leaving() && !visit.is_handing_over());
        assert_eq!(visit.start_closing(), None, "a second Escape does nothing");
        assert!(visit.is_current(closing));

        visit.enter(VisitPhase::Open);
        assert!(!visit.is_leaving());
        assert!(!visit.is_current(closing), "the old fade stops");
        assert!(visit.start_closing().is_some());
        visit.hidden();
        assert!(!visit.is_leaving(), "hidden is ready to open again");
    }

    #[test]
    fn a_hand_over_cannot_be_closed() {
        let visit = ViewerVisit::default();
        let serial = visit.enter(VisitPhase::HandingOver);
        assert_eq!(visit.start_closing(), None);
        assert!(visit.is_current(serial) && visit.is_leaving());
        visit.hidden();
        assert!(visit.is_handing_over(), "its companions are still faded");
    }
}
