use super::folders::toggle_folder_branch;
use super::keyboard::{focused_navigation_row, return_to_sidebar};
use super::section_layout::{divider_drag_began, divider_drag_ended, divider_gestures};
use super::*;

#[test]
fn library_heading_names_the_open_library() {
    assert_eq!(library_heading_text(Some("Walk")), "WALK");
    assert_eq!(library_heading_text(Some("  Spar Ladies ")), "SPAR LADIES");
    assert_eq!(library_heading_text(Some("   ")), "LIBRARY");
    assert_eq!(library_heading_text(None), "LIBRARY");
}

#[test]
#[ignore = "requires a GTK display; run under xvfb-run"]
fn bundled_album_icon_is_available_as_symbolic() {
    gtk::init().unwrap();
    crate::register_bundled_icons();
    let display = gtk::gdk::Display::default().unwrap();
    let theme = gtk::IconTheme::for_display(&display);
    theme.add_resource_path("/picrs/icons");
    assert!(gio::resources_lookup_data(
        "/picrs/icons/scalable/actions/pic-emblem-photos-symbolic.svg",
        gio::ResourceLookupFlags::NONE
    )
    .is_ok());
    assert_eq!(album_icon_name(), "pic-emblem-photos-symbolic");
    let icon = theme.lookup_icon(
        album_icon_name(),
        &[],
        18,
        1,
        gtk::TextDirection::None,
        gtk::IconLookupFlags::empty(),
    );
    assert!(icon.is_symbolic());
    let file = icon.file().expect("album icon file");
    assert!(
        file.uri().starts_with("resource:///picrs/icons/"),
        "resolved icon: {}",
        file.uri()
    );
}

