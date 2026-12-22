//! Dragging photos onto a sidebar album with a real pointer, on X11 (xdotool)
//! and on Wayland (a private headless Mutter; `scripts/test-wayland-drag.sh`).

use super::*;
use crate::sidebar::{self, SidebarFilter};
use std::time::Duration;

fn pump(milliseconds: u64) {
    let until = Instant::now() + Duration::from_millis(milliseconds);
    let context = glib::MainContext::default();
    while Instant::now() < until {
        while context.pending() {
            context.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

/// Carry out `mousemove`, `mousedown`, `mouseup`, `sleep` and `click` in
/// xdotool's notation through Mutter's remote desktop interface.
fn mutter_pointer(session: &(gio::DBusConnection, String), arguments: &str) {
    let call = |method: &str, parameters: glib::Variant| {
        session
            .0
            .call_sync(
                Some("org.gnome.Mutter.RemoteDesktop"),
                &session.1,
                "org.gnome.Mutter.RemoteDesktop.Session",
                method,
                Some(&parameters),
                None,
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .unwrap_or_else(|error| panic!("{method}: {error}"));
    };
    let wait = |seconds: f64| std::thread::sleep(Duration::from_secs_f64(seconds));
    let button = |down: bool| call("NotifyPointerButton", (0x110_i32, down).to_variant());
    let mut words = arguments.split_whitespace();
    let number =
        |words: &mut std::str::SplitWhitespace| words.next().unwrap().parse::<f64>().unwrap();
    while let Some(word) = words.next() {
        match word {
            "mousemove" => {
                let (x, y) = (number(&mut words), number(&mut words));
                let mut at = MUTTER_POINTER.lock().unwrap();
                if at.is_none() {
                    // From the corner, so relative moves are exact.
                    call(
                        "NotifyPointerMotionRelative",
                        (-9000.0, -9000.0).to_variant(),
                    );
                }
                let (from_x, from_y) = at.replace((x, y)).unwrap_or((0.0, 0.0));
                call(
                    "NotifyPointerMotionRelative",
                    (x - from_x, y - from_y).to_variant(),
                );
            }
            "mousedown" | "mouseup" => {
                number(&mut words);
                button(word == "mousedown");
            }
            "sleep" => wait(number(&mut words)),
            "click" => {
                let mut times = 1;
                while let Some(option) = words.next() {
                    match option {
                        "--repeat" => times = number(&mut words) as u32,
                        "--delay" => drop(number(&mut words)),
                        _ => break,
                    }
                }
                for _ in 0..times {
                    button(true);
                    wait(0.02);
                    button(false);
                    wait(0.04);
                }
            }
            other => panic!("unknown pointer command {other}"),
        }
    }
}

static MUTTER_POINTER: std::sync::Mutex<Option<(f64, f64)>> = std::sync::Mutex::new(None);

/// The pointer of the private display this test runs on.
pub(crate) enum Pointer {
    Xdotool,
    Mutter(gio::DBusConnection, String),
}

impl Pointer {
    /// Refuses the real desktop: the test moves the pointer.
    pub(crate) fn private() -> Self {
        assert!(
            std::env::var("PIC_PRIVATE_DISPLAY").is_ok_and(|value| value == "1"),
            "never on the real desktop: this test moves the pointer"
        );
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return Self::Xdotool;
        }
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
        let call = |name: &str, path: &str, interface: &str, method: &str, parameters| {
            bus.call_sync(
                Some(name),
                path,
                interface,
                method,
                parameters,
                None,
                gio::DBusCallFlags::NONE,
                5000,
                gio::Cancellable::NONE,
            )
            .unwrap_or_else(|error| panic!("{method}: {error}"))
        };
        let shell_name = ("org.gnome.Shell",).to_variant();
        let shell = call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            Some(&shell_name),
        );
        assert!(
            !shell.child_value(0).get::<bool>().unwrap(),
            "this is a real GNOME session's bus"
        );
        let remote = "org.gnome.Mutter.RemoteDesktop";
        let session = call(
            remote,
            "/org/gnome/Mutter/RemoteDesktop",
            remote,
            "CreateSession",
            None,
        );
        let path = session.child_value(0).str().unwrap().to_owned();
        call(
            remote,
            &path,
            "org.gnome.Mutter.RemoteDesktop.Session",
            "Start",
            None,
        );
        Self::Mutter(bus, path)
    }

    /// Run the commands while the window keeps handling its events.
    pub(crate) fn run(&self, arguments: &str) {
        match self {
            Self::Xdotool => {
                let mut child = std::process::Command::new("xdotool")
                    .args(arguments.split_whitespace())
                    .spawn()
                    .expect("xdotool is installed");
                while child.try_wait().unwrap().is_none() {
                    pump(10);
                }
            }
            Self::Mutter(bus, path) => {
                let session = (bus.clone(), path.clone());
                let arguments = arguments.to_owned();
                let thread = std::thread::spawn(move || mutter_pointer(&session, &arguments));
                while !thread.is_finished() {
                    pump(10);
                }
                thread.join().unwrap();
            }
        }
        pump(60);
    }
}

fn find(widget: &gtk::Widget, matches: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    if matches(widget) {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        if let Some(found) = find(&widget, matches) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

fn label(root: &gtk::Widget, text: &str) -> gtk::Widget {
    find(root, &|widget| {
        widget
            .downcast_ref::<gtk::Label>()
            .is_some_and(|label| label.text() == text && label.is_mapped())
    })
    .unwrap_or_else(|| panic!("{text} is shown"))
}

/// Selected photos are dragged onto an album, the ALBUMS heading or (refused)
/// a Smart Album; a click, a double click and the selection box still work.
#[test]
#[ignore = "moves the pointer: needs xdotool, a private Xvfb display and PIC_PRIVATE_DISPLAY=1"]
fn selected_photos_drag_onto_an_album_and_clicks_still_work() {
    let mouse = Pointer::private();
    let pointer = |arguments: &str| mouse.run(arguments);
    gtk::init().unwrap();
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.execute_batch(crate::db::SCHEMA).unwrap();
    let trips = crate::db::create_album(&connection, "Trips").unwrap().id;
    let mut albums = crate::db::albums(&connection).unwrap();
    let last = crate::db::create_album(&connection, "Last").unwrap().id;
    let mut smart = albums
        .iter()
        .find(|album| album.id == trips)
        .unwrap()
        .clone();
    smart.id = 900;
    smart.name = "Clever".into();
    smart.rules = Some("{}".into());
    albums.push(smart.clone());
    for id in 901..921 {
        smart.id = id;
        smart.name = format!("Clever {id}");
        albums.push(smart.clone());
    }
    albums.extend(
        crate::db::albums(&connection)
            .unwrap()
            .into_iter()
            .filter(|album| album.id == last),
    );

    let noop: Rc<dyn Fn()> = Rc::new(|| {});
    let opened_destination = Rc::new(Cell::new(None::<SidebarFilter>));
    let sidebar = sidebar::build(
        &[],
        &albums,
        crate::db::SidebarCounts::default(),
        {
            let opened = opened_destination.clone();
            move |filter| opened.set(Some(filter))
        },
        noop.clone(),
        noop.clone(),
        noop.clone(),
        noop.clone(),
        Rc::new(|_| {}),
        noop.clone(),
        Rc::new(|_| {}),
        Rc::new(|_| {}),
        Rc::new(|_| {}),
        Rc::new(|_, _| {}),
        Rc::new(|_, _| {}),
        sidebar::FolderDisplayMode::Tree,
        Rc::new(|_| {}),
        sidebar::SidebarVisibility::default(),
    );
    let drops = Rc::new(RefCell::new(Vec::<(Option<i64>, Vec<i64>)>::new()));
    sidebar::connect_photo_drop(&sidebar, {
        let drops = drops.clone();
        Rc::new(move |album, ids| drops.borrow_mut().push((album, ids)))
    });

    let opened = Rc::new(Cell::new(0));
    let gallery = Rc::new(Gallery::new(
        &[],
        148,
        |_| {},
        {
            let opened = opened.clone();
            move |_, _, _| opened.set(opened.get() + 1)
        },
        |_, _, _, _| {},
        |_, _| {},
        |_| {},
    ));
    let photos = (1..=40_i64)
        .map(|id| {
            glib::Object::builder::<PhotoObject>()
                .property("id", id)
                .property("path", format!("/drag/photo-{id}.jpg"))
                .property("filename", format!("photo-{id}.jpg"))
                .property("folder-id", 1_i64)
                .property("folder-path", "/drag")
                .property("original-available", true)
                .build()
        })
        .collect::<Vec<PhotoObject>>();
    gallery.store.splice(0, 0, &photos);
    gallery.current_photos.replace(photos);

    sidebar.set_size_request(280, -1);
    let grid_scroll = gtk::ScrolledWindow::builder().child(&gallery.root).build();
    let wall_scroll = gtk::ScrolledWindow::builder()
        .child(&gallery.folder_sectioned_root)
        .build();
    gallery.attach_sectioned_folder_scroll(&wall_scroll);
    let stack = gtk::Stack::new();
    stack.set_hexpand(true);
    stack.add_named(&grid_scroll, Some("grid"));
    stack.add_named(&wall_scroll, Some("wall"));
    let layout = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    layout.append(&sidebar);
    layout.append(&stack);
    let window = gtk::Window::builder()
        .decorated(false)
        .default_width(1300)
        .default_height(900)
        .child(&layout)
        .build();
    if matches!(mouse, Pointer::Mutter(..)) {
        // A Wayland window does not know where it is: make that the corner.
        window.fullscreen();
    }
    window.present();
    pump(1000);
    // Mutter's virtual mouse only exists from its first event on.
    pointer("mousemove 900 700");
    pump(400);

    let centre = |widget: &gtk::Widget| {
        let bounds = widget.compute_bounds(&window).unwrap();
        (
            (bounds.x() + bounds.width() / 2.0) as i32,
            (bounds.y() + bounds.height() / 2.0) as i32,
        )
    };
    let select = |ids: &[i64]| {
        gallery.selection.unselect_all();
        for id in ids {
            gallery.selection.select_item(*id as u32 - 1, false);
        }
        pump(50);
    };
    let drag = |from: (i32, i32), to: (i32, i32)| {
        // Many small moves, like a hand: GTK answers a drag's first move over
        // a target with "not yet", so a single jump is never accepted.
        let mut path = format!("mousemove {} {} mousedown 1 sleep 0.03", from.0, from.1);
        for step in 1..=10 {
            let x = from.0 + (to.0 - from.0) * step / 10;
            let y = from.1 + (to.1 - from.1) * step / 10;
            path += &format!(" mousemove {x} {y} sleep 0.02");
        }
        for step in [1, 2, 1, 0] {
            path += &format!(" mousemove {} {} sleep 0.04", to.0 + step, to.1);
        }
        pointer(&(path + " mouseup 1"));
        pump(150);
    };
    // The drop arrives some frames after the button comes up.
    let dropped = || {
        let until = Instant::now() + Duration::from_secs(3);
        while drops.borrow().is_empty() && Instant::now() < until {
            pump(20);
        }
        drops.take()
    };
    // Showing the window focuses the sidebar's first row, which opens it.
    opened_destination.set(None);
    let album = centre(&label(sidebar.upcast_ref(), "Trips"));
    let clever = centre(&label(sidebar.upcast_ref(), "Clever"));
    let heading = centre(&label(sidebar.upcast_ref(), "ALBUMS"));

    // All Photos is a GtkGridView; folders and the wall layouts share the
    // other surface.
    for (folders, layout) in [
        (false, PhotoLayout::Grid),
        (true, PhotoLayout::Grid),
        (true, PhotoLayout::Masonry),
        (true, PhotoLayout::Honeycomb),
    ] {
        let surface: gtk::Widget = if folders {
            gallery.group_mode.set(GroupMode::Folder);
            gallery.rebuild_group_ranges();
            gallery.set_layout(layout);
            stack.set_visible_child_name("wall");
            gallery.sectioned_folder.refresh_model();
            gallery.folder_sectioned_root.clone().upcast()
        } else {
            gallery.root.clone().upcast()
        };
        pump(400);
        let photo = |id: i64| {
            let mut tiles = Vec::new();
            collect_tiles(&surface, &mut tiles);
            let tile = tiles
                .into_iter()
                .find(|tile| tile.is_mapped() && tile.photo().is_some_and(|p| p.id() == id))
                .unwrap_or_else(|| panic!("{layout:?}: photo {id} is shown"));
            centre(tile.upcast_ref())
        };
        let selected = || gallery.selected_photo_ids(None);

        select(&[1, 2, 3]);
        drag(photo(2), album);
        assert_eq!(dropped(), [(Some(trips), vec![1, 2, 3])], "{layout:?}");
        assert_eq!(selected(), [1, 2, 3], "{layout:?}: the selection stays");
        drag(photo(2), clever);
        pump(400);
        assert_eq!(drops.take(), [], "{layout:?}: Smart Albums refuse photos");
        drag(photo(2), heading);
        assert_eq!(dropped(), [(None, vec![1, 2, 3])], "{layout:?}: new album");
        assert_eq!(opened_destination.get(), None, "a drop opens nothing");

        // An unselected photo starts the selection box, as before.
        // Diagonal: GTK ignores a box without height.
        let far = photo(8);
        drag((far.0, far.1 + 20), photo(2));
        assert_eq!(drops.take(), []);
        let boxed = selected();
        assert!(
            boxed.contains(&2) && boxed.contains(&8) && !boxed.contains(&1),
            "{layout:?}: selection box, not {boxed:?}"
        );

        let (x, y) = photo(3);
        pointer(&format!("mousemove {x} {y} click 1"));
        assert_eq!(selected(), [3], "{layout:?}: a click selects one photo");
        assert_eq!(opened.get(), 0);
        pump(600);
        pointer(&format!("mousemove {x} {y} click --repeat 2 --delay 60 1"));
        assert_eq!(
            opened.take(),
            1,
            "{layout:?}: double click on a selected photo"
        );
        pump(600);
        let (x, y) = photo(2);
        pointer(&format!("mousemove {x} {y} click --repeat 2 --delay 60 1"));
        assert_eq!(
            opened.take(),
            1,
            "{layout:?}: double click on another photo"
        );
        pump(600);
    }

    // Held still at the list's lower edge over a Smart Album, the list scrolls
    // until the last album is under the pointer, which then takes the photos.
    let list = label(sidebar.upcast_ref(), "Trips")
        .ancestor(gtk::ScrolledWindow::static_type())
        .unwrap();
    let bounds = list.compute_bounds(&window).unwrap();
    let edge = (
        (bounds.x() + bounds.width() / 2.0) as i32,
        (bounds.y() + bounds.height()) as i32 - 12,
    );
    let photo = |id: i64| {
        let mut tiles = Vec::new();
        collect_tiles(gallery.folder_sectioned_root.upcast_ref(), &mut tiles);
        let tile = tiles
            .into_iter()
            .find(|tile| tile.is_mapped() && tile.photo().is_some_and(|p| p.id() == id))
            .unwrap();
        centre(tile.upcast_ref())
    };
    select(&[1, 2]);
    let (x, y) = photo(2);
    let mut path = format!("mousemove {x} {y} mousedown 1 sleep 0.03");
    for step in 1..=10 {
        let x = x + (edge.0 - x) * step / 10;
        let y = y + (edge.1 - y) * step / 10;
        path += &format!(" mousemove {x} {y} sleep 0.02");
    }
    pointer(&(path + " sleep 5 mouseup 1"));
    assert_eq!(
        dropped(),
        [(Some(last), vec![1, 2])],
        "the album scrolled under a still pointer takes the photos"
    );

    // Wayland: a button released before the compositor hears of the drag.
    // The drag never happens, and GTK is not told (GTK issue #8143).
    if let Pointer::Mutter(bus, session) = &mouse {
        pump(600);
        let (x, y) = photo(2);
        pointer(&format!("mousemove {x} {y} mousedown 1 sleep 0.2"));
        let session = (bus.clone(), session.clone());
        // Not handling events meanwhile, as when the app is busy.
        mutter_pointer(
            &session,
            &format!("mousemove {} {y} sleep 0.05 mouseup 1 sleep 0.2", x + 60),
        );
        pump(600);
        let source = gallery
            .folder_sectioned_root
            .observe_controllers()
            .iter::<glib::Object>()
            .find_map(|found| found.unwrap().downcast::<gtk::DragSource>().ok())
            .unwrap();
        assert!(
            source.drag().is_none(),
            "a drag that never started is forgotten"
        );
        list.downcast_ref::<gtk::ScrolledWindow>()
            .unwrap()
            .vadjustment()
            .set_value(0.0);
        select(&[5]);
        drag(photo(5), album);
        assert_eq!(dropped(), [(Some(trips), vec![5])], "the next drag works");
    }
    window.close();
}
