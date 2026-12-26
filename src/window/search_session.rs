//! Search session (candidate 146): the text being searched for, the query
//! still waiting to run, and the guards that keep PIC's own clearing of the
//! field from counting as the user's typing. Every way to end a search goes
//! through [`SearchSession::end`] or [`SearchSession::end_for_result`].

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;

use crate::grid;

/// How long the field rests before a query runs.
const DELAY_MS: u64 = 120;
/// How long after a search ended the field may still report its old text.
const ECHO_MS: u64 = 500;

/// The query that was cleared, while the field may still report it late.
#[derive(Debug, Default)]
struct Echo(Option<String>);

impl Echo {
    /// Whether `query` is the late report; it is ignored once.
    fn swallows(&mut self, query: &str) -> bool {
        let late = self.0.as_deref() == Some(query);
        if late {
            self.0 = None;
        }
        late
    }

    fn expired(&mut self, query: &str) {
        if self.0.as_deref() == Some(query) {
            self.0 = None;
        }
    }
}

pub(super) struct SearchSession {
    /// Shared with everything that asks what is searched for.
    text: Rc<RefCell<String>>,
    entry: Rc<RefCell<Option<gtk4::SearchEntry>>>,
    gallery: Rc<RefCell<Weak<grid::Gallery>>>,
    /// Set while PIC itself changes the field.
    quiet: Cell<bool>,
    echo: Rc<RefCell<Echo>>,
    waiting: Rc<RefCell<Option<glib::SourceId>>>,
}

impl SearchSession {
    pub(super) fn new(
        text: Rc<RefCell<String>>,
        entry: Rc<RefCell<Option<gtk4::SearchEntry>>>,
        gallery: Rc<RefCell<Weak<grid::Gallery>>>,
    ) -> Rc<Self> {
        Rc::new(Self {
            text,
            entry,
            gallery,
            quiet: Cell::new(false),
            echo: Rc::default(),
            waiting: Rc::default(),
        })
    }

    /// The user goes elsewhere (a destination, another library): the field
    /// empties, nothing waiting runs, and a late report of the old text is
    /// ignored. The caller shows the new place.
    pub(super) fn end(&self) {
        let query = self.text.borrow().clone();
        self.echo.replace(Echo(Some(query.clone())));
        self.empty();
        let echo = self.echo.clone();
        glib::timeout_add_local_once(Duration::from_millis(ECHO_MS), move || {
            echo.borrow_mut().expired(&query);
        });
    }

    /// A result was opened in the viewer. True when the field had text.
    pub(super) fn end_for_result(&self) -> bool {
        let had_text = self
            .entry
            .borrow()
            .as_ref()
            .is_some_and(|entry| !entry.text().is_empty());
        if had_text {
            self.echo.replace(Echo::default());
        }
        self.empty();
        had_text
    }

    fn empty(&self) {
        self.cancel_waiting();
        self.activation(false);
        // Copied: the field reports the change at once.
        let entry = self.entry.borrow().clone();
        if let Some(entry) = entry {
            self.quiet.set(true);
            entry.set_text("");
            self.quiet.set(false);
        }
        self.text.replace(String::new());
    }

    /// The field reports `query`. `None` when that is not the user's doing;
    /// otherwise the text searched for before.
    pub(super) fn typed(&self, query: &str) -> Option<String> {
        if self.quiet.get() {
            return None;
        }
        self.cancel_waiting();
        if self.echo.borrow_mut().swallows(query) {
            return None;
        }
        Some(self.begin(query))
    }

    /// Enter: search for `query` now. Returns the text before.
    pub(super) fn begin(&self, query: &str) -> String {
        self.cancel_waiting();
        self.activation(!query.is_empty());
        self.text.replace(query.to_owned())
    }

    /// Run `search` once the field has rested, unless the text is another
    /// one by then.
    pub(super) fn run_later(&self, search: impl Fn(&str) + 'static) {
        self.cancel_waiting();
        let query = self.text.borrow().clone();
        let text = self.text.clone();
        let waiting = self.waiting.clone();
        let source = glib::timeout_add_local_once(Duration::from_millis(DELAY_MS), move || {
            // Finished: a later keystroke must not remove it again.
            waiting.borrow_mut().take();
            let current = *text.borrow() == query;
            if current {
                search(&query);
            }
        });
        self.waiting.replace(Some(source));
    }

    fn cancel_waiting(&self) {
        if let Some(source) = self.waiting.borrow_mut().take() {
            source.remove();
        }
    }

    fn activation(&self, active: bool) {
        if let Some(gallery) = self.gallery.borrow().upgrade() {
            gallery.set_search_result_activation(active);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_report_of_the_cleared_query_is_ignored_once() {
        let mut echo = Echo(Some("marianne".into()));
        assert!(!echo.swallows("maria"));
        assert!(echo.swallows("marianne"));
        assert!(!echo.swallows("marianne"), "typed again by the user");
    }

    #[test]
    fn an_older_timer_keeps_a_newer_guard() {
        let mut echo = Echo(Some("second".into()));
        echo.expired("first");
        assert!(echo.swallows("second"));
    }

    #[test]
    fn the_delay_stays_responsive() {
        assert!(DELAY_MS <= 150);
    }

    #[test]
    fn ending_empties_the_text_and_typing_begins_a_search() {
        let text = Rc::new(RefCell::new("lake".to_owned()));
        let session = SearchSession::new(text.clone(), Rc::default(), Rc::default());
        session.echo.replace(Echo(Some("lake".into())));
        session.empty();
        assert_eq!(*text.borrow(), "");
        assert_eq!(session.typed("lake"), None, "the field's late report");
        assert_eq!(session.typed("lakes").as_deref(), Some(""));
        assert_eq!(session.typed("").as_deref(), Some("lakes"));
        assert_eq!(*text.borrow(), "");
    }
}