// Wall-clock sleeps do not guarantee that the compositor delivered a frame.
// Wait for completed paints after the section animations, so assertions
// examine allocated rows rather than pending size requests.
fn settle_sidebar_layout(sidebar: &gtk::ScrolledWindow) {
    if !sidebar.is_mapped() {
        pump_sidebar_frames(20);
        return;
    }
    let clock = sidebar.frame_clock().unwrap();
    let painted = Rc::new(Cell::new(false));
    let settled_frames = Rc::new(Cell::new(0));
    let frames_for_paint = settled_frames.clone();
    let painted_for_signal = painted.clone();
    let signal = clock.connect_after_paint(move |_| {
        if frames_for_paint.get() >= 3 {
            painted_for_signal.set(true);
        }
    });
    let animating = unsafe {
        sidebar
            .data::<Rc<Cell<bool>>>(FOLDER_PANE_ANIMATING_KEY)
            .unwrap()
            .as_ref()
            .clone()
    };
    let folder_revealer = stored_widget::<gtk::Revealer>(sidebar, FOLDER_REVEALER_KEY).unwrap();
    let share_list = stored_widget::<gtk::ListBox>(sidebar, SHARE_LIST_KEY).unwrap();
    let share_revealer = share_list
        .ancestor(gtk::Revealer::static_type())
        .unwrap()
        .downcast::<gtk::Revealer>()
        .unwrap();
    let frames_for_tick = settled_frames.clone();
    sidebar.add_tick_callback(move |_, _| {
        let revealers_settled = [&folder_revealer, &share_revealer].iter().all(|revealer| {
            !revealer.is_mapped() || revealer.reveals_child() == revealer.is_child_revealed()
        });
        let shared_slides = share_list
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_then(|scroll| scroll.parent()?.layout_manager())
            .and_downcast::<SlidingRows>()
            .is_some_and(|rows| rows.sliding().is_some());
        if animating.get() || shared_slides || !revealers_settled {
            frames_for_tick.set(0);
            return glib::ControlFlow::Continue;
        }
        frames_for_tick.set(frames_for_tick.get() + 1);
        if frames_for_tick.get() >= 3 {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let context = glib::MainContext::default();
    while !painted.get() && std::time::Instant::now() < deadline {
        while context.pending() && std::time::Instant::now() < deadline {
            context.iteration(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    clock.disconnect(signal);
    assert!(
        painted.get(),
        "GTK did not finish sidebar layout frames within five seconds (display={}, frames={})",
        gtk::gdk::Display::default().unwrap().type_().name(),
        settled_frames.get()
    );
}

fn pump_sidebar_frames(milliseconds: u64) {
    let until = std::time::Instant::now() + std::time::Duration::from_millis(milliseconds);
    let context = glib::MainContext::default();
    while std::time::Instant::now() < until {
        while context.pending() {
            context.iteration(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn expansion_test_sidebar(with_shares: bool) -> gtk::ScrolledWindow {
    let folder = |id, parent_id, name: &str, path: &str| Folder {
        id,
        path: path.to_string(),
        name: name.to_string(),
        parent_id,
        imported_root: parent_id.is_none(),
        watched: false,
        photo_count: 1,
        subfolder_count: 0,
        available: true,
    };
    let mut folders = vec![folder(1, None, "A", "/A"), folder(100, None, "B", "/B")];
    for id in 2..=4 {
        folders.push(folder(
            id,
            Some(1),
            &format!("child{id}"),
            &format!("/A/{id}"),
        ));
    }
    for id in 101..=125 {
        folders.push(folder(
            id,
            Some(100),
            &format!("child{id}"),
            &format!("/B/{id}"),
        ));
    }
    if with_shares {
        for id in 200..=205 {
            folders.push(folder(
                id,
                None,
                &format!("share{id}"),
                &format!("smb://host/{id}"),
            ));
        }
    }
    let noop: Rc<dyn Fn()> = Rc::new(|| {});
    build(
        &folders,
        &[],
        SidebarCounts {
            photos: 30,
            favorites: 0,
            recently_added: 0,
            ratings: [0; 5],
            history: 0,
            collages: 0,
            videos: 0,
        },
        |_| {},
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
        FolderDisplayMode::Tree,
        Rc::new(|_| {}),
        SidebarVisibility::default(),
    )
}

fn double_click_folder(list: &gtk::ListBox, id: i64) {
    let row = row_for_filter(list, SidebarFilter::Folder(id)).unwrap();
    let controllers = row.observe_controllers();
    let gesture = (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .filter_map(|c| c.downcast::<gtk::GestureClick>().ok())
        .find(|g| g.button() == 1)
        .unwrap();
    gesture.emit_by_name::<()>("pressed", &[&2_i32, &0_f64, &0_f64]);
}

fn disclosure_click_folder(list: &gtk::ListBox, id: i64) {
    fn find_disclosure(widget: &gtk::Widget) -> Option<gtk::GestureClick> {
        let controllers = widget.observe_controllers();
        for index in 0..controllers.n_items() {
            if let Some(gesture) = controllers
                .item(index)
                .and_then(|c| c.downcast::<gtk::GestureClick>().ok())
                .filter(|_| widget.width_request() == 12)
            {
                return Some(gesture);
            }
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if let Some(gesture) = find_disclosure(&widget) {
                return Some(gesture);
            }
        }
        None
    }
    let row = row_for_filter(list, SidebarFilter::Folder(id)).unwrap();
    find_disclosure(row.upcast_ref())
        .unwrap()
        .emit_by_name::<()>("pressed", &[&1_i32, &0_f64, &0_f64]);
}

fn reveal_all_folders(sidebar: &gtk::ScrolledWindow) {
    reveal_all(&stored_widget::<gtk::Box>(sidebar, FOLDER_HEADING_KEY).unwrap());
}

/// Right-click `heading` and choose Reveal All.
fn reveal_all(heading: &gtk::Box) {
    let controllers = heading.observe_controllers();
    let right_click = (0..controllers.n_items())
        .filter_map(|i| controllers.item(i))
        .filter_map(|c| c.downcast::<gtk::GestureClick>().ok())
        .find(|g| g.button() == 3)
        .unwrap();
    right_click.emit_by_name::<()>("pressed", &[&1_i32, &0_f64, &0_f64]);
    let popover = heading
        .last_child()
        .unwrap()
        .downcast::<gtk::Popover>()
        .unwrap();
    let button = popover
        .child()
        .unwrap()
        .first_child()
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    button.emit_clicked();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn sidebar_rows_share_alignment_and_right_aligned_counts() {
    gtk::init().unwrap();
    let display = gtk::gdk::Display::default().unwrap();
    crate::css::install_foundation(&display);
    let theme = gtk::CssProvider::new();
    theme.load_from_string(include_str!("../../themes/standard/theme.css"));
    gtk::style_context_add_provider_for_display(
        &display,
        &theme,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
    );
    let sidebar = expansion_test_sidebar(true);
    let albums = stored_widget::<gtk::ListBox>(&sidebar, ALBUM_LIST_KEY).unwrap();
    let on_delete: Rc<dyn Fn(i64)> = Rc::new(|_| {});
    append_album_filter(
        &albums,
        &Album {
            id: 1,
            name: "A longer album name".into(),
            created_at: 0,
            photo_count: 23,
            cover_frame: None,
            cover_photo_id: None,
            rules: None,
            system: None,
        },
        &on_delete,
    );
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);
    let folders = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
    disclosure_click_folder(&folders, 1);
    settle_sidebar_layout(&sidebar);

    let shares = stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY).unwrap();
    let headings = [LIBRARY_HEADING_KEY, ALBUM_HEADING_KEY, FOLDER_HEADING_KEY]
        .map(|key| stored_widget::<gtk::Box>(&sidebar, key).unwrap().upcast())
        .into_iter()
        .chain(shares.first_child());
    for heading in headings {
        let label = heading.first_child().and_downcast::<gtk::Label>().unwrap();
        assert_eq!(
            label.compute_bounds(&sidebar).unwrap().x(),
            20.0,
            "{}",
            label.text()
        );
    }

    let mut count_right_edge = None;
    for (key, filter, nested) in [
        (LIBRARY_LIST_KEY, SidebarFilter::All, false),
        (ALBUM_LIST_KEY, SidebarFilter::Album(1), false),
        (SHARE_LIST_KEY, SidebarFilter::Folder(200), false),
        (FOLDER_LIST_KEY, SidebarFilter::Folder(1), false),
        (FOLDER_LIST_KEY, SidebarFilter::Folder(2), true),
    ] {
        let list = stored_widget::<gtk::ListBox>(&sidebar, key).unwrap();
        let row = row_for_filter(&list, filter).unwrap();
        let count = unsafe { row.data::<gtk::Label>(FILTER_COUNT_LABEL_KEY).unwrap() };
        let count = unsafe { count.as_ref() };
        let count_bounds = count.compute_bounds(&sidebar).unwrap();
        let right = count_bounds.x() + count_bounds.width();
        assert_eq!(count.xalign(), 1.0, "{filter:?}");
        assert_eq!(*count_right_edge.get_or_insert(right), right, "{filter:?}");

        let leading = row.child().unwrap().first_child().unwrap();
        let slot = if nested {
            leading.next_sibling().unwrap()
        } else {
            leading
        };
        let icon = slot.first_child().and_downcast::<gtk::Image>().unwrap();
        let title = slot.next_sibling().unwrap();
        let title = if title.is::<gtk::Box>() {
            title.first_child().unwrap()
        } else {
            title
        };
        let icon_bounds = icon.compute_bounds(&sidebar).unwrap();
        let title_bounds = title.compute_bounds(&sidebar).unwrap();
        let middle_y = |bounds: gtk::graphene::Rect| bounds.y() + bounds.height() / 2.0;
        assert_eq!(icon.pixel_size(), 16, "{filter:?}");
        assert!(
            (middle_y(icon_bounds) - middle_y(title_bounds)).abs() <= 1.0,
            "{filter:?}"
        );
        assert!(
            (middle_y(count_bounds) - middle_y(title_bounds)).abs() <= 1.0,
            "{filter:?}"
        );
        if nested {
            assert!(
                icon_bounds.x() > 20.0 && title_bounds.x() > 44.0,
                "{filter:?}"
            );
        } else {
            assert_eq!(icon_bounds.x(), 20.0, "{filter:?}");
            assert_eq!(title_bounds.x(), 44.0, "{filter:?}");
        }
    }
    window.close();
}

/// #296: a squeeze from a shorter window is shown but never saved; the
/// saved heights come back when the room returns. Only a drag that ends
/// somewhere else saves a height.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn section_heights_survive_a_squeeze_and_only_a_drag_saves() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    let saved = Rc::new(RefCell::new(Vec::new()));
    {
        let saved = saved.clone();
        connect_section_heights_changed(
            &sidebar,
            Rc::new(move |heights| saved.borrow_mut().push(heights)),
        );
    }
    set_section_heights(&sidebar, SectionHeights::saved(Some(150), Some(120)));
    // The spacer takes room from the sidebar the way a shorter window does.
    let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layout.append(&spacer);
    layout.append(&sidebar);
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&layout));
    window.present();
    settle_sidebar_layout(&sidebar);

    let albums = stored_widget::<gtk::Paned>(&sidebar, SECTION_PANED_KEY).unwrap();
    let folder_share = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
    let folder_scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
    let shown = || {
        (
            albums.position() - albums.min_position(),
            folder_share.max_position() - folder_share.position(),
        )
    };
    assert_eq!(shown(), (150, 120), "saved heights at startup");
    let roomy_folders = folder_scroll.height();

    // Take all of Folders' spare room and 60 px more.
    spacer.set_size_request(-1, roomy_folders - FOLDER_MIN_ROWS_HEIGHT + 60);
    settle_sidebar_layout(&sidebar);
    let (squeezed_albums, squeezed_shared) = shown();
    assert!(
        folder_scroll.height() < roomy_folders,
        "Folders gives way first: {} -> {}",
        roomy_folders,
        folder_scroll.height()
    );
    assert!(
        folder_scroll.height() >= FOLDER_MIN_ROWS_HEIGHT,
        "Folders keeps its two-row minimum: {}",
        folder_scroll.height()
    );
    assert!(
        squeezed_shared < 120 && squeezed_shared >= 40 && squeezed_albums == 150,
        "Shared is squeezed before Albums: albums={squeezed_albums} shared={squeezed_shared}"
    );

    spacer.set_size_request(-1, 0);
    settle_sidebar_layout(&sidebar);
    assert_eq!(
        shown(),
        (150, 120),
        "the room came back, so did the heights"
    );
    assert_eq!(folder_scroll.height(), roomy_folders);
    assert!(saved.borrow().is_empty(), "nothing but a drag saves");

    // GtkPaned turns down a press beside its divider, and says so with these
    // two. The divider moving between two such presses is not a drag.
    let gesture = divider_gestures(&albums).into_iter().next().unwrap();
    for position in [150, 170] {
        albums.set_position(albums.min_position() + position);
        gesture.emit_by_name::<()>("drag-end", &[&0.0_f64, &0.0_f64]);
        gesture.emit_by_name::<()>("drag-begin", &[&0.0_f64, &0.0_f64]);
    }
    assert!(saved.borrow().is_empty(), "a click elsewhere is no drag");
    settle_sidebar_layout(&sidebar);

    // A press that does not move the divider saves nothing; one that
    // does saves the height it ended at.
    divider_drag_began(&sidebar, &albums, 0);
    divider_drag_ended(&sidebar, &albums, Divider::Albums, 0, false);
    assert!(saved.borrow().is_empty(), "a click is not a choice");
    divider_drag_began(&sidebar, &albums, 0);
    albums.set_position(albums.min_position() + 200);
    divider_drag_ended(&sidebar, &albums, Divider::Albums, 0, false);
    assert_eq!(
        saved.borrow().as_slice(),
        &[SectionHeights::saved(Some(200), Some(120))]
    );
    settle_sidebar_layout(&sidebar);
    assert_eq!(shown(), (200, 120), "the dragged height stays");

    window.close();
    settle_sidebar_layout(&sidebar);
}

/// Tab jumps between the sidebar and the grid; Shift+Tab steps through
/// the shown sections, each on its remembered row. Focus moves never
/// select (so never load), and with no section left the grid keeps focus.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn tab_jumps_to_the_grid_and_shift_tab_steps_through_sections() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    let grid = gtk::Button::with_label("grid");
    {
        let target = grid.clone();
        set_keyboard_grid_target(
            &sidebar,
            Rc::new(move || target.clone().upcast()),
            &[grid.clone().upcast()],
        );
    }
    let layout = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    layout.append(&sidebar);
    layout.append(&grid);
    let window = gtk::Window::new();
    window.set_default_size(700, 1000);
    window.set_child(Some(&layout));
    window.present();
    settle_sidebar_layout(&sidebar);

    let library = stored_widget::<gtk::ListBox>(&sidebar, LIBRARY_LIST_KEY).unwrap();
    let folders = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
    let shares = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
    let none = gtk::gdk::ModifierType::empty();
    let shift = gtk::gdk::ModifierType::SHIFT_MASK;
    let focus = || focused_navigation_row(&sidebar);
    let selected = || {
        [&library, &folders, &shares]
            .iter()
            .filter_map(|list| list.selected_row())
            .collect::<Vec<_>>()
    };
    set_active_filter(&sidebar, SidebarFilter::Folder(1));
    let browsing = row_for_filter(&folders, SidebarFilter::Folder(1)).unwrap();
    grid.grab_focus();

    // Back from the grid lands on the destination being browsed.
    return_to_sidebar(&sidebar, gtk::gdk::Key::Tab, none);
    assert_eq!(focus(), Some(browsing.clone()));
    // Tab goes straight to the grid.
    handle_keyboard_navigation(&sidebar, gtk::gdk::Key::Tab, none);
    assert!(grid.has_focus(), "Tab jumps to the grid");
    return_to_sidebar(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
    assert_eq!(focus(), Some(browsing.clone()), "Shift+Tab returns too");

    // Shift+Tab: Folders -> Shared -> Library (wraps), focus only.
    handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
    assert!(focus().is_some_and(|row| row.parent() == Some(shares.clone().upcast())));
    handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
    assert!(focus().is_some_and(|row| row.parent() == Some(library.clone().upcast())));
    assert_eq!(
        selected(),
        vec![browsing.clone()],
        "focus moves load nothing"
    );

    // Down opens the next Library row; that section now remembers it.
    handle_keyboard_navigation(&sidebar, gtk::gdk::Key::Down, none);
    let library_row = focus().unwrap();
    // (The window clears other sections' selection when it navigates;
    // this sidebar's navigation callback does nothing.)
    assert_eq!(library.selected_row(), Some(library_row.clone()));
    // Folders remembers Folder 1, Library its own row.
    handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
    assert_eq!(focus(), Some(browsing.clone()));
    handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
    handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
    assert_eq!(focus(), Some(library_row.clone()));

    // A collapsed section is skipped: Library -> Folders -> Library.
    let share_heading = stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY)
        .unwrap()
        .first_child()
        .unwrap();
    share_heading
        .last_child()
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    settle_sidebar_layout(&sidebar);
    library_row.grab_focus();
    handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
    assert_eq!(focus(), Some(browsing.clone()));
    handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
    assert_eq!(
        focus(),
        Some(library_row.clone()),
        "collapsed Shared is skipped"
    );

    // With every section hidden, the grid keeps focus.
    apply_visibility(
        &sidebar,
        SidebarVisibility {
            library: false,
            albums: false,
            folders: false,
            network_shares: false,
            ..SidebarVisibility::default()
        },
    );
    settle_sidebar_layout(&sidebar);
    grid.grab_focus();
    let propagation = return_to_sidebar(&sidebar, gtk::gdk::Key::Tab, none);
    assert_eq!(propagation, glib::Propagation::Stop);
    assert!(
        grid.has_focus(),
        "no section to land in: the grid keeps focus"
    );

    window.close();
    settle_sidebar_layout(&sidebar);
}

/// Left and Right only move within the folder tree: opening or closing a
/// branch rebuilds the rows, and focus stays on the folder's new row, so
/// the next arrow is still the sidebar's and never reaches the grid.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn left_and_right_keep_focus_in_the_folder_tree() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(false);
    let grid = gtk::Button::with_label("grid");
    let layout = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    layout.append(&sidebar);
    layout.append(&grid);
    let window = gtk::Window::new();
    window.set_default_size(700, 1000);
    window.set_child(Some(&layout));
    window.present();
    settle_sidebar_layout(&sidebar);

    let folders = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
    let none = gtk::gdk::ModifierType::empty();
    let row = |id| row_for_filter(&folders, SidebarFilter::Folder(id)).unwrap();
    let expanded = |id| {
        sidebar_state(&sidebar)
            .unwrap()
            .borrow()
            .expanded_folders
            .contains(&id)
    };
    let press = |key| {
        let propagation = handle_keyboard_navigation(&sidebar, key, none);
        assert_eq!(
            propagation,
            glib::Propagation::Stop,
            "{key:?} stays in the sidebar"
        );
    };
    set_active_filter(&sidebar, SidebarFilter::Folder(1));
    row(1).grab_focus();

    // Right on a closed folder opens it and stays on it.
    press(gtk::gdk::Key::Right);
    assert!(expanded(1));
    assert_eq!(
        focused_navigation_row(&sidebar),
        Some(row(1)),
        "Right opens, focus stays"
    );
    // Right on an open folder steps to its first subfolder.
    press(gtk::gdk::Key::Right);
    assert_eq!(focused_navigation_row(&sidebar), Some(row(2)));
    // Right on a folder without subfolders does nothing.
    press(gtk::gdk::Key::Right);
    assert_eq!(focused_navigation_row(&sidebar), Some(row(2)));
    // Left goes to the parent, then closes it and stays on it.
    press(gtk::gdk::Key::Left);
    assert_eq!(focused_navigation_row(&sidebar), Some(row(1)));
    press(gtk::gdk::Key::Left);
    assert!(!expanded(1));
    assert_eq!(
        focused_navigation_row(&sidebar),
        Some(row(1)),
        "Left closes, focus stays"
    );
    assert!(!grid.has_focus());

    window.close();
    settle_sidebar_layout(&sidebar);
}

/// Rebuilding the folder rows (a scan or watched folder refresh, the tree
/// button, a disclosure click) keeps keyboard focus on the same folder, or on
/// its nearest shown parent, and never takes focus from elsewhere.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn an_opened_album_scrolls_into_view_in_the_sidebar() {
    gtk::init().unwrap();
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.execute_batch(crate::db::SCHEMA).unwrap();
    for album in 1..=40 {
        crate::db::create_album(&connection, &format!("Album {album:02}")).unwrap();
    }
    let albums = crate::db::albums(&connection).unwrap();
    let sidebar = expansion_test_sidebar(false);
    refresh_album_rows(&sidebar, &albums, &(Rc::new(|_| {}) as Rc<dyn Fn(i64)>));
    let window = gtk::Window::builder()
        .default_width(280)
        .default_height(800)
        .child(&sidebar)
        .build();
    window.present();
    settle_sidebar_layout(&sidebar);
    let list = stored_widget::<gtk::ListBox>(&sidebar, ALBUM_LIST_KEY).unwrap();
    let scroll = list
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
        .unwrap();
    let place = |album: &crate::db::Album| {
        let row = row_for_filter(&list, SidebarFilter::Album(album.id)).unwrap();
        let bounds = row.compute_bounds(&scroll).unwrap();
        (bounds.y(), bounds.y() + bounds.height())
    };
    let in_view = |album| place(album).0 >= -0.5 && place(album).1 <= scroll.height() as f32 + 0.5;

    for album in [&albums[35], &albums[2], &albums[39]] {
        assert!(!in_view(album), "{} starts out of view", album.name);
        set_active_filter(&sidebar, SidebarFilter::Album(album.id));
        pump_sidebar_frames(300);
        assert!(in_view(album), "{}: {:?}", album.name, place(album));
    }
    // A row already in view is not moved away from the pointer.
    let before = scroll.vadjustment().value();
    set_active_filter(&sidebar, SidebarFilter::Album(albums[38].id));
    pump_sidebar_frames(300);
    assert_eq!(scroll.vadjustment().value(), before);
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn rebuilding_folder_rows_keeps_focus_in_the_tree() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(false);
    let grid = gtk::Button::with_label("grid");
    let layout = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    layout.append(&sidebar);
    layout.append(&grid);
    let window = gtk::Window::new();
    window.set_default_size(700, 1000);
    window.set_child(Some(&layout));
    window.present();
    settle_sidebar_layout(&sidebar);

    let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
    let folders = unsafe {
        list.data::<Vec<Folder>>("picasa-folder-cache")
            .unwrap()
            .as_ref()
    }
    .clone();
    let row = |id| row_for_filter(&list, SidebarFilter::Folder(id));
    let noop: Rc<dyn Fn()> = Rc::new(|| {});
    set_active_filter(&sidebar, SidebarFilter::Folder(1));
    disclosure_click_folder(&list, 1);
    settle_sidebar_layout(&sidebar);
    row(3).unwrap().grab_focus();

    refresh_folder_rows(&sidebar, &folders, &noop);
    assert_eq!(focused_navigation_row(&sidebar), row(3), "folder refresh");
    assert_eq!(
        list.selected_row(),
        row(1),
        "the browsed folder stays marked"
    );

    // A full refresh (folder removed, drive back online) keeps it as well,
    // and the marker of the folder being scrolled through.
    set_scroll_location(&sidebar, Some(4));
    pump_sidebar_frames(50);
    refresh(&sidebar, &folders, SidebarCounts::default(), noop.clone());
    assert_eq!(focused_navigation_row(&sidebar), row(3), "full refresh");
    assert!(row(4).unwrap().has_css_class("sidebar-scroll-location"));
    assert_eq!(list.selected_row(), row(1));

    // The focused subfolder is no longer shown: its parent takes the focus.
    set_folder_display_mode(&sidebar, FolderDisplayMode::ImportedOnly);
    assert!(row(3).is_none());
    assert_eq!(focused_navigation_row(&sidebar), row(1), "imported folders");

    grid.grab_focus();
    set_folder_display_mode(&sidebar, FolderDisplayMode::Tree);
    refresh_folder_rows(&sidebar, &folders, &noop);
    assert!(
        grid.has_focus(),
        "a rebuild never takes focus from the photos"
    );

    window.close();
    settle_sidebar_layout(&sidebar);
}

/// Menu and Shift+F10 open the focused row's menu, F2 renames its album, and
/// an open menu keeps its own keys until it gives focus back to the row.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn a_focused_row_opens_its_menu_and_renames_from_the_keyboard() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(false);
    let window = gtk::ApplicationWindow::builder()
        .default_width(400)
        .default_height(1000)
        .child(&sidebar)
        .build();
    let renamed = Rc::new(Cell::new(0_i64));
    let rename = gtk::gio::SimpleAction::new(
        RENAME_ALBUM_ACTION.trim_start_matches("win."),
        Some(glib::VariantTy::INT64),
    );
    rename.connect_activate({
        let renamed = renamed.clone();
        move |_, id| renamed.set(id.and_then(|id| id.get()).unwrap())
    });
    window.add_action(&rename);
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.execute_batch(crate::db::SCHEMA).unwrap();
    let id = crate::db::create_album(&connection, "Trips").unwrap().id;
    let albums = crate::db::albums(&connection).unwrap();
    let on_delete: Rc<dyn Fn(i64)> = Rc::new(|_| {});
    refresh_album_rows(&sidebar, &albums, &on_delete);
    window.present();
    settle_sidebar_layout(&sidebar);

    let none = gtk::gdk::ModifierType::empty();
    let shift = gtk::gdk::ModifierType::SHIFT_MASK;
    let list = stored_widget::<gtk::ListBox>(&sidebar, ALBUM_LIST_KEY).unwrap();
    let folders = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
    let press = |key, held| handle_keyboard_navigation(&sidebar, key, held);
    let focus = || gtk::prelude::RootExt::focus(&window);
    let popover = |row: &gtk::ListBoxRow| {
        std::iter::successors(row.first_child(), |child| child.next_sibling())
            .find_map(|child| child.downcast::<gtk::Popover>().ok())
    };

    let row = |id| row_for_filter(&list, SidebarFilter::Album(id)).unwrap();
    row(id).grab_focus();
    // Album edits rebuild the rows: focus stays on the album.
    refresh_album_rows(&sidebar, &albums, &on_delete);
    assert_eq!(focused_navigation_row(&sidebar), Some(row(id)));

    assert_eq!(press(gtk::gdk::Key::F2, none), glib::Propagation::Stop);
    assert_eq!(renamed.get(), id);

    let folder = row_for_filter(&folders, SidebarFilter::Folder(1)).unwrap();
    for (row, key, held) in [
        (row(id), gtk::gdk::Key::Menu, none),
        (folder, gtk::gdk::Key::F10, shift),
    ] {
        row.grab_focus();
        assert_eq!(press(key, held), glib::Propagation::Stop);
        pump_sidebar_frames(200);
        let menu = popover(&row).expect("the row's menu is open");
        assert!(menu.is_mapped());
        assert!(focus_in_row_menu(focus()), "focus is in the menu");
        assert_eq!(
            press(gtk::gdk::Key::Down, none),
            glib::Propagation::Proceed,
            "Down moves in the menu, not between rows"
        );
        menu.popdown();
        pump_sidebar_frames(300);
        assert_eq!(focused_navigation_row(&sidebar), Some(row.clone()));
        assert!(!focus_in_row_menu(focus()));
        assert!(popover(&row).is_none(), "a closed menu leaves the row");
    }
    window.close();
    settle_sidebar_layout(&sidebar);
}

/// Collapsed sections come back collapsed at startup without being
/// saved again, and expanding them returns their saved heights.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn collapsed_sections_restore_and_keep_their_heights() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    set_section_heights(&sidebar, SectionHeights::saved(Some(100), Some(120)));
    // As at startup: shown before the change handler is connected.
    set_sections_open(
        &sidebar,
        SectionsOpen {
            library: false,
            albums: false,
            folders: true,
            shared: false,
        },
    );
    let reported = Rc::new(RefCell::new(Vec::new()));
    {
        let reported = reported.clone();
        connect_sections_open_changed(
            &sidebar,
            Rc::new(move |open| reported.borrow_mut().push(open)),
        );
    }
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);

    let albums = stored_widget::<gtk::Paned>(&sidebar, SECTION_PANED_KEY).unwrap();
    let folder_share = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
    let library = stored_widget::<gtk::Revealer>(&sidebar, LIBRARY_REVEALER_KEY).unwrap();
    let share_list = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
    let shares = share_list
        .ancestor(gtk::Revealer::static_type())
        .unwrap()
        .downcast::<gtk::Revealer>()
        .unwrap();
    assert!(!library.reveals_child(), "Library restored collapsed");
    assert!(albums.start_child().is_none(), "Albums restored collapsed");
    assert!(!shares.reveals_child(), "Shared restored collapsed");
    assert!(
        folder_share.start_child().is_some(),
        "Folders restored open"
    );
    assert!(reported.borrow().is_empty(), "restoring saves nothing");

    stored_widget::<gtk::Button>(&sidebar, ALBUM_INDICATOR_KEY)
        .unwrap()
        .emit_clicked();
    // settle_sidebar_layout follows the Folders animation only.
    pump_sidebar_frames(u64::from(ALBUM_PANE_ANIMATION_MS) + 150);
    settle_sidebar_layout(&sidebar);
    assert_eq!(
        albums.position() - albums.min_position(),
        100,
        "Albums returns to its saved height"
    );
    let share_heading = stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY)
        .unwrap()
        .first_child()
        .unwrap();
    share_heading
        .last_child()
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    settle_sidebar_layout(&sidebar);
    assert_eq!(
        folder_share.max_position() - folder_share.position(),
        120,
        "Shared returns to its saved height"
    );
    assert_eq!(
        reported.borrow().last(),
        Some(&SectionsOpen {
            library: false,
            albums: true,
            folders: true,
            shared: true,
        }),
        "each expand is saved"
    );

    window.close();
    settle_sidebar_layout(&sidebar);
}

