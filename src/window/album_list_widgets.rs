//! The album list's GTK adapter: the only writer of the sidebar's album rows
//! and the Albums home (`window::album_list` decides what to refresh and
//! which results are current).
//!
//! Callers say what changed with [`AlbumList::changed`]. The sidebar always
//! gets whole albums (`db::albums`); the Albums home gets counts narrowed by
//! the browse scope (`db::browse_albums` under `albums_home_scope`). Worker
//! results are applied only while their surface's generation, the library
//! and (for the home) the browse scope are unchanged.
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::glib;
use rusqlite::Connection;

use super::album_list::{
    plan, AlbumChange, AlbumListState, AlbumRefresh, AlbumTicket, Batch, Timing,
};
use super::albums_home_scope;
use super::navigation_filter::NavigationFilter;
use crate::albums_view::AlbumCovers;
use crate::db;
use crate::sidebar::{self, SidebarFilter};

type AlbumSink = Rc<dyn Fn(&[db::Album])>;
/// What a refresh counted: the sidebar's and the home's lists, when asked,
/// and the home's covers when a worker picked them.
#[derive(Default)]
struct Counted {
    sidebar: Option<Vec<db::Album>>,
    home: Option<Vec<db::Album>>,
    covers: Option<AlbumCovers>,
}

/// Smart Album counts and covers as last shown, to show again at once while
/// a worker counts.
#[derive(Default)]
struct Known {
    sidebar: HashMap<i64, i64>,
    home: HashMap<i64, i64>,
    covers: Rc<AlbumCovers>,
}

fn smart_counts(albums: &[db::Album]) -> HashMap<i64, i64> {
    let smart = albums.iter().filter(|album| album.is_smart());
    smart
        .filter_map(|album| Some((album.id, album.counted()?)))
        .collect()
}

/// How long a burst of photo changes shares one Smart Album recount.
const RECOUNT_BATCH: Duration = Duration::from_millis(150);

pub(super) struct AlbumList {
    connection: Rc<RefCell<Connection>>,
    filter: Rc<NavigationFilter>,
    state: RefCell<AlbumListState>,
    sidebar_rows: RefCell<Option<AlbumSink>>,
    home: RefCell<Option<AlbumSink>>,
    home_covers: RefCell<Option<Rc<dyn Fn(Option<Rc<AlbumCovers>>)>>>,
    known: RefCell<Known>,
}

impl AlbumList {
    /// Surfaces are attached later, once they exist.
    pub(super) fn new(
        connection: Rc<RefCell<Connection>>,
        filter: Rc<NavigationFilter>,
    ) -> Rc<Self> {
        Rc::new(Self {
            connection,
            filter,
            state: RefCell::default(),
            sidebar_rows: RefCell::new(None),
            home: RefCell::new(None),
            home_covers: RefCell::new(None),
            known: RefCell::default(),
        })
    }

    /// A library opened with these albums in the sidebar.
    pub(super) fn opened_with(&self, albums: &[db::Album]) {
        self.known.replace(Known {
            sidebar: smart_counts(albums),
            ..Known::default()
        });
    }

    /// The sidebar's albums: whole albums, unfiltered, Smart Albums not
    /// counted. For opening a library; [`Self::changed`] counts them after.
    pub(super) fn sidebar_albums(connection: &Connection) -> Vec<db::Album> {
        db::album_list(connection, None).unwrap_or_default()
    }

    /// Write album rows into the sidebar held by `sidebar` (once built).
    pub(super) fn attach_sidebar(
        &self,
        sidebar: Rc<RefCell<Option<gtk::ScrolledWindow>>>,
        on_delete_album: Rc<dyn Fn(i64)>,
    ) {
        self.sidebar_rows
            .replace(Some(Rc::new(move |albums: &[db::Album]| {
                if let Some(sidebar) = sidebar.borrow().as_ref() {
                    sidebar::refresh_album_rows(sidebar, albums, &on_delete_album);
                }
            })));
    }

    /// Write the Albums home. Its layout, sort, Type filter, cover size and
    /// position are the view's own and survive a refresh.
    pub(super) fn attach_home(
        &self,
        albums_home: gtk::ScrolledWindow,
        thumbnail_width: i32,
        on_album: Rc<RefCell<Option<Rc<dyn Fn(i64)>>>>,
        on_appearance_changed: Rc<dyn Fn()>,
    ) {
        let connection = self.connection.clone();
        let covers_home = albums_home.clone();
        self.home_covers.replace(Some(Rc::new(move |covers| {
            crate::albums_view::set_covers(&covers_home, covers);
        })));
        self.home.replace(Some(Rc::new(move |albums: &[db::Album]| {
            let on_album = on_album
                .borrow()
                .as_ref()
                .cloned()
                .unwrap_or_else(|| Rc::new(|_| {}));
            crate::albums_view::refresh(
                &albums_home,
                albums,
                connection.clone(),
                thumbnail_width,
                on_album,
                on_appearance_changed.clone(),
            );
        })));
    }

