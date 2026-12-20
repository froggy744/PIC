//! Dragging photos onto a sidebar album with a real pointer (xdotool).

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

/// Run xdotool while the window keeps handling its events.
fn pointer(arguments: &str) {
    let mut child = std::process::Command::new("xdotool")
        .args(arguments.split_whitespace())
        .spawn()
        .expect("xdotool is installed");
    while child.try_wait().unwrap().is_none() {
        pump(10);
    }
    pump(60);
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
    assert!(
        std::env::var("PIC_PRIVATE_DISPLAY").is_ok_and(|value| value == "1")
            && std::env::var_os("WAYLAND_DISPLAY").is_none(),
        "never on the real desktop: this test moves the pointer"
    );
    gtk::init().unwrap();
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.execute_batch(crate::db::SCHEMA).unwrap();
    let trips = crate::db::create_album(&connection, "Trips").unwrap().id;
    let mut albums = crate::db::albums(&connection).unwrap();
    let mut smart = albums
        .iter()
        .find(|album| album.id == trips)
        .unwrap()
        .clone();
    smart.id = 900;
    smart.name = "Clever".into();
    smart.rules = Some("{}".into());
    albums.push(smart);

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
    window.present();
    pump(500);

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
    window.close();
}