/// A divider moved with the keyboard (F8, arrow keys) is a choice too.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn a_keyboard_divider_move_is_saved() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    set_section_heights(&sidebar, SectionHeights::saved(Some(100), Some(120)));
    let saved = Rc::new(RefCell::new(Vec::new()));
    {
        let saved = saved.clone();
        connect_section_heights_changed(
            &sidebar,
            Rc::new(move |heights| saved.borrow_mut().push(heights)),
        );
    }
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);

    let albums = stored_widget::<gtk::Paned>(&sidebar, SECTION_PANED_KEY).unwrap();
    albums.set_focusable(true);
    albums.grab_focus();
    assert!(albums.is_focus(), "the divider takes keyboard focus");
    let handled = albums.emit_by_name::<bool>("move-handle", &[&gtk::ScrollType::StepDown]);
    assert!(handled, "GTK still answers for the key");
    let moved = albums.position() - albums.min_position();
    assert_ne!(moved, 100, "the arrow key moved the divider");
    assert_eq!(
        saved.borrow().last(),
        Some(&SectionHeights::saved(Some(moved), Some(120)))
    );
    settle_sidebar_layout(&sidebar);
    assert_eq!(
        albums.position() - albums.min_position(),
        moved,
        "the keyboard height stays"
    );

    window.close();
    settle_sidebar_layout(&sidebar);
}