    /// Tests: record what each surface is given.
    #[cfg(test)]
    pub(super) fn attach_recorders(&self, sidebar_rows: AlbumSink, home: AlbumSink) {
        self.sidebar_rows.replace(Some(sidebar_rows));
        self.home.replace(Some(home));
    }

    /// Tests: start a Smart Album recount's worker now, without the batch
    /// delay (the same refresh a batch runs).
    #[cfg(test)]
    pub(super) fn recount_now(self: &Rc<Self>) {
        if let Some(refresh) = plan(AlbumChange::PhotosChanged, self.home_shown(), true) {
            self.refresh_on_worker(refresh);
        }
    }

    /// Something changed: refresh the surfaces it affects.
    pub(super) fn changed(self: &Rc<Self>, change: AlbumChange) {
        if change == AlbumChange::LibraryOpened {
            self.state.borrow_mut().library_opened();
        }
        let has_smart = change != AlbumChange::BrowseChanged
            && db::has_smart_albums(&self.connection.borrow()).unwrap_or(false);
        let Some(refresh) = plan(change, self.home_shown(), has_smart) else {
            return;
        };
        match refresh.timing {
            Timing::Now => self.refresh_now(refresh),
            Timing::KnownThenWorker => {
                // No file behind the connection (tests): counted in place.
                if db::connection_path(&self.connection.borrow()).is_ok() {
                    self.show_known(refresh);
                }
                self.refresh_on_worker(refresh);
            }
            Timing::Worker => self.refresh_on_worker(refresh),
            Timing::Batched => {
                let Some(library) = self.state.borrow_mut().request_batch() else {
                    return; // the waiting recount covers this change too
                };
                let list = self.clone();
                glib::timeout_add_local(RECOUNT_BATCH, move || {
                    let batch = list.state.borrow_mut().take_batch(library);
                    match batch {
                        Batch::Run => {}
                        Batch::Wait => return glib::ControlFlow::Continue,
                        Batch::Drop => return glib::ControlFlow::Break,
                    }
                    // The home may have been opened or left meanwhile.
                    if let Some(refresh) = plan(AlbumChange::PhotosChanged, list.home_shown(), true)
                    {
                        list.refresh_on_worker(refresh);
                    }
                    glib::ControlFlow::Break
                });
            }
        }
    }

    fn home_shown(&self) -> bool {
        self.filter.get() == SidebarFilter::Albums
    }

    fn refresh_now(&self, refresh: AlbumRefresh) {
        let ticket = self.state.borrow_mut().begin(refresh);
        let counted = {
            let connection = self.connection.borrow();
            Counted {
                sidebar: refresh.sidebar.then(|| Self::sidebar_albums(&connection)),
                home: refresh.home.then(|| {
                    db::browse_albums(&connection, &albums_home_scope(&connection))
                        .unwrap_or_default()
                }),
                covers: None,
            }
        };
        self.apply(ticket, counted, None);
    }

    /// Show the albums as they are now with the Smart Album counts and covers
    /// known from before; a worker's follow.
    fn show_known(&self, refresh: AlbumRefresh) {
        let ticket = self.state.borrow_mut().begin(refresh);
        let known = {
            let connection = self.connection.borrow();
            let known = self.known.borrow();
            let list = |scope: Option<&db::BrowseScope>, home: bool| {
                let mut albums = db::album_list(&connection, scope).unwrap_or_default();
                for album in albums.iter_mut().filter(|album| album.is_smart()) {
                    let shown = known.home.get(&album.id).filter(|_| home);
                    let count = shown.or_else(|| known.sidebar.get(&album.id));
                    album.photo_count = count.copied().unwrap_or(db::NOT_COUNTED);
                }
                albums
            };
            Counted {
                sidebar: refresh.sidebar.then(|| list(None, false)),
                home: refresh
                    .home
                    .then(|| list(Some(&albums_home_scope(&connection)), true)),
                covers: Some((*known.covers).clone()),
            }
        };
        self.apply(ticket, known, None);
    }

