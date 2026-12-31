//! The running app's one **Update check**: asks in the background when it is
//! due, and tells the widgets that show the answer. GTK thread only.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gtk::prelude::*;
use gtk4 as gtk;
use gtk4::glib;

use super::{GitHub, Package, ReleaseSource, Status, UpdateCheck};

/// Startup work comes first.
const FIRST_CHECK: Duration = Duration::from_secs(10);
/// How often a running PIC looks whether a day has passed.
const LOOK_AGAIN: Duration = Duration::from_secs(60 * 60);
const UNSEEN_CLASS: &str = "update-available";

pub(crate) struct Updates {
    check: RefCell<UpdateCheck>,
    asking: Cell<bool>,
    /// Told after every change; one that returns false is dropped.
    listeners: RefCell<Vec<Rc<dyn Fn(&Updates) -> bool>>>,
}

thread_local! {
    static UPDATES: Rc<Updates> = Rc::new(Updates {
        check: RefCell::new(UpdateCheck::open(
            saved_file(),
            Package::current(),
            &super::current_version(),
        )),
        asking: Cell::new(false),
        listeners: RefCell::default(),
    });
    static STARTED: Cell<bool> = const { Cell::new(false) };
}

/// Beside the library list, so it belongs to the app and not to a library.
/// Tests keep nothing.
fn saved_file() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(
        dirs::data_dir()?
            .join(crate::app_paths::APP_DIRECTORY)
            .join("updates.json"),
    )
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

pub(crate) fn shared() -> Rc<Updates> {
    UPDATES.with(Rc::clone)
}

/// Start the daily check. Later calls (another window) do nothing.
pub(crate) fn start() {
    if cfg!(test) || STARTED.replace(true) {
        return;
    }
    let look = || {
        let updates = shared();
        if updates.check.borrow().due(now()) {
            // Nobody asked: a failure stays quiet and is tried again later.
            updates.ask(|_| {});
        }
    };
    glib::timeout_add_local_once(FIRST_CHECK, move || {
        look();
        glib::timeout_add_local(LOOK_AGAIN, move || {
            look();
            glib::ControlFlow::Continue
        });
    });
}

impl Updates {
    pub(crate) fn status(&self) -> Status {
        self.check.borrow().status()
    }

    pub(crate) fn automatic(&self) -> bool {
        self.check.borrow().automatic()
    }

    pub(crate) fn set_automatic(&self, automatic: bool) {
        self.check.borrow_mut().set_automatic(automatic);
    }

    pub(crate) fn unseen(&self) -> bool {
        self.check.borrow().unseen()
    }

    /// The version and advice to show until the notice is seen or closed.
    pub(crate) fn notice(&self) -> Option<(String, &'static str)> {
        match self.status() {
            Status::Available { version, advice } if self.unseen() => Some((version, advice)),
            _ => None,
        }
    }

    /// As if GitHub had just answered with this release.
    #[cfg(test)]
    pub(crate) fn pretend_released(&self, tag: &str) {
        let release = super::Release {
            tag: tag.into(),
            files: Vec::new(),
        };
        self.check.borrow_mut().record(now(), release);
        self.changed();
    }

    /// See [`UpdateCheck::take_news`]. Tests show no news by themselves.
    pub(crate) fn take_news(&self, library_has_photos: bool) -> bool {
        !cfg!(test) && self.check.borrow_mut().take_news(library_has_photos)
    }

    pub(crate) fn mark_seen(&self) {
        if self.unseen() {
            self.check.borrow_mut().mark_seen();
            self.changed();
        }
    }

    /// Ask GitHub now; `done` gets the reason when it failed. A second ask
    /// while one is running is ignored.
    pub(crate) fn ask(self: &Rc<Self>, done: impl FnOnce(Option<String>) + 'static) {
        if self.asking.replace(true) {
            return;
        }
        self.changed();
        let updates = self.clone();
        crate::background_job::run(
            || GitHub.latest(),
            move |result| {
                updates.asking.set(false);
                let failure = match result {
                    Ok(release) => {
                        updates.check.borrow_mut().record(now(), release);
                        None
                    }
                    Err(reason) => Some(reason),
                };
                updates.changed();
                done(failure);
            },
        );
    }