/// #296: the two-row minimum only applies while the window is
/// squeezed. Revealing Folders (its toggle, or a search reveal) gives
/// it all the room Albums and Shared leave, never just two rows.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn revealing_folders_fills_the_remaining_room() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    set_section_heights(&sidebar, SectionHeights::saved(Some(100), Some(120)));
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);
    let paned = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
    let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
    let indicator = stored_widget::<gtk::Button>(&sidebar, FOLDER_INDICATOR_KEY).unwrap();
    let open_height = scroll.height();
    assert!(
        open_height > 3 * FOLDER_MIN_ROWS_HEIGHT,
        "Folders starts with the remaining room: {open_height}"
    );

    // Collapse, then reveal with the toggle.
    indicator.emit_clicked();
    settle_sidebar_layout(&sidebar);
    assert!(paned.start_child().is_none());
    indicator.emit_clicked();
    settle_sidebar_layout(&sidebar);
    assert_eq!(
        (paned.max_position() - paned.position(), scroll.height()),
        (120, open_height),
        "the toggle reveals Folders at the remaining room, not two rows"
    );

    // Collapse, then reveal through search.
    indicator.emit_clicked();
    settle_sidebar_layout(&sidebar);
    assert!(paned.start_child().is_none());
    set_active_filter(&sidebar, SidebarFilter::Folder(125));
    scroll_to_folder(&sidebar, 125);
    settle_sidebar_layout(&sidebar);
    assert_eq!(
        (paned.max_position() - paned.position(), scroll.height()),
        (120, open_height),
        "a search reveal opens Folders at the remaining room, not two rows"
    );

    window.close();
    settle_sidebar_layout(&sidebar);
}

/// Opening or closing a section moves its rows and the divider below them as
/// one: no empty gap between them (owner, 2026-12-30).
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn a_sections_rows_slide_with_its_divider() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    set_section_heights(&sidebar, SectionHeights::saved(Some(100), Some(120)));
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);

    let clock = sidebar.frame_clock().unwrap();
    for (name, paned, list, toggle) in [
        (
            "Folders",
            FOLDER_SHARE_PANED_KEY,
            FOLDER_LIST_KEY,
            FOLDER_INDICATOR_KEY,
        ),
        (
            "Albums",
            SECTION_PANED_KEY,
            ALBUM_LIST_KEY,
            ALBUM_INDICATOR_KEY,
        ),
    ] {
        let paned = stored_widget::<gtk::Paned>(&sidebar, paned).unwrap();
        let rows = stored_widget::<gtk::ListBox>(&sidebar, list)
            .unwrap()
            .ancestor(gtk::ScrolledWindow::static_type())
            .unwrap();
        let toggle = stored_widget::<gtk::Button>(&sidebar, toggle).unwrap();
        for way in ["closing", "opening"] {
            let seen = Rc::new(RefCell::new(Vec::new()));
            let signal = clock.connect_after_paint({
                let (seen, paned, rows) = (seen.clone(), paned.clone(), rows.clone());
                move |_| {
                    if paned.start_child().is_some() {
                        let bounds = rows.compute_bounds(&paned).unwrap();
                        let end = (bounds.y() + bounds.height()).round() as i32;
                        seen.borrow_mut().push((end, paned.position()));
                    }
                }
            });
            toggle.emit_clicked();
            pump_sidebar_frames(u64::from(ALBUM_PANE_ANIMATION_MS) + 150);
            settle_sidebar_layout(&sidebar);
            clock.disconnect(signal);
            let mut seen = seen.take();
            seen.dedup();
            assert!(seen.len() > 3, "{name} {way} is a slide: {seen:?}");
            assert!(
                seen.iter().all(|(rows_end, divider)| rows_end == divider),
                "{name} {way}: rows end at the divider: {seen:?}"
            );
        }
    }

    // Closed, Shared is its heading only: hidden rows keep no room.
    let shared = stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY).unwrap();
    let heading = shared.first_child().unwrap();
    let toggle = heading.last_child().and_downcast::<gtk::Button>().unwrap();
    toggle.emit_clicked();
    settle_sidebar_layout(&sidebar);
    let heading_height = heading.measure(gtk::Orientation::Vertical, -1).1;
    assert_eq!(shared.height(), heading_height, "only the heading is left");

    window.close();
    settle_sidebar_layout(&sidebar);
}