    fn refresh_on_worker(self: &Rc<Self>, refresh: AlbumRefresh) {
        let ticket = self.state.borrow_mut().begin(refresh);
        let snapshot = refresh.home.then(|| {
            let connection = self.connection.borrow();
            db::BrowseSnapshot::new(&connection, albums_home_scope(&connection))
        });
        let home_scope = snapshot.as_ref().map(|snapshot| snapshot.scope.clone());
        let count = move |connection: &Connection| -> anyhow::Result<Counted> {
            let sidebar = if refresh.sidebar {
                Some(db::albums(connection)?)
            } else {
                None
            };
            let home = match (&home_scope, &sidebar) {
                (Some(scope), Some(albums)) if !scope.is_narrowed() => Some(albums.clone()),
                (Some(scope), _) => Some(db::browse_albums(connection, scope)?),
                (None, _) => None,
            };
            let covers = home
                .as_ref()
                .map(|albums| crate::albums_view::pick_covers(connection, albums));
            Ok(Counted {
                sidebar,
                home,
                covers,
            })
        };
        let path = db::connection_path(&self.connection.borrow());
        let Ok(path) = path else {
            // No file behind the connection (tests): count in place.
            let counted = count(&self.connection.borrow());
            if let Ok(counted) = counted {
                self.apply(ticket, counted, snapshot.as_ref());
            }
            return;
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker_path = path.clone();
        self.state.borrow_mut().worker_started();
        std::thread::spawn(move || {
            let counted = db::open_existing(&worker_path).and_then(|connection| count(&connection));
            let _ = sender.send(counted.ok());
        });
        let list = self.clone();
        glib::timeout_add_local(Duration::from_millis(25), move || {
            let received = receiver.try_recv();
            if !matches!(received, Err(std::sync::mpsc::TryRecvError::Empty)) {
                list.state.borrow_mut().worker_finished(ticket);
            }
            match received {
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Ok(Some(counted))
                    if db::connection_path(&list.connection.borrow()).ok().as_ref()
                        == Some(&path) =>
                {
                    list.apply(ticket, counted, snapshot.as_ref());
                    glib::ControlFlow::Break
                }
                _ => glib::ControlFlow::Break,
            }
        });
    }

    /// Show what is still current. `snapshot`: a worker's home, counted under
    /// that browse scope; it is dropped if the home was left or the scope moved.
    fn apply(
        &self,
        ticket: AlbumTicket,
        Counted {
            sidebar,
            home,
            covers,
        }: Counted,
        snapshot: Option<&db::BrowseSnapshot>,
    ) {
        let (sidebar_current, home_current) = {
            let state = self.state.borrow();
            (state.sidebar_current(ticket), state.home_current(ticket))
        };
        let home_current = home_current
            && snapshot.map_or(true, |snapshot| {
                let connection = self.connection.borrow();
                self.home_shown()
                    && snapshot.is_current(&connection, &albums_home_scope(&connection))
            });
        let sidebar_sink = self.sidebar_rows.borrow().clone();
        let home_sink = self.home.borrow().clone();
        if let (Some(albums), true, Some(sink)) = (sidebar, sidebar_current, sidebar_sink) {
            self.known.borrow_mut().sidebar = smart_counts(&albums);
            sink(&albums);
        }
        if let (Some(albums), true, Some(sink)) = (home, home_current, home_sink) {
            let covers = covers.map(Rc::new);
            {
                let mut known = self.known.borrow_mut();
                known.home = smart_counts(&albums);
                known.covers = covers.clone().unwrap_or_default();
            }
            let covers_sink = self.home_covers.borrow().clone();
            if let Some(covers_sink) = covers_sink {
                covers_sink(covers);
            }
            sink(&albums);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_albums_show_at_once_and_are_counted_on_a_worker() {
        let directory = std::env::temp_dir().join(format!("pic-album-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let connection = Rc::new(RefCell::new(
            db::open(&directory.join("library.db")).unwrap(),
        ));
        let rules = db::filters::AlbumRules {
            rating: "5".into(),
            ..Default::default()
        };
        connection
            .borrow()
            .execute_batch("INSERT INTO photos(path,rating) VALUES ('/a.jpg',5),('/b.jpg',5)")
            .unwrap();
        db::create_smart_album(&connection.borrow(), "Best", &rules).unwrap();
        let list = AlbumList::new(
            connection.clone(),
            NavigationFilter::new(SidebarFilter::Albums),
        );
        // The count and the number of covers each time the home is written.
        let shown: Rc<RefCell<Vec<i64>>> = Rc::default();
        let shown_in = shown.clone();
        list.attach_recorders(
            Rc::new(|_| {}),
            Rc::new(move |albums: &[db::Album]| shown_in.borrow_mut().push(albums[0].photo_count)),
        );
        let covers: Rc<RefCell<Vec<Option<usize>>>> = Rc::default();
        let covers_in = covers.clone();
        list.home_covers.replace(Some(Rc::new(move |picked| {
            covers_in
                .borrow_mut()
                .push(picked.map(|covers| covers.len()));
        })));
        let wait_for = |count: usize| {
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while shown.borrow().len() < count && std::time::Instant::now() < until {
                glib::MainContext::default().iteration(false);
            }
        };

        // The album is there before `changed` returns, not counted yet, and
        // its card is told not to pick a cover itself.
        list.changed(AlbumChange::Shown);
        assert_eq!(*shown.borrow(), [db::NOT_COUNTED]);
        assert_eq!(*covers.borrow(), [Some(0)]);
        wait_for(2);
        assert_eq!(*shown.borrow(), [db::NOT_COUNTED, 2]);
        assert_eq!(*covers.borrow(), [Some(0), Some(1)]);

        // Next time the last count shows until the worker has the new one.
        connection
            .borrow()
            .execute("INSERT INTO photos(path,rating) VALUES ('/c.jpg',5)", [])
            .unwrap();
        list.changed(AlbumChange::Shown);
        assert_eq!(*shown.borrow(), [db::NOT_COUNTED, 2, 2]);
        wait_for(4);
        assert_eq!(*shown.borrow(), [db::NOT_COUNTED, 2, 2, 3]);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
