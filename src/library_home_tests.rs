use super::*;

fn fixture() -> (std::path::PathBuf, rusqlite::Connection) {
    let path = std::env::temp_dir().join(format!(
        "pic-home-{}-{}.db",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap()
    ));
    let connection = db::open(&path).unwrap();
    connection.execute("INSERT INTO photos(id,path,favorite) VALUES (1,'smb://offline/share/one.jpg',1),(2,'smb://offline/share/two.jpg',0)", []).unwrap();
    db::set_edit_recipe(&connection, 1, "edited").unwrap();
    db::create_album(&connection, "Family").unwrap();
    (path, connection)
}

#[test]
fn home_worker_refreshes_favorites_from_another_connection() {
    let (path, connection) = fixture();
    let (requests, receiver) = mpsc::sync_channel(1);
    let (sender, snapshots) = mpsc::channel();
    let thread = std::thread::spawn(move || worker(receiver, sender));
    requests
        .send(HomeRequest {
            database: path.clone(),
            force: true,
            scrapbook_album_id: None,
        })
        .unwrap();
    let initial = snapshots
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .1
        .unwrap()
        .unwrap();
    assert_eq!(
        initial
            .data
            .favorites
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(initial.data.added.len(), 2);
    assert_eq!(initial.data.edited.len(), 1);
    assert_eq!(initial.data.albums.len(), 1);
    assert!(initial.images.is_empty());
    db::set_favorite(&connection, 1, false).unwrap();
    db::set_favorite(&connection, 2, true).unwrap();
    requests
        .send(HomeRequest {
            database: path.clone(),
            force: false,
            scrapbook_album_id: None,
        })
        .unwrap();
    let refreshed = snapshots
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .1
        .unwrap()
        .unwrap();
    assert_eq!(
        refreshed
            .data
            .favorites
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        vec![2]
    );
    assert_eq!(db::history_photos(&connection).unwrap().len(), 1);
    requests
        .send(HomeRequest {
            database: path.clone(),
            force: false,
            scrapbook_album_id: None,
        })
        .unwrap();
    assert!(snapshots
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .1
        .unwrap()
        .is_none());
    drop(requests);
    thread.join().unwrap();
    drop(connection);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn home_cached_thumbnail_does_not_delete_or_regenerate_corrupt_cache() {
    let path = std::env::temp_dir().join(format!("pic-home-cache-{}.jpg", std::process::id()));
    std::fs::write(&path, b"corrupt cached thumbnail").unwrap();
    let mut request = thumbnail_display::request_for(
        path.to_string_lossy().into_owned(),
        "smb://offline/original.jpg".into(),
        0,
        0,
        0,
        String::new(),
        0,
        0,
        false,
    );
    assert!(matches!(
        thumbnail_display::load_cached_display_thumbnail(&request),
        thumbnail_display::DisplayOutcome::Failed
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"corrupt cached thumbnail");
    image::RgbImage::from_pixel(4, 2, image::Rgb([200, 40, 40]))
        .save(&path)
        .unwrap();
    request.rotation = 90;
    match thumbnail_display::load_cached_display_thumbnail(&request) {
        thumbnail_display::DisplayOutcome::Loaded {
            width,
            height,
            pixels,
            ..
        } => {
            assert_eq!((width, height), (2, 4));
            assert_eq!(pixels.len(), 32);
        }
        outcome => panic!("Expected cached image for unavailable original, got {outcome:?}"),
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn home_preview_limit_is_twenty() {
    assert_eq!(db::HOME_PREVIEW_LIMIT, 20);
}

fn collect<T: IsA<gtk::Widget> + glib::object::ObjectType>(
    widget: &gtk::Widget,
    result: &mut Vec<T>,
) {
    if let Ok(item) = widget.clone().downcast::<T>() {
        result.push(item);
    }
    let mut child = widget.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        collect(&item, result);
    }
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn home_page_sections_navigation_and_favorite_refresh() {
    libadwaita::init().unwrap();
    let (path, connection) = fixture();
    let destinations = Rc::new(std::cell::RefCell::new(Vec::new()));
    let edits = Rc::new(std::cell::RefCell::new(Vec::new()));
    let home = LibraryHome::new(
        path.clone(),
        {
            let destinations = destinations.clone();
            Rc::new(move |filter| destinations.borrow_mut().push(filter))
        },
        Rc::new(|_, _, _| {}),
        {
            let edits = edits.clone();
            Rc::new(move |id| edits.borrow_mut().push(id))
        },
        Rc::new(|_| {}),
        HomeSetupActions::default(),
    );
    let window = gtk::Window::new();
    window.set_default_size(900, 700);
    window.set_child(Some(&home.root));
    window.present();
    let context = glib::MainContext::default();
    let mut buttons = Vec::<gtk::Button>::new();
    collect(home.root.upcast_ref(), &mut buttons);
    let browse = buttons
        .iter()
        .find(|b| b.label().as_deref() == Some("Browse Photos"))
        .unwrap();
    let resume = buttons
        .iter()
        .find(|b| b.label().as_deref() == Some("Continue Editing"))
        .unwrap();
    let cards: Vec<_> = buttons
        .iter()
        .filter(|b| b.has_css_class("home-cinema-card"))
        .collect();
    assert_eq!(cards.len(), 4);
    let wait_for = |ready: &dyn Fn() -> bool| {
        let start = std::time::Instant::now();
        while !ready() && start.elapsed() < Duration::from_secs(8) {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ready(), "cinematic Home did not refresh");
    };
    let summary_contains = |expected: &str| {
        let mut labels = Vec::<gtk::Label>::new();
        collect(home.root.upcast_ref(), &mut labels);
        labels.iter().any(|label| label.text().contains(expected))
    };
    wait_for(&|| resume.is_sensitive() && summary_contains("1 favourites"));
    browse.emit_clicked();
    resume.emit_clicked();
    for card in cards {
        card.emit_clicked();
    }
    assert_eq!(*edits.borrow(), vec![1]);
    assert_eq!(
        *destinations.borrow(),
        vec![
            SidebarFilter::All,
            SidebarFilter::RecentlyAdded,
            SidebarFilter::History,
            SidebarFilter::Favorites,
            SidebarFilter::Albums,
        ]
    );
    // Hero options reach the window's handler; Shuffle is offered unpinned.
    let commands = Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let commands = commands.clone();
        home.connect_hero_command(Rc::new(move |command| {
            commands.borrow_mut().push(match command {
                HeroCommand::Shuffle => "shuffle",
                HeroCommand::OpenAlbum => "open-album",
                HeroCommand::Reset => "reset",
            });
            Ok(())
        }));
    }
    let hero_menu = buttons
        .iter()
        .find(|b| b.has_css_class("home-cinema-hero-menu"))
        .unwrap();
    hero_menu.emit_clicked();
    for action in ["hero.shuffle", "hero.open-album"] {
        WidgetExt::activate_action(hero_menu, action, None).unwrap();
    }
    // Hero options no longer offer pinning, nor Home a Start on Home pin.
    assert!(WidgetExt::activate_action(hero_menu, "hero.pin", None).is_err());
    assert!(!buttons.iter().any(|b| b.has_css_class("home-cinema-pin")));
    assert_eq!(*commands.borrow(), vec!["shuffle", "open-album"]);
    db::set_favorite(&connection, 2, true).unwrap();
    wait_for(&|| summary_contains("2 favourites"));
    if let Some(path) = std::env::var_os("PIC_HOME_SCREENSHOT") {
        let snapshot = gtk::Snapshot::new();
        gtk::WidgetPaintable::new(Some(&window)).snapshot(
            &snapshot,
            window.width() as f64,
            window.height() as f64,
        );
        let node = snapshot.to_node().unwrap();
        window
            .renderer()
            .unwrap()
            .render_texture(&node, None)
            .save_to_png(path)
            .unwrap();
    }
    window.destroy();
    drop(home);
    while context.pending() {
        context.iteration(false);
    }
    drop(connection);
    std::fs::remove_file(path).unwrap();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn empty_home_setup_actions_and_transition() {
    libadwaita::init().unwrap();
    let (path, connection) = fixture();
    connection.execute("DELETE FROM photos", []).unwrap();
    let calls = Rc::new(Cell::new(0));
    let home = LibraryHome::new(
        path.clone(),
        Rc::new(|_| {}),
        Rc::new(|_, _, _| {}),
        Rc::new(|_| {}),
        Rc::new(|_| {}),
        HomeSetupActions {
            add_folder: {
                let calls = calls.clone();
                Rc::new(move || calls.set(calls.get() + 1))
            },
            ..HomeSetupActions::default()
        },
    );
    let window = gtk::Window::new();
    window.set_default_size(1100, 700);
    window.set_child(Some(&home.root));
    window.present();
    let context = glib::MainContext::default();
    let wait = |ready: &dyn Fn() -> bool| {
        let start = std::time::Instant::now();
        while !ready() && start.elapsed() < Duration::from_secs(8) {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ready());
    };
    let visible_label = |text: &str| {
        let mut labels = Vec::<gtk::Label>::new();
        collect(home.root.upcast_ref(), &mut labels);
        labels
            .iter()
            .any(|l| l.is_mapped() && l.text().as_str() == text)
    };
    wait(&|| visible_label("Welcome to PIC"));
    home.index_action()();
    assert!(visible_label("Welcome to PIC"));
    let mut buttons = Vec::<gtk::Button>::new();
    collect(home.root.upcast_ref(), &mut buttons);
    buttons
        .iter()
        .find(|b| b.tooltip_text().as_deref() == Some("Next introduction"))
        .unwrap()
        .emit_clicked();
    assert!(visible_label("Bring your photos together"));
    let mut buttons = Vec::<gtk::Button>::new();
    collect(home.root.upcast_ref(), &mut buttons);
    buttons
        .iter()
        .find(|b| b.is_mapped() && b.label().as_deref() == Some("Add Folder"))
        .unwrap()
        .emit_clicked();
    assert_eq!(calls.get(), 1);
    connection
        .execute(
            "INSERT INTO photos(id,path) VALUES (10,'/fixture/photo.jpg')",
            [],
        )
        .unwrap();
    wait(&|| visible_label("Explore your library"));
    let show_setup = home.setup_action();
    show_setup();
    assert!(visible_label("Welcome to PIC"));
    let back = buttons
        .iter()
        .find(|b| b.label().as_deref() == Some("Back to Library"))
        .unwrap();
    assert!(back.is_mapped());
    connection
        .execute("UPDATE photos SET favorite=1 WHERE id=10", [])
        .unwrap();
    // Wait for a real snapshot to update the hidden normal Home without
    // dismissing the manually opened onboarding.
    let count_updated = || {
        let mut labels = Vec::<gtk::Label>::new();
        collect(home.root.upcast_ref(), &mut labels);
        labels.iter().any(|l| l.text().contains("1 favourites"))
    };
    wait(&count_updated);
    assert!(visible_label("Welcome to PIC"));
    back.emit_clicked();
    assert!(visible_label("Explore your library"));
    show_setup();
    assert!(visible_label("Welcome to PIC"));
    home.index_action()();
    assert!(visible_label("Explore your library"));
    window.destroy();
    drop(home);
    drop(connection);
    let _ = std::fs::remove_file(path);
}

/// Issue #328: Help opens at what is new, its choices are saved and reported,
/// and nothing but the page's own words moves from page to page.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn news_pages_keep_their_layout_and_save_the_choices() {
    libadwaita::init().unwrap();
    let (path, connection) = fixture();
    let changes = Rc::new(Cell::new(0));
    let actions = HomeSetupActions {
        choice_changed: {
            let changes = changes.clone();
            Rc::new(move || changes.set(changes.get() + 1))
        },
        ..HomeSetupActions::default()
    };
    let choices = actions.connection.clone();
    let home = LibraryHome::new(
        path.clone(),
        Rc::new(|_| {}),
        Rc::new(|_, _, _| {}),
        Rc::new(|_| {}),
        Rc::new(|_| {}),
        actions,
    );
    let window = gtk::Window::new();
    window.set_default_size(1100, 700);
    window.set_child(Some(&home.root));
    window.present();
    let context = glib::MainContext::default();
    let settle = || {
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(400) {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    settle();
    home.news_action()();
    settle();

    fn mapped<T: IsA<gtk::Widget>>(home: &LibraryHome) -> Vec<T> {
        let mut found = Vec::new();
        collect(home.root.upcast_ref(), &mut found);
        found.retain(|widget: &T| widget.is_mapped());
        found
    }
    let label = |text: &str| {
        mapped::<gtk::Label>(&home)
            .into_iter()
            .find(|label| label.text() == text)
            .unwrap_or_else(|| panic!("no {text}"))
    };
    let arrow = |tooltip: &str| {
        mapped::<gtk::Button>(&home)
            .into_iter()
            .find(|button| button.tooltip_text().as_deref() == Some(tooltip))
            .unwrap()
    };
    label("New in PIC 1.10");
    let pages = mapped::<gtk::DropDown>(&home);
    assert_eq!(pages.len(), 1);
    pages[0].set_selected(1);
    assert_eq!(look::saved(&choices.borrow()), look::IndexPage::Blocks);
    pages[0].set_selected(0);
    assert_eq!(look::saved(&choices.borrow()), look::IndexPage::Honeycomb);
    assert_eq!(changes.get(), 2);

    for _ in 0..4 {
        arrow("Previous introduction").emit_clicked();
    }
    let top = |widget: &gtk::Widget| widget.compute_bounds(&home.root).unwrap().y();
    let mut tops = Vec::new();
    for title in [
        "Welcome to PIC",
        "Bring your photos together",
        "Organise your collection",
        "Make every photograph yours",
        "A new index page",
        "Photos that come closer",
        "Thumbnails your way",
        "More that is new",
        "See PIC in action",
    ] {
        settle();
        let next = arrow("Next introduction");
        tops.push((top(label(title).upcast_ref()), top(next.upcast_ref())));
        next.emit_clicked();
    }
    assert!(tops.iter().all(|page| *page == tops[0]), "{tops:?}");
    window.destroy();
    drop(home);
    drop(connection);
    let _ = std::fs::remove_file(path);
}

/// Visual regression fixture for the actual GTK Scrapbook layout. The test
/// generates synthetic coloured thumbnails in memory only; it never injects
/// images into the user's photo library. Run under Xvfb with xdotool and
/// ImageMagick to capture screenshots of the rendered widgets.
#[test]
#[ignore = "requires Xvfb, ImageMagick and xdotool"]
fn scrapbook_reference_capture_layout() {
    use std::path::Path;
    gtk::init().expect("GTK test display");
    #[cfg(target_os = "linux")]
    crate::register_scrapbook_fonts();
    let display = gtk::gdk::Display::default().expect("display");
    crate::css::install_foundation(&display);
    let css = gtk::CssProvider::new();
    let theme_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes/scrapbook/theme.css");
    css.load_from_path(&theme_path);
    gtk::style_context_add_provider_for_display(
        &display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 7,
    );
    let (path, conn) = fixture();
    for id in 3_i64..=25 {
        conn.execute(
            "INSERT INTO photos(id,path,taken_at,width,height,size_bytes,iso,aperture,favorite,rating)
             VALUES (?1,?2,'2026-05-25',600,400,1250000,64,2.2,?3,?4)",
            rusqlite::params![id, format!("/fixture/Coastland_{id:03}.jpg"), id % 4 == 0, (id % 5) as i32],
        ).unwrap();
    }
    let album_one = db::create_album(&conn, "FB-2026 Coastland Sales").unwrap();
    let ids: Vec<i64> = (3..=25).collect();
    db::add_photos_to_album(&conn, album_one.id, &ids).unwrap();
    let album_two = db::create_album(&conn, "Concrete Palisade").unwrap();
    db::add_photos_to_album(&conn, album_two.id, &[4, 5, 6, 7, 8, 9]).unwrap();
    let album_three = db::create_album(&conn, "Creche").unwrap();
    db::add_photos_to_album(&conn, album_three.id, &[10, 11, 12, 13, 14]).unwrap();
    db::scrapbook_add_tag(&conn, 25, "Project").unwrap();
    db::scrapbook_add_tag(&conn, 25, "Exterior").unwrap();
    db::scrapbook_set_note(&conn, 25, "Facade detail for the project summary.").unwrap();
    let data = db::library_home_data(&conn).unwrap();

    let draw = |id: i64| {
        let width = 240_i32;
        let height = 154_i32;
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let sky = y < 78;
                let building = y >= 59 && y < 128 && x >= 40 && x < 211;
                let fence = y >= 77 && x % 17 < 3;
                let (mut red, mut green, mut blue) = if sky {
                    (80 + (x % 27) as u8, 143 + (y % 38) as u8, 218)
                } else if building {
                    (163, 169, 169)
                } else {
                    (77, 144, 85)
                };
                if building && x % 36 < 8 {
                    red = 61;
                    green = 72;
                    blue = 85;
                }
                if fence {
                    red = 75;
                    green = 71;
                    blue = 68;
                }
                if y > 134 {
                    red = red.saturating_add(18);
                }
                let pixel = ((y * width + x) * 4) as usize;
                pixels[pixel..pixel + 4].copy_from_slice(&[
                    red.saturating_add((id % 8) as u8 * 3),
                    green,
                    blue,
                    255,
                ]);
            }
        }
        Arc::new(PreviewImage {
            width,
            height,
            pixels,
            stand_in: false,
        })
    };
    let mut images = HashMap::new();
    for (_, cover) in &data.albums {
        if let Some(photo) = cover {
            images.insert(photo.id, draw(photo.id));
        }
    }
    for photo in &data.scrapbook_photos {
        images.insert(photo.id, draw(photo.id));
    }
    let snapshot = Snapshot { data, images };
    let destinations = Rc::new(std::cell::RefCell::new(Vec::<SidebarFilter>::new()));
    let album_requests = Rc::new(std::cell::RefCell::new(Vec::<i64>::new()));
    let navigate: Navigate = Rc::new({
        let destinations = destinations.clone();
        move |destination| destinations.borrow_mut().push(destination)
    });
    let open: OpenPhoto = Rc::new(|_, _, _| {});
    let request_album: Rc<dyn Fn(i64)> = Rc::new({
        let album_requests = album_requests.clone();
        move |id| album_requests.borrow_mut().push(id)
    });
    let dashboard = super::scrapbook::ScrapbookDashboard::new(
        &navigate,
        path.clone(),
        request_album,
        Rc::new(|_| {}),
        Rc::new(|_| {}),
    );
    dashboard.root.set_visible(true);
    dashboard.populate(&snapshot, &navigate, &open);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_child(Some(&dashboard.root));
    let window = gtk::Window::new();
    window.set_title(Some("PIC Scrapbook Visual Fixture"));
    window.set_default_size(1550, 900);
    window.set_child(Some(&scroller));
    window.present();
    let context = glib::MainContext::default();
    for _ in 0..80 {
        while context.pending() {
            context.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(12));
    }
    assert!(
        dashboard.root.width() > 1000,
        "scrapbook root needs a wide preview viewport"
    );
    if let Ok(dir) = std::env::var("PIC_SCRAPBOOK_SCREENSHOT_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        let window_id = std::process::Command::new("xdotool")
            .args([
                "search",
                "--onlyvisible",
                "--name",
                "^PIC Scrapbook Visual Fixture$",
            ])
            .output()
            .expect("xdotool available");
        assert!(
            window_id.status.success(),
            "GUI window not found by xdotool"
        );
        let id = String::from_utf8_lossy(&window_id.stdout)
            .lines()
            .last()
            .expect("window id")
            .to_string();
        for (width, height, name) in [
            (1550, 900, "scrapbook-1550x900.png"),
            (1366, 768, "scrapbook-1366x768.png"),
        ] {
            window.set_default_size(width, height);
            // The default Xvfb screen is only 1280 wide. Resize the actual
            // X11 test window, not merely its GTK default-size hint, so
            // the two screenshots validate distinct real window sizes.
            let resized = std::process::Command::new("xdotool")
                .args([
                    "windowsize",
                    "--sync",
                    &id,
                    &width.to_string(),
                    &height.to_string(),
                ])
                .status()
                .expect("resize test window");
            assert!(resized.success(), "could not resize GTK screenshot window");
            for _ in 0..35 {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(Duration::from_millis(12));
            }
            let target = Path::new(&dir).join(name);
            let status = std::process::Command::new("import")
                .args(["-window", &id, target.to_str().unwrap()])
                .status()
                .expect("ImageMagick available");
            assert!(status.success(), "GTK screenshot capture failed");
            assert!(target.is_file(), "missing screenshot");
            let output = std::process::Command::new("identify")
                .args(["-format", "%wx%h", target.to_str().unwrap()])
                .output()
                .expect("ImageMagick identify");
            assert!(output.status.success());
            let actual = String::from_utf8_lossy(&output.stdout);
            assert_eq!(
                actual,
                format!("{width}x{height}"),
                "GTK screenshot was cropped by the virtual desktop"
            );
        }
    }
    // Clicking an album previews it inside the Library. The Full Albums
    // page is only opened by the explicit View All Albums action.
    fn find_class(widget: &gtk::Widget, class: &str) -> Option<gtk::Widget> {
        if widget.has_css_class(class) {
            return Some(widget.clone());
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            child = current.next_sibling();
            if let Some(found) = find_class(&current, class) {
                return Some(found);
            }
        }
        None
    }
    fn find_label(widget: &gtk::Widget, label: &str) -> Option<gtk::Button> {
        if let Ok(button) = widget.clone().downcast::<gtk::Button>() {
            if button.label().as_deref() == Some(label) {
                return Some(button);
            }
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            child = current.next_sibling();
            if let Some(found) = find_label(&current, label) {
                return Some(found);
            }
        }
        None
    }
    let root_widget = dashboard.root.upcast_ref::<gtk::Widget>();
    let album_scroll = find_class(root_widget, "scrapbook-album-scroller")
        .expect("album shelf must have its own scrollbar");
    let photo_scroll = find_class(root_widget, "scrapbook-photo-scroller")
        .expect("album photos must have their own scrollbar");
    assert!(album_scroll.is::<gtk::ScrolledWindow>());
    assert!(photo_scroll.is::<gtk::ScrolledWindow>());
    let photo_track = find_class(root_widget, "scrapbook-photo-grid")
        .unwrap()
        .downcast::<gtk::Box>()
        .unwrap();
    assert_eq!(photo_track.orientation(), gtk::Orientation::Horizontal);
    let album_track = find_class(root_widget, "scrapbook-albums-row")
        .unwrap()
        .downcast::<gtk::Box>()
        .unwrap();
    assert_eq!(album_track.orientation(), gtk::Orientation::Horizontal);
    let first_card = album_track
        .first_child()
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    // The album shelf is alphabetically sorted; Concrete Palisade comes first.
    first_card.emit_clicked();
    assert_eq!(album_requests.borrow().as_slice(), &[album_two.id]);
    assert_eq!(dashboard.active_album(), Some(album_two.id));
    assert!(!dashboard.accepts_snapshot(&snapshot));
    assert!(
        destinations.borrow().is_empty(),
        "album preview must not navigate"
    );
    let data_two = db::library_home_data_for_album(&conn, Some(album_two.id)).unwrap();
    let mut images_two = HashMap::new();
    for photo in &data_two.scrapbook_photos {
        images_two.insert(photo.id, draw(photo.id));
    }
    dashboard.populate(
        &Snapshot {
            data: data_two,
            images: images_two,
        },
        &navigate,
        &open,
    );
    assert_eq!(photo_track.first_child().is_some(), true);
    assert!(!dashboard.album_is_loading());
    find_label(root_widget, "View all albums")
        .expect("Library must offer explicit navigation to the Albums page")
        .emit_clicked();
    assert_eq!(&*destinations.borrow(), &[SidebarFilter::Albums]);
    window.destroy();
    drop(conn);
    let _ = std::fs::remove_file(path);
}

/// A library switch fills the scrapbook again: the photo tiles it replaces
/// must be freed with their previews, not kept alive by their own click
/// handlers (each switch leaked the whole strip, 8-38 MiB).
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn scrapbook_refill_frees_the_replaced_photo_tiles() {
    gtk::init().expect("GTK test display");
    let (path, conn) = fixture();
    let album = db::create_album(&conn, "Strip").unwrap();
    db::add_photos_to_album(&conn, album.id, &[1, 2]).unwrap();
    let data = db::library_home_data_for_album(&conn, Some(album.id)).unwrap();
    assert!(
        !data.scrapbook_photos.is_empty(),
        "the fixture fills the strip"
    );
    let images = data
        .scrapbook_photos
        .iter()
        .map(|photo| {
            let image = PreviewImage {
                width: 4,
                height: 4,
                pixels: vec![128; 64],
                stand_in: false,
            };
            (photo.id, Arc::new(image))
        })
        .collect();
    let snapshot = Snapshot { data, images };
    let navigate: Navigate = Rc::new(|_| {});
    let open: OpenPhoto = Rc::new(|_, _, _| {});
    let dashboard = super::scrapbook::ScrapbookDashboard::new(
        &navigate,
        path.clone(),
        Rc::new(|_| {}),
        Rc::new(|_| {}),
        Rc::new(|_| {}),
    );
    let tiles = || {
        let mut buttons = Vec::<gtk::Button>::new();
        collect(dashboard.root.upcast_ref(), &mut buttons);
        buttons
            .into_iter()
            .filter(|button| button.has_css_class("scrapbook-photo-tile"))
            .collect::<Vec<_>>()
    };

    dashboard.populate(&snapshot, &navigate, &open);
    let replaced: Vec<_> = tiles().iter().map(|tile| tile.downgrade()).collect();
    assert!(!replaced.is_empty(), "the strip shows photo tiles");
    dashboard.populate(&snapshot, &navigate, &open);
    let context = glib::MainContext::default();
    while context.pending() {
        context.iteration(false);
    }

    assert!(!tiles().is_empty(), "the refilled strip shows photo tiles");
    assert!(
        replaced.iter().all(|tile| tile.upgrade().is_none()),
        "replaced photo tiles are freed"
    );
    drop(conn);
    let _ = std::fs::remove_file(path);
}

/// Home in a window `width` × `height`, with one 2400 × 1200 photo that is
/// everywhere on the page and only a small stand-in of it so far.
struct Shown {
    window: gtk::Window,
    home: CinematicHome,
    snapshot: Rc<Snapshot>,
    content: gtk::Box,
    opened: Rc<std::cell::RefCell<Vec<(usize, usize)>>>,
    files: [std::path::PathBuf; 2],
}

impl Shown {
    fn new(width: i32, height: i32, library: std::ops::RangeInclusive<i64>) -> Self {
        libadwaita::init().unwrap();
        install_home_css(&gtk::gdk::Display::default().unwrap());
        let (path, connection) = fixture();
        let original = path.with_extension("jpg");
        image::RgbImage::from_fn(2400, 1200, |x, _| {
            image::Rgb([if x % 24 < 12 { 0 } else { 255 }; 3])
        })
        .save(&original)
        .unwrap();
        let photo = |id| db::Photo {
            id,
            path: original.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let mut data = db::library_home_data(&connection).unwrap();
        data.added = library.map(photo).collect();
        data.edited = vec![data.added[0].clone()];
        data.favorites = vec![data.added[0].clone()];
        data.albums[0].1 = Some(data.added[0].clone());
        let stand_in = Arc::new(PreviewImage {
            width: 64,
            height: 32,
            pixels: vec![128; 64 * 32 * 4],
            stand_in: false,
        });
        let images = data.added.iter().map(|p| (p.id, stand_in.clone()));
        let snapshot = Rc::new(Snapshot {
            images: images.collect(),
            data,
        });
        let root = gtk::ScrolledWindow::new();
        root.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 16);
        root.set_child(Some(&content));
        let navigate: Navigate = Rc::new(|_| {});
        let edit: PhotoCommand = Rc::new(|_| {});
        let opened = Rc::new(std::cell::RefCell::new(Vec::new()));
        let open: OpenPhoto = {
            let opened = opened.clone();
            Rc::new(move |photos, index, _| opened.borrow_mut().push((photos.len(), index)))
        };
        let home = CinematicHome::new(&root, &content, &navigate, &edit, &open);
        home.populate(snapshot.clone());
        let window = gtk::Window::new();
        window.set_default_size(width, height);
        window.set_child(Some(&root));
        window.present();
        Self {
            window,
            home,
            snapshot,
            content,
            opened,
            files: [original, path],
        }
    }

    fn mosaic(&self) -> mosaic::Mosaic {
        let mut found = Vec::new();
        collect(self.content.upcast_ref(), &mut found);
        assert_eq!(found.len(), 1);
        found.remove(0)
    }

    /// Every photo on the page is as sharp as its place.
    fn sharp(&self) -> bool {
        let mosaic = self.mosaic();
        let covers = |index: usize, (w, h): (u32, u32)| {
            let pixels = self.home.photos.previews.pixels(index);
            w > 30 && pixels.width() >= w as i32 && pixels.height() >= h as i32
        };
        let large = match mosaic.photo_size(0) {
            (0, 0) => return false,
            _ => (0..self.home.photos.shown.photos.borrow().len())
                .map(|index| (index, mosaic.photo_size(index)))
                .filter(|(_, size)| size.0 > 0)
                .all(|(index, size)| covers(index, size)),
        };
        large
            && self.home.cards.iter().enumerate().all(|(index, card)| {
                let (w, h) = (f64::from(card.width()), f64::from(card.height()));
                covers(
                    CARD_SPOTS + index,
                    preview::physical(w, h, card.scale_factor()),
                )
            })
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.window.close();
        for file in &self.files {
            let _ = std::fs::remove_file(file);
        }
        look::apply(look::IndexPage::Honeycomb);
    }
}

fn wait(what: &str, ready: impl Fn() -> bool) {
    let start = std::time::Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Issue #327: Settings > Interface > Index page changes the page at once; the
/// honeycomb fits a wide and a narrow window.
#[test]
#[ignore = "requires a GTK display"]
fn the_index_page_changes_between_honeycomb_and_blocks() {
    let shown = Shown::new(1300, 860, 1..=20);
    let tiles = || shown.mosaic().tiles().len();
    let bounds = |widget: &gtk::Widget| widget.compute_bounds(&shown.content).unwrap();
    wait("no honeycomb", || shown.sharp() && tiles() > 8);
    let mosaic = shown.mosaic();
    for (_, picture) in &shown.mosaic().tiles() {
        for card in &shown.home.cards {
            let (card, tile) = (bounds(card.upcast_ref()), bounds(picture.upcast_ref()));
            assert!(card.intersection(&tile).is_none(), "a card under the comb");
        }
    }
    assert_eq!(mosaic.height(), shown.content.parent().unwrap().height());

    look::apply(look::IndexPage::Blocks);
    // Square stand-ins of wide photos: one cinematic photo alone.
    wait("no blocks", || tiles() == 1 && shown.sharp());
    let mosaic = shown.mosaic();
    let hero = bounds(mosaic.upcast_ref());
    assert!(hero.y() + hero.height() < bounds(shown.home.cards[0].upcast_ref()).y());

    look::apply(look::IndexPage::Honeycomb);
    wait("no honeycomb again", || shown.sharp() && tiles() > 8);
    drop(shown);

    let shown = Shown::new(600, 900, 1..=20);
    wait("no narrow honeycomb", || shown.sharp());
    let bounds = |widget: &gtk::Widget| widget.compute_bounds(&shown.content).unwrap();
    let comb = bounds(shown.mosaic().upcast_ref());
    assert_eq!(
        (comb.x(), comb.width() as i32),
        (0.0, shown.content.width())
    );
    assert!(comb.y() > 150.0, "below the text");
    for card in &shown.home.cards {
        let card = bounds(card.upcast_ref());
        assert!(card.y() >= comb.y() + comb.height(), "cards below the comb");
        assert!(card.x() + card.width() <= shown.content.width() as f32);
    }
}

/// The mouse on a large photo zooms it, in both looks, and a click opens it.
#[test]
#[ignore = "requires a GTK display"]
fn the_large_photos_zoom_and_open() {
    for (page, library) in [
        (look::IndexPage::Honeycomb, 1..=12),
        (look::IndexPage::Honeycomb, 1..=1),
        (look::IndexPage::Blocks, 1..=12),
    ] {
        look::apply(page);
        let count = library.end() - library.start() + 1;
        let shown = Shown::new(1300, 860, library);
        wait("no photos", || shown.sharp());
        let tiles = shown.mosaic().tiles();
        let (tile, picture) = &tiles[0];
        tile.set_state_flags(gtk::StateFlags::PRELIGHT, false);
        assert!(crate::photo_zoom::is_zoomed(picture), "ignores the mouse");
        assert!(!tiles[1..]
            .iter()
            .any(|(_, other)| crate::photo_zoom::is_zoomed(other)));
        shown.home.populate(shown.snapshot.clone());
        assert!(
            crate::photo_zoom::is_zoomed(picture),
            "a refresh stopped it"
        );
        tile.unset_state_flags(gtk::StateFlags::PRELIGHT);
        wait("stays zoomed", || !crate::photo_zoom::is_zoomed(picture));

        let click = tile
            .observe_controllers()
            .into_iter()
            .find_map(|item| item.unwrap().downcast::<gtk::GestureClick>().ok())
            .unwrap();
        let (x, y) = (
            f64::from(tile.width()) / 2.0,
            f64::from(tile.height()) / 2.0,
        );
        click.emit_by_name::<()>("released", &[&1, &x, &y]);
        let photos = if page == look::IndexPage::Blocks {
            1
        } else {
            count as usize
        };
        assert_eq!(*shown.opened.borrow(), [(photos, 0)]);
        if page == look::IndexPage::Honeycomb {
            click.emit_by_name::<()>("released", &[&1, &1.0, &1.0]);
            assert_eq!(shown.opened.borrow().len(), 1, "beside the hexagon");
        }
    }
}

#[test]
#[ignore = "requires a GTK display"]
fn home_upgrades_hero_and_all_four_card_stand_ins() {
    let shown = Shown::new(1440, 900, 1..=1);
    assert_eq!(shown.home.photos.previews.pixels(0).width(), 64);
    wait("Home still showing undersized images", || shown.sharp());
    let bytes = shown.home.photos.previews.pixels(0).read_pixel_bytes();
    assert!(bytes.as_ref().chunks_exact(4).any(|px| px[0] < 30));

    // The mouse over a card zooms its photo, as in the galleries, and a
    // refresh of the page meanwhile does not stop it (issue #329).
    let zoomed = |card: &gtk::Picture| crate::photo_zoom::is_zoomed(card);
    for card in &shown.home.cards {
        let button = card.ancestor(gtk::Button::static_type()).unwrap();
        button.set_state_flags(gtk::StateFlags::PRELIGHT, false);
        assert!(zoomed(card), "the photo ignores the mouse");
        shown.home.populate(shown.snapshot.clone());
        assert!(zoomed(card), "a refresh stopped the zoom");
        button.unset_state_flags(gtk::StateFlags::PRELIGHT);
        wait("stays zoomed", || !zoomed(card));
    }
}