/// A double click on Library's divider while all its rows already show leaves
/// it where it is (owner, 2026-12-30: it went up and down a little).
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn fitting_a_fitted_library_does_not_move_it() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    set_section_heights(&sidebar, SectionHeights::default().with_library(Some(60)));
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);
    let rows = stored_widget::<gtk::ScrolledWindow>(&sidebar, LIBRARY_SCROLL_KEY).unwrap();
    let fit = || {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let signal = sidebar.frame_clock().unwrap().connect_after_paint({
            let (seen, rows) = (seen.clone(), rows.clone());
            move |_| seen.borrow_mut().push(rows.height())
        });
        section_layout::fit_section(&sidebar, Divider::Library);
        pump_sidebar_frames(u64::from(ALBUM_PANE_ANIMATION_MS) + 150);
        settle_sidebar_layout(&sidebar);
        sidebar.frame_clock().unwrap().disconnect(signal);
        let mut seen = seen.take();
        seen.dedup();
        seen
    };

    let grown = fit();
    assert!(grown.len() > 3, "it grows to its rows: {grown:?}");
    assert!(
        grown.windows(2).all(|pair| pair[0] <= pair[1]),
        "without a step back: {grown:?}"
    );
    assert_eq!(fit(), [rows.height()], "nothing left to fit");

    window.close();
    settle_sidebar_layout(&sidebar);
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn folder_expansion_scrolls_without_moving_dividers() {
    gtk::init().unwrap();
    for with_shares in [false, true] {
        let sidebar = expansion_test_sidebar(with_shares);
        let window = gtk::Window::new();
        window.set_default_size(340, 1000);
        window.set_child(Some(&sidebar));
        window.present();
        settle_sidebar_layout(&sidebar);
        let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
        let paned = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
        let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
        let old_height = scroll.height();
        let old_position = paned.position();
        set_active_filter(&sidebar, SidebarFilter::Folder(1));
        double_click_folder(&list, 1);
        settle_sidebar_layout(&sidebar);
        // #296: Folders already has the space Albums and Shared leave,
        // so a branch scrolls instead of moving a divider.
        assert_eq!(
            (paned.position(), scroll.height()),
            (old_position, old_height),
            "a branch must not move the Shared divider: shares={with_shares} rows={}",
            folder_rows(&list).len()
        );
        assert_eq!(current_filter(&sidebar), Some(SidebarFilter::Folder(1)));
        assert!(scroll.vadjustment().upper() <= scroll.vadjustment().page_size() + 1.0,
            "a small expanded branch should fit without dragging: shares={with_shares} upper={} page={} height={} measured={:?} rowsum={}", scroll.vadjustment().upper(), scroll.vadjustment().page_size(), scroll.height(), list.measure(gtk::Orientation::Vertical, scroll.width()), list_natural_height_for_rows(&list, usize::MAX));
        double_click_folder(&list, 100);
        settle_sidebar_layout(&sidebar);
        let adjustment = scroll.vadjustment();
        assert!(
            adjustment.upper() > adjustment.page_size(),
            "large trees should scroll"
        );
        let parent = row_for_filter(&list, SidebarFilter::Folder(100)).unwrap();
        let child = row_for_filter(&list, SidebarFilter::Folder(101)).unwrap();
        let parent_bounds = parent.compute_bounds(&scroll).unwrap();
        let child_bounds = child.compute_bounds(&scroll).unwrap();
        assert!(
            parent_bounds.y() >= -1.0,
            "expanded parent must stay visible"
        );
        assert!(
            child_bounds.y() + child_bounds.height() <= scroll.height() as f32 + 1.0,
            "first revealed child must be brought into view"
        );
        let shares = stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY).unwrap();
        assert!(shares.height() > 0, "share heading remains reachable");
        if with_shares {
            let share_list = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
            let share_scroll = share_list
                .ancestor(gtk::ScrolledWindow::static_type())
                .unwrap()
                .downcast::<gtk::ScrolledWindow>()
                .unwrap();
            let first = share_list.first_child().unwrap();
            let (_, row_height, _, _) = first.measure(gtk::Orientation::Vertical, -1);
            assert!(
                share_scroll.height() >= row_height * 3 - 1,
                "populated Network Shares keeps a usable viewport"
            );
        }
        let expanded_height = scroll.height();
        let split = paned.position();
        disclosure_click_folder(&list, 100);
        settle_sidebar_layout(&sidebar);
        assert_eq!(paned.position(), split, "collapse must preserve the split");
        disclosure_click_folder(&list, 100);
        settle_sidebar_layout(&sidebar);
        assert_eq!(
            paned.position(),
            split,
            "the disclosure arrow scrolls too; it never moves a divider"
        );

        // A collapsed shares section should release its viewport to Folders.
        let share_heading = shares.first_child().unwrap();
        share_heading
            .last_child()
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        settle_sidebar_layout(&sidebar);
        double_click_folder(&list, 100);
        double_click_folder(&list, 100);
        settle_sidebar_layout(&sidebar);
        assert!(
            scroll.height() > expanded_height,
            "collapsed shares release spare space"
        );
        let shares_bounds = share_heading.compute_bounds(&sidebar).unwrap();
        assert!(shares_bounds.y() + shares_bounds.height() <= sidebar.height() as f32 + 1.0);

        // Reveal All must reattach a collapsed pane and clamp its animation target.
        stored_widget::<gtk::Button>(&sidebar, FOLDER_INDICATOR_KEY)
            .unwrap()
            .emit_clicked();
        settle_sidebar_layout(&sidebar);
        assert!(paned.start_child().is_none());
        reveal_all_folders(&sidebar);
        settle_sidebar_layout(&sidebar);
        assert!(paned.start_child().is_some());
        assert_eq!(folder_rows(&list).len(), 30);
        assert!(scroll.height() > 70);
        assert!(paned.position() <= paned.max_position());

        apply_visibility(
            &sidebar,
            SidebarVisibility {
                network_shares: false,
                ..SidebarVisibility::default()
            },
        );
        settle_sidebar_layout(&sidebar);
        double_click_folder(&list, 100);
        double_click_folder(&list, 100);
        settle_sidebar_layout(&sidebar);
        assert!(!shares.is_visible());
        assert!(
            paned.position() >= paned.max_position() - 1,
            "hidden shares release all spare space"
        );

        // A rapid expand/collapse must cancel its pending growth and scroll request.
        double_click_folder(&list, 100);
        settle_sidebar_layout(&sidebar);
        paned.set_position(70);
        settle_sidebar_layout(&sidebar);
        double_click_folder(&list, 100);
        double_click_folder(&list, 100);
        settle_sidebar_layout(&sidebar);
        assert_eq!(paned.position(), 70);
        set_active_filter(&sidebar, SidebarFilter::All);
        set_scroll_location(&sidebar, Some(2));
        settle_sidebar_layout(&sidebar);
        assert!(row_for_filter(&list, SidebarFilter::Folder(2))
            .unwrap()
            .has_css_class("sidebar-scroll-location"));
        double_click_folder(&list, 100);
        settle_sidebar_layout(&sidebar);
        assert_eq!(current_filter(&sidebar), Some(SidebarFilter::All));
        assert!(
            row_for_filter(&list, SidebarFilter::Folder(2))
                .unwrap()
                .has_css_class("sidebar-scroll-location"),
            "tree expansion must preserve the passive location marker"
        );
        window.close();
        settle_sidebar_layout(&sidebar);
    }
    let sidebar = expansion_test_sidebar(false);
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);
    // GTK can finish the revealer before the native pane animation (for
    // example with animations disabled). Exercise that timing deterministically.
    stored_widget::<gtk::Revealer>(&sidebar, FOLDER_REVEALER_KEY)
        .unwrap()
        .set_transition_duration(0);
    let indicator = stored_widget::<gtk::Button>(&sidebar, FOLDER_INDICATOR_KEY).unwrap();
    indicator.emit_clicked();
    pump_sidebar_frames(80);
    indicator.emit_clicked();
    let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
    double_click_folder(&list, 1);
    settle_sidebar_layout(&sidebar);
    let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
    assert!(
        scroll.height() > 100,
        "an interrupted section animation must still leave Folders the remaining room: height={}",
        scroll.height()
    );
    window.close();
    settle_sidebar_layout(&sidebar);

    let sidebar = expansion_test_sidebar(true);
    let window = gtk::Window::new();
    window.set_default_size(340, 520);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);
    let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
    double_click_folder(&list, 100);
    settle_sidebar_layout(&sidebar);
    let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
    let (_, row_height, _, _) = list
        .first_child()
        .unwrap()
        .measure(gtk::Orientation::Vertical, -1);
    assert!(scroll.height() >= row_height,
        "a short window must still leave a usable folder viewport: height={} row={row_height} window={}", scroll.height(), window.height());
    window.close();
    settle_sidebar_layout(&sidebar);
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn search_folder_reveal_waits_for_layout_and_expands_collapsed_section() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let search = gtk::SearchEntry::new();
    layout.append(&search);
    layout.append(&sidebar);
    window.set_child(Some(&layout));
    window.present();
    settle_sidebar_layout(&sidebar);
    let indicator = stored_widget::<gtk::Button>(&sidebar, FOLDER_INDICATOR_KEY).unwrap();
    indicator.emit_clicked();
    settle_sidebar_layout(&sidebar);
    let paned = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
    assert!(paned.start_child().is_none());

    gtk::prelude::RootExt::set_focus(&window, None::<&gtk::Widget>);
    // Search establishes the grid destination first, then reveals the sidebar row.
    set_active_filter(&sidebar, SidebarFilter::Folder(125));
    scroll_to_folder(&sidebar, 125);
    settle_sidebar_layout(&sidebar);
    let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
    let row = row_for_filter(&list, SidebarFilter::Folder(125)).unwrap();
    let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
    assert!(
        scroll.height() > 0,
        "search must reopen a usable folder pane"
    );
    assert_eq!(list.selected_row(), Some(row.clone()));
    let bounds = row.compute_bounds(&scroll).unwrap();
    assert!(
        bounds.y() >= -1.0 && bounds.y() + bounds.height() <= scroll.height() as f32 + 1.0,
        "search target must be visible after expansion settles: y={} height={} viewport={}",
        bounds.y(),
        bounds.height(),
        scroll.height()
    );
    assert_eq!(
        gtk::prelude::RootExt::focus(&window),
        Some(row.clone().upcast::<gtk::Widget>()),
        "search target must receive sidebar focus"
    );
    // Imported-only mode and a superseded search must still focus the latest destination.
    set_folder_display_mode(&sidebar, FolderDisplayMode::ImportedOnly);
    settle_sidebar_layout(&sidebar);
    set_active_filter(&sidebar, SidebarFilter::Folder(2));
    scroll_to_folder(&sidebar, 2);
    set_active_filter(&sidebar, SidebarFilter::Folder(125));
    scroll_to_folder(&sidebar, 125);
    settle_sidebar_layout(&sidebar);
    let latest = row_for_filter(&list, SidebarFilter::Folder(125)).unwrap();
    assert_eq!(list.selected_row(), Some(latest.clone()));
    assert_eq!(
        gtk::prelude::RootExt::focus(&window),
        Some(latest.clone().upcast::<gtk::Widget>())
    );
    assert_eq!(
        sidebar_state(&sidebar)
            .unwrap()
            .borrow()
            .folder_display_mode,
        FolderDisplayMode::Tree
    );
    let bounds = latest.compute_bounds(&scroll).unwrap();
    assert!(bounds.y() >= -1.0 && bounds.y() + bounds.height() <= scroll.height() as f32 + 1.0);
    // A queued destination must not interrupt a new query.
    scroll_to_folder(&sidebar, 2);
    search.grab_focus();
    search.set_text("new query");
    settle_sidebar_layout(&sidebar);
    let focus = gtk::prelude::RootExt::focus(&window).unwrap();
    assert!(focus == search.clone().upcast::<gtk::Widget>() || focus.is_ancestor(&search));
    assert_eq!(search.text(), "new query");
    assert_eq!(
        list.selected_row(),
        row_for_filter(&list, SidebarFilter::Folder(2))
    );
    window.close();
    settle_sidebar_layout(&sidebar);
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn progressive_count_update_preserves_sidebar_rows() {
    gtk::init().unwrap();
    let no_args: Rc<dyn Fn()> = Rc::new(|| {});
    let list = gtk::ListBox::new();
    let sidebar = gtk::ScrolledWindow::new();
    unsafe {
        sidebar.set_data(LIBRARY_LIST_KEY, list.clone());
    }
    populate_library(
        &list,
        SidebarCounts {
            photos: 10,
            favorites: 2,
            recently_added: 10,
            ratings: [1, 2, 3, 4, 5],
            history: 0,
            collages: 0,
            videos: 0,
        },
        &no_args,
        &no_args,
        &sidebar,
    );
    let all_row = row_for_filter(&list, SidebarFilter::All).unwrap();

    update_library_counts(
        &sidebar,
        SidebarCounts {
            photos: 12_345,
            favorites: 7,
            recently_added: 100,
            ratings: [10, 20, 30, 40, 50],
            history: 0,
            collages: 0,
            videos: 0,
        },
    );

    let current_row = {
        let list = stored_widget::<gtk::ListBox>(&sidebar, LIBRARY_LIST_KEY).unwrap();
        row_for_filter(&list, SidebarFilter::All).unwrap()
    };
    assert_eq!(all_row, current_row);
    let count = unsafe {
        current_row
            .data::<gtk::Label>(FILTER_COUNT_LABEL_KEY)
            .unwrap()
    };
    assert_eq!(unsafe { count.as_ref() }.text(), "12,345");
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn rating_rows_are_independent_sidebar_destinations() {
    gtk::init().unwrap();
    let sidebar = gtk::ScrolledWindow::new();
    let main_list = section_list();
    let syncing = Rc::new(Cell::new(false));
    let selected = Rc::new(Cell::new(None));
    let selected_for_callback = selected.clone();
    let on_filter: Rc<dyn Fn(SidebarFilter)> =
        Rc::new(move |filter| selected_for_callback.set(Some(filter)));
    unsafe {
        sidebar.set_data(LIBRARY_LIST_KEY, main_list.clone());
        sidebar.set_data(FILTER_SYNCING_KEY, syncing.clone());
    }
    let noop: Rc<dyn Fn()> = Rc::new(|| {});
    populate_library(
        &main_list,
        SidebarCounts {
            photos: 15,
            favorites: 3,
            recently_added: 15,
            ratings: [1, 2, 3, 4, 5],
            history: 0,
            collages: 0,
            videos: 0,
        },
        &noop,
        &noop,
        &sidebar,
    );
    connect_filter_list(&main_list, on_filter, syncing, &Rc::default());

    let header = row_for_filter(&main_list, SidebarFilter::Ratings).unwrap();
    assert_eq!(
        header,
        stored_widget::<gtk::ListBoxRow>(&sidebar, RATING_HEADER_KEY).unwrap()
    );
    let header_content = header.child().unwrap().downcast::<gtk::Box>().unwrap();
    let title_area =
        std::iter::successors(header_content.first_child(), |child| child.next_sibling())
            .find(|child| child.has_css_class("sidebar-icon-title"))
            .unwrap();
    let header_icon = title_area
        .first_child()
        .and_then(|slot| slot.first_child())
        .and_downcast::<gtk::Image>()
        .unwrap();
    assert_eq!(header_icon.icon_name().as_deref(), Some("starred-symbolic"));
    for rating in 1..=5_u8 {
        let row = row_for_filter(&main_list, SidebarFilter::Rating(rating)).unwrap();
        let count = unsafe { row.data::<gtk::Label>(FILTER_COUNT_LABEL_KEY).unwrap() };
        assert_eq!(unsafe { count.as_ref() }.text(), rating.to_string());
        assert!(!row.is_visible());
    }

    main_list.select_row(Some(&header));
    assert_eq!(selected.get(), Some(SidebarFilter::Ratings));
    assert!(!stored_rating_expanded(&sidebar).get());
    let header_gesture = title_area
        .observe_controllers()
        .iter::<glib::Object>()
        .filter_map(Result::ok)
        .find_map(|controller| controller.downcast::<gtk::GestureClick>().ok())
        .unwrap();
    header_gesture.emit_by_name::<()>("pressed", &[&2_i32, &0_f64, &0_f64]);
    assert!(stored_rating_expanded(&sidebar).get());
    assert!((1..=5_u8).all(|rating| rating_row(&main_list, rating).unwrap().is_visible()));

    let row_five = row_for_filter(&main_list, SidebarFilter::Rating(5)).unwrap();
    main_list.select_row(Some(&row_five));
    assert_eq!(selected.get(), Some(SidebarFilter::Rating(5)));
    set_active_filter(&sidebar, SidebarFilter::Rating(3));
    assert_eq!(
        main_list.selected_row(),
        row_for_filter(&main_list, SidebarFilter::Rating(3))
    );
    assert_eq!(current_filter(&sidebar), Some(SidebarFilter::Rating(3)));

    update_library_counts(
        &sidebar,
        SidebarCounts {
            photos: 15,
            favorites: 3,
            recently_added: 15,
            ratings: [10, 20, 30, 40, 50],
            history: 0,
            collages: 0,
            videos: 0,
        },
    );
    let count = unsafe { row_five.data::<gtk::Label>(FILTER_COUNT_LABEL_KEY).unwrap() };
    assert_eq!(unsafe { count.as_ref() }.text(), "50");
    let arrow = stored_widget::<gtk::Button>(&sidebar, RATING_INDICATOR_KEY).unwrap();
    arrow.emit_by_name::<()>("clicked", &[]);
    assert!(!stored_rating_expanded(&sidebar).get());
    assert_eq!(selected.get(), Some(SidebarFilter::Rating(5)));

    apply_visibility(
        &sidebar,
        SidebarVisibility {
            ratings: false,
            ..SidebarVisibility::default()
        },
    );
    assert!(!header.is_visible());
    arrow.emit_by_name::<()>("clicked", &[]);
    assert!(!row_five.is_visible());
    apply_visibility(&sidebar, SidebarVisibility::default());
    assert!(header.is_visible());
    assert!(row_five.is_visible());
}

/// The Collages and the Videos row need something to show and their Settings
/// switch, each on its own.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn the_collages_and_videos_rows_show_once_they_have_something_and_follow_their_switch() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    let list = stored_widget::<gtk::ListBox>(&sidebar, LIBRARY_LIST_KEY).unwrap();
    let shown = || {
        let visible = |filter| row_for_filter(&list, filter).unwrap().is_visible();
        assert_eq!(
            visible(SidebarFilter::Collages),
            visible(SidebarFilter::Videos)
        );
        visible(SidebarFilter::Videos)
    };
    let heard = Rc::new(Cell::new(0));
    let changed = heard.clone();
    connect_library_has_changed(&sidebar, Rc::new(move || changed.set(changed.get() + 1)));
    let have = |number| {
        let counts = SidebarCounts {
            collages: number,
            videos: number,
            ..SidebarCounts::default()
        };
        update_library_counts(&sidebar, counts);
    };
    let switch = |on| {
        let visibility = SidebarVisibility {
            collages: on,
            videos: on,
            ..SidebarVisibility::default()
        };
        apply_visibility(&sidebar, visibility);
    };

    have(0);
    switch(true);
    assert!(!shown(), "none yet");
    have(1);
    assert!(shown(), "the first one");
    switch(false);
    assert!(!shown(), "switched off in Settings");
    have(2);
    assert!(!shown(), "still off");
    switch(true);
    assert!(shown());
    have(0);
    assert!(!shown(), "the last one was deleted");
    assert_eq!(heard.get(), 2, "the first and the last");
}

