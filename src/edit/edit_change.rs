//! Edit change: what follows an edit, decided in one place.
//!
//! Whoever changes the recipe says which kind of change it was
//! ([`EditChange`]); [`follow_up`] decides what has to be shown again, and
//! [`EditChanges`] runs it. The editor and its panels register what they show
//! once ([`Follow`]). No caller refreshes controls, history buttons, layers
//! or the preview itself.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::model::{EditRecipe, EditSession};

/// What was changed, from the point of view of what still has to follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditChange {
    /// By a control that already shows its new value (a slider, a toggle).
    Value,
    /// The end of a drag whose values were reported as they came.
    Settled,
    /// By something else than the controls that show it (a preset, a picker,
    /// a section's reset). The layers are as they were, so what is selected
    /// on the canvas stays selected.
    Values,
    /// Undo, Redo, Reset: everything may differ, the layers too.
    Whole,
    /// A text, image or drawing.
    Layer,
    /// A layer in the middle of a drag or of typing, or another selection:
    /// only the canvas follows.
    LayerView,
}

/// Something that shows the recipe. The order is the order they run in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Follow {
    /// The controls take their values from the recipe. Runs as
    /// [`EditChanges::quietly`] does.
    Controls,
    /// The layer panels: lists, selection and their own controls.
    Layers,
    /// Undo and Redo, reset marks, tiles: what depends on any edit.
    History,
    /// The layers drawn over the photo.
    Canvas,
    /// The photo itself.
    Preview,
}

fn follow_up(change: EditChange, drag_shows_drafts: bool) -> &'static [Follow] {
    use Follow::*;
    match change {
        EditChange::Value => &[History, Preview],
        // Only a draft on screen has to make room for the exact photo.
        EditChange::Settled if drag_shows_drafts => &[History, Preview],
        EditChange::Settled => &[History],
        EditChange::Values => &[Controls, History, Preview],
        // The layer panels redraw the canvas themselves.
        EditChange::Whole => &[Controls, Layers, History, Preview],
        EditChange::Layer => &[History, Canvas],
        EditChange::LayerView => &[Canvas],
    }
}

/// The editor's session together with everything that follows it. Clones
/// share both.
#[derive(Clone)]
pub struct EditChanges(Rc<Inner>);

struct Inner {
    session: Rc<RefCell<EditSession>>,
    syncing: Rc<Cell<bool>>,
    drag_shows_drafts: fn(&EditSession) -> bool,
    followers: RefCell<Vec<(Follow, Rc<dyn Fn()>)>>,
}

impl EditChanges {
    pub fn new(session: EditSession, drag_shows_drafts: fn(&EditSession) -> bool) -> Self {
        Self(Rc::new(Inner {
            session: Rc::new(RefCell::new(session)),
            syncing: Rc::default(),
            drag_shows_drafts,
            followers: RefCell::default(),
        }))
    }

    pub fn session(&self) -> &Rc<RefCell<EditSession>> {
        &self.0.session
    }

    /// True while controls are given their values: not an edit.
    pub fn syncing(&self) -> &Rc<Cell<bool>> {
        &self.0.syncing
    }

    /// Run `show` with the recipe; the controls it sets report no edits.
    pub fn quietly(&self, show: impl FnOnce(&EditRecipe)) {
        let before = self.0.syncing.replace(true);
        show(&self.0.session.borrow().recipe);
        self.0.syncing.set(before);
    }

    pub fn follow(&self, what: Follow, run: impl Fn() + 'static) {
        self.0.followers.borrow_mut().push((what, Rc::new(run)));
    }

    /// One Undo step, and what follows it.
    pub fn edit(&self, change: EditChange, update: impl FnOnce(&mut EditRecipe)) {
        self.0.session.borrow_mut().mutate(update);
        self.report(change);
    }

    pub fn undo(&self) {
        let undone = self.0.session.borrow_mut().undo();
        if undone {
            self.report(EditChange::Whole);
        }
    }

    pub fn redo(&self) {
        let redone = self.0.session.borrow_mut().redo();
        if redone {
            self.report(EditChange::Whole);
        }
    }