    pub(crate) fn asking(&self) -> bool {
        self.asking.get()
    }

    /// Call `show` now and after every change, for as long as `widget` lives.
    pub(crate) fn follow<W: IsA<gtk::Widget>>(
        &self,
        widget: &W,
        show: impl Fn(&W, &Updates) + 'static,
    ) {
        show(widget, self);
        let widget = widget.downgrade();
        self.listeners.borrow_mut().push(Rc::new(move |updates| {
            widget
                .upgrade()
                .inspect(|widget| show(widget, updates))
                .is_some()
        }));
    }

    fn changed(&self) {
        // A listener may change the state again, so none is called while the
        // list is borrowed.
        let listeners = self.listeners.borrow().clone();
        let gone: Vec<_> = listeners
            .into_iter()
            .filter(|listener| !listener(self))
            .collect();
        self.listeners
            .borrow_mut()
            .retain(|listener| !gone.iter().any(|gone| Rc::ptr_eq(gone, listener)));
    }
}

/// Mark the Settings button while a new release has not been looked at, and
/// the menu that holds it, if it is in there.
pub(crate) fn mark_settings_button(button: &gtk::Button, menu: &gtk::MenuButton) {
    let settings = button.downgrade();
    let mark_menu = move |menu: &gtk::MenuButton, updates: &Updates| {
        let inside = settings
            .upgrade()
            .is_some_and(|settings| settings.is_ancestor(menu));
        if inside && updates.unseen() {
            menu.add_css_class(UNSEEN_CLASS);
        } else {
            menu.remove_css_class(UNSEEN_CLASS);
        }
    };
    // The toolbar moves Settings in and out of the menu as it resizes.
    let mark_moved = mark_menu.clone();
    let moved = menu.downgrade();
    button.connect_parent_notify(move |_| {
        if let Some(menu) = moved.upgrade() {
            mark_moved(&menu, &shared());
        }
    });
    shared().follow(menu, mark_menu);
    shared().follow(button, |button, updates| {
        let tooltip = match updates.status() {
            Status::Available { version, .. } if updates.unseen() => {
                button.add_css_class(UNSEEN_CLASS);
                format!("Settings (PIC {version} is available)")
            }
            _ => {
                button.remove_css_class(UNSEEN_CLASS);
                "Settings (Shift+S)".to_owned()
            }
        };
        button.set_tooltip_text(Some(&tooltip));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a graphical display"]
    fn the_settings_button_is_marked_until_the_notice_is_seen() {
        gtk::init().unwrap();
        let updates = shared();
        let button = gtk::Button::new();
        let drawer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let popover = gtk::Popover::new();
        popover.set_child(Some(&drawer));
        let menu = gtk::MenuButton::new();
        menu.set_popover(Some(&popover));
        drawer.append(&button);
        mark_settings_button(&button, &menu);
        assert!(!button.has_css_class(UNSEEN_CLASS));

        updates.pretend_released("v999.0");
        assert!(button.has_css_class(UNSEEN_CLASS));
        assert_eq!(
            button.tooltip_text().unwrap(),
            "Settings (PIC 999.0 is available)"
        );

        // The menu is marked only while Settings is inside it.
        assert!(menu.has_css_class(UNSEEN_CLASS));
        drawer.remove(&button);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.append(&button);
        assert!(!menu.has_css_class(UNSEEN_CLASS));
        bar.remove(&button);
        drawer.append(&button);
        assert!(menu.has_css_class(UNSEEN_CLASS));

        // The About page marks it seen as soon as its rows are on screen.
        let window = gtk::Window::new();
        window.set_child(Some(&crate::settings::update_rows()));
        window.present();
        let context = glib::MainContext::default();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while button.has_css_class(UNSEEN_CLASS) && std::time::Instant::now() < deadline {
            context.iteration(false);
        }
        assert!(!button.has_css_class(UNSEEN_CLASS) && !menu.has_css_class(UNSEEN_CLASS));
        assert_eq!(button.tooltip_text().unwrap(), "Settings (Shift+S)");
    }
}