#[test]
fn sidebar_visibility_defaults_to_on_and_restores_saved_switches() {
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection
        .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
        .unwrap();

    assert_eq!(
        SidebarVisibility::from_connection(&connection),
        SidebarVisibility::default()
    );

    crate::db::set_setting(&connection, ALBUMS_VISIBLE_SETTING_KEY, "false").unwrap();
    crate::db::set_setting(&connection, FAVOURITES_VISIBLE_SETTING_KEY, "false").unwrap();
    crate::db::set_setting(&connection, RATINGS_VISIBLE_SETTING_KEY, "false").unwrap();
    crate::db::set_setting(&connection, HISTORY_VISIBLE_SETTING_KEY, "false").unwrap();
    let visibility = SidebarVisibility::from_connection(&connection);
    assert!(!visibility.albums);
    assert!(!visibility.favourites);
    assert!(!visibility.ratings);
    assert!(!visibility.history);
    assert!(visibility.library);
    assert!(visibility.folders);
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn saved_network_shares_populate_at_startup_and_use_the_remaining_height() {
    gtk::init().unwrap();

    let folders = vec![
        Folder {
            id: 1,
            path: "smb://server/photos".to_string(),
            name: "photos".to_string(),
            parent_id: None,
            imported_root: true,
            watched: false,
            photo_count: 4,
            subfolder_count: 1,
            available: true,
        },
        Folder {
            id: 2,
            path: "smb://server/photos/album".to_string(),
            name: "album".to_string(),
            parent_id: Some(1),
            imported_root: false,
            watched: false,
            photo_count: 3,
            subfolder_count: 0,
            available: true,
        },
    ];
    let no_args: Rc<dyn Fn()> = Rc::new(|| {});
    let sidebar = build(
        &folders,
        &[],
        SidebarCounts {
            photos: 4,
            favorites: 0,
            recently_added: 0,
            ratings: [0; 5],
            history: 0,
            collages: 0,
            videos: 0,
        },
        |_| {},
        no_args.clone(),
        no_args.clone(),
        no_args.clone(),
        no_args.clone(),
        Rc::new(|_| {}),
        no_args.clone(),
        Rc::new(|_| {}),
        Rc::new(|_| {}),
        Rc::new(|_| {}),
        Rc::new(|_, _| {}),
        Rc::new(|_, _| {}),
        FolderDisplayMode::Tree,
        Rc::new(|_| {}),
        SidebarVisibility::default(),
    );

    let share_list = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
    assert_eq!(
        share_list.observe_children().iter::<glib::Object>().count(),
        1,
        "a saved share should be the collapsed tree root"
    );
    assert!(unsafe {
        share_list
            .data::<Rc<dyn Fn(Folder)>>(FOLDER_REMOVE_KEY)
            .is_some()
    });

    let share_row = share_list
        .first_child()
        .and_then(|widget| widget.downcast::<gtk::ListBoxRow>().ok())
        .unwrap();
    let controllers = share_row.observe_controllers();
    let has_right_click = (0..controllers.n_items())
        .filter_map(|index| controllers.item(index))
        .filter_map(|controller| controller.downcast::<gtk::GestureClick>().ok())
        .any(|gesture| gesture.button() == 3);
    assert!(
        has_right_click,
        "saved shares should install the folder context menu"
    );

    let state = sidebar_state(&sidebar).unwrap();
    state.borrow_mut().expanded_folders.insert(1);
    let no_unavailable: Rc<dyn Fn()> = Rc::new(|| {});
    refresh_network_shares(&sidebar, &folders, &state, &no_unavailable);
    assert_eq!(
        share_list.observe_children().iter::<glib::Object>().count(),
        2,
        "expanding a share should reveal its indexed child folders"
    );
    let child_row = share_list
        .last_child()
        .and_then(|widget| widget.downcast::<gtk::ListBoxRow>().ok())
        .unwrap();
    assert!(unsafe {
        child_row
            .data::<SidebarFilter>("picasa-filter")
            .is_some_and(|filter| *filter.as_ref() == SidebarFilter::Folder(2))
    });
    let mode_toggle = stored_widget::<gtk::Button>(&sidebar, SHARE_MODE_TOGGLE_KEY).unwrap();
    mode_toggle.emit_clicked();
    assert_eq!(
        share_list.observe_children().iter::<glib::Object>().count(),
        1,
        "the share list mode should show imported roots only"
    );
    mode_toggle.emit_clicked();
    assert_eq!(
        share_list.observe_children().iter::<glib::Object>().count(),
        2,
        "the share tree mode should restore expanded child folders"
    );

    let share_scroll = share_list
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_then(|widget| widget.downcast::<gtk::ScrolledWindow>().ok())
        .unwrap();
    assert!(share_scroll.vexpands());
    assert_eq!(share_scroll.vscrollbar_policy(), gtk::PolicyType::Automatic);
    assert_eq!(share_scroll.max_content_height(), -1);

    let share_revealer = share_scroll
        .ancestor(gtk::Revealer::static_type())
        .and_then(|widget| widget.downcast::<gtk::Revealer>().ok())
        .unwrap();
    assert!(share_revealer.vexpands());

    apply_visibility(
        &sidebar,
        SidebarVisibility {
            library: false,
            albums: false,
            folders: false,
            network_shares: false,
            all_photos: false,
            favourites: true,
            ratings: false,
            recently_added: false,
            history: false,
            collages: false,
            videos: false,
        },
    );
    assert!(!stored_widget::<gtk::Box>(&sidebar, LIBRARY_HEADING_KEY)
        .unwrap()
        .is_visible());
    assert!(!stored_widget::<gtk::Box>(&sidebar, ALBUM_HEADING_KEY)
        .unwrap()
        .is_visible());
    assert!(!stored_widget::<gtk::Box>(&sidebar, FOLDER_SECTION_KEY)
        .unwrap()
        .is_visible());
    assert!(!stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY)
        .unwrap()
        .is_visible());

    apply_visibility(
        &sidebar,
        SidebarVisibility {
            library: true,
            all_photos: false,
            favourites: true,
            recently_added: false,
            history: false,
            collages: false,
            videos: false,
            ..SidebarVisibility::default()
        },
    );
    let library_list = stored_widget::<gtk::ListBox>(&sidebar, LIBRARY_LIST_KEY).unwrap();
    assert!(!row_for_filter(&library_list, SidebarFilter::All)
        .unwrap()
        .is_visible());
    assert!(row_for_filter(&library_list, SidebarFilter::Favorites)
        .unwrap()
        .is_visible());
    assert!(!row_for_filter(&library_list, SidebarFilter::RecentlyAdded)
        .unwrap()
        .is_visible());
    assert!(!row_for_filter(&library_list, SidebarFilter::History)
        .unwrap()
        .is_visible());
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn a_saved_library_height_shows_and_gives_way_in_a_short_window() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);
    let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, LIBRARY_SCROLL_KEY).unwrap();
    let all_rows = scroll.height();
    let least = || sidebar.measure(gtk::Orientation::Vertical, -1).0;
    let least_before = least();

    for height in [90, all_rows + 70] {
        set_section_heights(
            &sidebar,
            SectionHeights::default().with_library(Some(height)),
        );
        settle_sidebar_layout(&sidebar);
        assert_eq!(scroll.height(), height);
    }
    assert!(
        least() <= least_before,
        "the window can get as short as ever"
    );
    for key in [SECTION_PANED_KEY, FOLDER_SHARE_PANED_KEY] {
        let paned = stored_widget::<gtk::Paned>(&sidebar, key).unwrap();
        let line = super::section_layout::divider_line(&paned).expect("GtkPaned's divider");
        assert_eq!(
            line.tooltip_text().as_deref(),
            Some(super::section_layout::DIVIDER_TOOLTIP)
        );
    }

    window.set_default_size(340, least());
    settle_sidebar_layout(&sidebar);
    settle_sidebar_layout(&sidebar);
    assert_eq!(scroll.height(), all_rows, "the empty room gives way");
    window.set_default_size(340, 1000);
    settle_sidebar_layout(&sidebar);
    settle_sidebar_layout(&sidebar);
    assert_eq!(scroll.height(), all_rows + 70, "the room came back");
    window.close();
}