    /// The session was changed directly.
    pub fn report(&self, change: EditChange) {
        let drafts = (self.0.drag_shows_drafts)(&self.0.session.borrow());
        for what in follow_up(change, drafts) {
            // Copied: a follower may report a change itself.
            let run: Vec<_> = self
                .0
                .followers
                .borrow()
                .iter()
                .filter(|(follows, _)| follows == what)
                .map(|(_, run)| run.clone())
                .collect();
            if *what == Follow::Controls {
                self.quietly(|_| run.iter().for_each(|run| run()));
            } else {
                run.iter().for_each(|run| run());
            }
        }
    }

    /// `report` as a callback.
    pub fn reporter(&self, change: EditChange) -> Rc<dyn Fn()> {
        let changes = self.clone();
        Rc::new(move || changes.report(change))
    }

    /// The editor closes: let go of what follows, and of all it holds.
    pub fn close(&self) {
        self.0.followers.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes with one follower of each kind, registered out of order, and
    /// the log they write.
    fn logged(drafts: fn(&EditSession) -> bool) -> (EditChanges, Rc<RefCell<Vec<Follow>>>) {
        let changes = EditChanges::new(EditSession::new(EditRecipe::default()), drafts);
        let log = Rc::new(RefCell::new(Vec::new()));
        for what in [
            Follow::Preview,
            Follow::Canvas,
            Follow::History,
            Follow::Layers,
            Follow::Controls,
        ] {
            let log = log.clone();
            changes.follow(what, move || log.borrow_mut().push(what));
        }
        (changes, log)
    }

    #[test]
    fn each_change_is_followed_by_what_it_can_move() {
        use Follow::*;
        for (change, drafts, expected) in [
            (EditChange::Value, false, vec![History, Preview]),
            (EditChange::Settled, false, vec![History]),
            (EditChange::Settled, true, vec![History, Preview]),
            // A drawing stays selected: the layers did not change.
            (EditChange::Values, false, vec![Controls, History, Preview]),
            (
                EditChange::Whole,
                false,
                vec![Controls, Layers, History, Preview],
            ),
            (EditChange::Layer, false, vec![History, Canvas]),
            (EditChange::LayerView, false, vec![Canvas]),
        ] {
            let (changes, log) = logged(if drafts { |_| true } else { |_| false });
            changes.report(change);
            assert_eq!(*log.borrow(), expected, "{change:?} drafts={drafts}");
        }
    }

    #[test]
    fn undo_and_redo_are_followed_only_when_there_is_a_step() {
        let (changes, log) = logged(|_| false);
        changes.undo();
        changes.redo();
        assert!(log.borrow().is_empty());
        changes.edit(EditChange::Value, |recipe| recipe.exposure = 0.5);
        log.borrow_mut().clear();
        changes.undo();
        assert_eq!(changes.session().borrow().recipe.exposure, 0.0);
        assert!(log.borrow().contains(&Follow::Layers));
        log.borrow_mut().clear();
        changes.redo();
        assert_eq!(changes.session().borrow().recipe.exposure, 0.5);
        assert!(log.borrow().contains(&Follow::Layers));
    }

    #[test]
    fn controls_follow_quietly_and_a_follower_may_report() {
        let changes = EditChanges::new(EditSession::new(EditRecipe::default()), |_| false);
        let seen = Rc::new(RefCell::new(Vec::new()));
        for what in [Follow::Controls, Follow::History] {
            let (inner, seen) = (changes.clone(), seen.clone());
            changes.follow(what, move || {
                seen.borrow_mut().push((what, inner.syncing().get()))
            });
        }
        let (inner, canvas) = (changes.clone(), Rc::new(Cell::new(0)));
        changes.follow(Follow::Layers, move || inner.report(EditChange::LayerView));
        let counted = canvas.clone();
        changes.follow(Follow::Canvas, move || counted.set(counted.get() + 1));

        changes.report(EditChange::Whole);
        assert_eq!(
            *seen.borrow(),
            [(Follow::Controls, true), (Follow::History, false)]
        );
        assert_eq!(canvas.get(), 1);
        assert!(!changes.syncing().get());

        changes.close();
        changes.report(EditChange::Whole);
        assert_eq!(canvas.get(), 1, "a closed editor follows nothing");
    }
}