/// F8 goes from divider to divider and back to the rows; Up and Down move the
/// one it is on, and save it.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn f8_and_the_arrows_move_every_divider() {
    use gtk::gdk::{Key, ModifierType};
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    set_section_heights(&sidebar, SectionHeights::saved(Some(100), Some(120)));
    let saved = Rc::new(Cell::new(SectionHeights::default()));
    connect_section_heights_changed(&sidebar, {
        let saved = saved.clone();
        Rc::new(move |heights| saved.set(heights))
    });
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);
    let library = stored_widget::<gtk::ScrolledWindow>(&sidebar, LIBRARY_SCROLL_KEY).unwrap();
    let all_rows = library.height();
    let press = |key| {
        let handled = handle_keyboard_navigation(&sidebar, key, ModifierType::empty());
        assert_eq!(handled, glib::Propagation::Stop);
        settle_sidebar_layout(&sidebar);
    };

    press(Key::F8);
    press(Key::Up);
    assert_eq!(saved.get().library, Some(all_rows - 10));
    press(Key::F8);
    press(Key::Down);
    assert_eq!(saved.get().albums, Some(110));
    press(Key::F8);
    press(Key::Up);
    assert_eq!(saved.get().shared, Some(130));
    press(Key::F8);
    assert!(
        focused_navigation_row(&sidebar).is_some(),
        "back to the rows"
    );
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn new_folder_counts_show_on_the_rows_that_are_there() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
    let cached = || unsafe {
        list.data::<Vec<Folder>>("picasa-folder-cache")
            .unwrap()
            .as_ref()
            .clone()
    };
    let mut folders = cached();
    for folder in &mut folders {
        folder.photo_count = 7;
    }
    let row = folder_rows(&list).remove(0);
    let text = |row: &gtk::ListBoxRow| unsafe {
        let label = row.data::<gtk::Label>(FILTER_COUNT_LABEL_KEY).unwrap();
        label.as_ref().text()
    };
    assert_ne!(text(&row), "7");
    update_folder_counts(&sidebar, &folders);
    assert_eq!(text(&row), "7");
    assert_eq!(folder_rows(&list).first(), Some(&row), "the row stays");
    assert!(cached().iter().all(|folder| folder.photo_count == 7));
}

/// The window ends a search on this: a selected row selects nothing new.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn a_click_on_the_selected_row_is_reported() {
    gtk::init().unwrap();
    let sidebar = expansion_test_sidebar(true);
    let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
    let row = folder_rows(&list).remove(0);
    list.select_row(Some(&row));
    let clicked = Rc::new(Cell::new(None));
    connect_row_activated(&sidebar, {
        let clicked = clicked.clone();
        Rc::new(move |filter| clicked.set(Some(filter)))
    });
    list.emit_by_name::<()>("row-activated", &[&row]);
    let filter = unsafe { *row.data::<SidebarFilter>("picasa-filter").unwrap().as_ref() };
    assert_eq!(clicked.get(), Some(filter));
}

/// The sidebar with six shares, the first with `inside` folders in it, shown in
/// a window; Shared rests at 60 pixels.
fn sidebar_with_a_full_share(inside: i64) -> (gtk::ScrolledWindow, gtk::Window) {
    let sidebar = expansion_test_sidebar(true);
    let list = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
    let mut folders = unsafe {
        list.data::<Vec<Folder>>("picasa-folder-cache")
            .unwrap()
            .as_ref()
            .clone()
    };
    for id in 300..300 + inside {
        let child = Folder {
            id,
            path: format!("smb://host/200/{id}"),
            parent_id: Some(200),
            imported_root: false,
            ..folders[0].clone()
        };
        folders.push(child);
    }
    let unavailable: Rc<dyn Fn()> = Rc::new(|| {});
    let state = sidebar_state(&sidebar).unwrap();
    refresh_network_shares(&sidebar, &folders, &state, &unavailable);
    set_section_heights(
        &sidebar,
        SectionHeights::saved(Some(0), Some(60)).with_library(Some(50)),
    );
    let window = gtk::Window::new();
    window.set_default_size(340, 1000);
    window.set_child(Some(&sidebar));
    window.present();
    settle_sidebar_layout(&sidebar);
    (sidebar, window)
}

fn wait_for_the_glide() {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while std::time::Instant::now() < until {
        glib::MainContext::default().iteration(false);
    }
}

/// Shared rests small at the bottom, and works like Folders while it is used.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn an_open_share_makes_shared_taller_until_it_closes() {
    use gtk::gdk::{Key, ModifierType};
    gtk::init().unwrap();
    let (sidebar, window) = sidebar_with_a_full_share(2);
    let saves = Rc::new(Cell::new(0));
    connect_section_heights_changed(&sidebar, {
        let saves = saves.clone();
        Rc::new(move |_| saves.set(saves.get() + 1))
    });
    let list = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
    let scroll = list.ancestor(gtk::ScrolledWindow::static_type()).unwrap();
    let rest = scroll.height();
    let share = || row_for_filter(&list, SidebarFilter::Folder(200)).unwrap();
    let press = |key| {
        assert_eq!(
            handle_keyboard_navigation(&sidebar, key, ModifierType::empty()),
            glib::Propagation::Stop
        );
        wait_for_the_glide();
    };

    set_active_filter(&sidebar, SidebarFilter::Folder(200));
    share().grab_focus();
    press(Key::Right);
    assert_eq!(folder_rows(&list).len(), 8);
    assert_eq!(scroll.height(), list.height(), "all rows, and no more");
    press(Key::Left);
    assert_eq!(folder_rows(&list).len(), 6);
    assert_eq!(scroll.height(), rest, "back to the bottom");

    toggle_folder_branch(&list, &sidebar_state(&sidebar).unwrap(), 200);
    wait_for_the_glide();
    let paned = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
    paned.emit_by_name::<bool>("move-handle", &[&gtk::ScrollType::StepLeft]);
    assert_eq!(saves.get(), 0, "nothing the user did not choose is saved");
    assert!(scroll.height() > rest);
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn reveal_all_makes_room_in_every_section() {
    gtk::init().unwrap();
    let (sidebar, window) = sidebar_with_a_full_share(1);
    let list = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
    assert_eq!(folder_rows(&list).len(), 6);

    let section = list.ancestor(gtk::Revealer::static_type()).unwrap();
    let heading = section.prev_sibling().and_downcast::<gtk::Box>().unwrap();
    let reveal = |heading: &gtk::Box| {
        reveal_all(heading);
        wait_for_the_glide();
    };
    reveal(&heading);
    assert_eq!(folder_rows(&list).len(), 7, "the branch is open");
    let scroll = list.ancestor(gtk::ScrolledWindow::static_type()).unwrap();
    assert_eq!(scroll.height(), list.height(), "all rows, and no more");

    // Folders has more rows than fit: Shared gives way, down to its default.
    reveal(&stored_widget::<gtk::Box>(&sidebar, FOLDER_HEADING_KEY).unwrap());
    let three = list_natural_height_for_rows(&list, STARTUP_VISIBLE_SHARE_ROWS);
    let least = scroll.measure(gtk::Orientation::Vertical, -1).0;
    assert_eq!(scroll.height(), three + least);

    reveal(&stored_widget::<gtk::Box>(&sidebar, LIBRARY_HEADING_KEY).unwrap());
    let shown = stored_widget::<gtk::ScrolledWindow>(&sidebar, LIBRARY_SCROLL_KEY).unwrap();
    let scroll = shown.vadjustment();
    assert_eq!(scroll.upper(), scroll.page_size(), "nothing left to scroll");
    window.close();
}
