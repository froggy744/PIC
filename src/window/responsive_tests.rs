use super::*;

fn settle() {
    let context = glib::MainContext::default();
    let until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < until {
        while context.pending() {
            context.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn split(widget: &gtk::Widget) -> Option<adw::OverlaySplitView> {
    if let Some(split) = widget.downcast_ref::<adw::OverlaySplitView>() {
        return Some(split.clone());
    }
    let mut child = widget.first_child();
    while let Some(w) = child {
        if let Some(found) = split(&w) {
            return Some(found);
        }
        child = w.next_sibling();
    }
    None
}

fn descendants(widget: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut result = vec![widget.clone()];
    let mut child = widget.first_child();
    while let Some(widget) = child {
        result.extend(descendants(&widget));
        child = widget.next_sibling();
    }
    result
}

fn check_live_sidebar_drag(layout: &str, destination: &str, compact: bool) {
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("io.pic.SidebarDragTest")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let directory = std::env::temp_dir().join(format!(
        "pic-sidebar-drag-{}-{layout}-{}-{compact}",
        std::process::id(),
        destination.replace(':', "-")
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("library.db");
    let connection = db::open(&path).unwrap();
    for (key, value) in [
        (LAST_VIEW_SETTING_KEY, destination),
        (db::START_ON_HOME_SETTING_KEY, "false"),
        ("photo_layout", layout),
        (GRID_THUMBNAIL_SIZE_SETTING_KEY, "219"),
        (WINDOW_WIDTH_SETTING_KEY, "1440"),
        (WINDOW_HEIGHT_SETTING_KEY, "900"),
        (SIDEBAR_WIDTH_FRACTION_SETTING_KEY, "0.22"),
    ] {
        db::set_setting(&connection, key, value).unwrap();
    }
    connection
        .execute(
            "INSERT INTO folders(id,path,name) VALUES (1,?1,'Resize test')",
            [directory.to_str().unwrap()],
        )
        .unwrap();
    let image_path = directory.join("sample.png");
    image::RgbImage::from_pixel(32, 24, image::Rgb([80, 140, 210]))
        .save(&image_path)
        .unwrap();
    for id in 1..=240 {
        let photo_path = directory.join(format!("photo-{id}.png"));
        std::fs::hard_link(&image_path, &photo_path).unwrap();
        connection.execute(
            "INSERT INTO photos(id,path,folder_id,width,height,added_at) VALUES (?1,?2,1,32,24,?1)",
            rusqlite::params![id, photo_path.to_str().unwrap()],
        ).unwrap();
    }
    let window = build(&app, connection);
    window.present();
    settle();
    let split = split(window.upcast_ref()).unwrap();
    if compact {
        // Like full_window_can_resize_narrow_and_restore_sidebar: keep
        // requesting the narrow size while responsive header fields release
        // their previous minimum.
        for attempt in 0..6 {
            window.set_default_size(900 - (attempt % 2), 900);
            settle();
            if split.is_collapsed() {
                break;
            }
        }
        assert!(
            split.is_collapsed(),
            "window={} never crossed the breakpoint",
            window.width()
        );
        split.set_show_sidebar(true);
        settle();
    }
    // The host display may cap the requested 1440px window to its available
    // logical width. Verify the mode GTK actually chose and base the resize
    // expectation on that mode: expanded split view allocates width away from
    // the gallery, while a collapsed sidebar is an overlay.
    let collapsed_overlay = split.is_collapsed();
    eprintln!(
        "sidebar drag mode={}: window={} split={} collapsed={} compact_setup={compact}",
        if collapsed_overlay {
            "overlay"
        } else {
            "split"
        },
        window.width(),
        split.width(),
        collapsed_overlay,
    );
    let sidebar = split.sidebar().unwrap();
    let handle = descendants(window.upcast_ref())
        .into_iter()
        .find(|widget| widget.has_css_class("sidebar-resize-handle"))
        .unwrap();
    let controllers = handle.observe_controllers();
    let drag = (0..controllers.n_items())
        .find_map(|index| controllers.item(index).and_downcast::<gtk::GestureDrag>())
        .unwrap();
    let visible_tiles = || {
        descendants(window.upcast_ref())
            .into_iter()
            .filter_map(|widget| widget.downcast::<grid::SquareTile>().ok())
            .filter(|tile| tile.is_mapped() && tile.photo().is_some())
            .collect::<Vec<_>>()
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    while visible_tiles().is_empty() && Instant::now() < deadline {
        settle();
    }
    let tiles = visible_tiles();
    assert!(!tiles.is_empty(), "{layout}/{destination}: no live tiles");
    let mut ancestor = tiles[0].parent();
    let scroll = loop {
        let widget = ancestor.expect("tile has no scroller");
        if let Ok(scroll) = widget.clone().downcast::<gtk::ScrolledWindow>() {
            break scroll;
        }
        ancestor = widget.parent();
    };
    scroll
        .vadjustment()
        .set_value(scroll.vadjustment().upper() * 0.4);
    settle();
    let original_scroll = scroll.vadjustment().value();

    let sidebar_start = sidebar.width();
    let content_start = split.content().unwrap().width();
    let effective_min_width = f64::from(
        split
            .sidebar()
            .unwrap()
            .measure(gtk::Orientation::Horizontal, -1)
            .0,
    )
    .max(SIDEBAR_MIN_WIDTH) as i32;
    eprintln!(
        "sidebar drag constraints: configured_min={} measured_child_min={} effective_min={} allocated_start={}",
        SIDEBAR_MIN_WIDTH,
        split.sidebar().unwrap().measure(gtk::Orientation::Horizontal, -1).0,
        effective_min_width,
        sidebar_start,
    );
    let press_x = 6.0_f64;
    let origin = handle
        .compute_point(&split, &gtk::graphene::Point::new(0.0, 0.0))
        .unwrap();
    let press_in_split = f64::from(origin.x()) + press_x;
    drag.emit_by_name::<()>("drag-begin", &[&press_x, &150.0_f64]);

    // GTK reports drag offsets in handle-local coordinates. As the handle
    // moves, send the local position of the SAME pointer in the split view.
    // A moving coordinate origin must never make a stationary pointer toggle
    // the sidebar between its old and new widths.
    let mut previous = None::<(
        f64,
        f64,
        std::collections::HashMap<i64, gtk::graphene::Rect>,
    )>;
    let minimum_movement = effective_min_width - sidebar_start;
    for (movement, expected_width) in [
        (80.0_f64, sidebar_start + 80),
        (80.0, sidebar_start + 80),
        (180.0, sidebar_start + 180),
        (180.0, sidebar_start + 180),
        ((600 - sidebar_start) as f64, 600),
        ((600 - sidebar_start) as f64, 600),
        (40.0, sidebar_start + 40),
        (40.0, sidebar_start + 40),
        (minimum_movement as f64, effective_min_width),
        (0.0, sidebar_start),
    ] {
        let origin = handle
            .compute_point(&split, &gtk::graphene::Point::new(0.0, 0.0))
            .unwrap();
        let offset = press_in_split + movement - f64::from(origin.x()) - press_x;
        drag.emit_by_name::<()>("drag-update", &[&offset, &0.0_f64]);
        settle();
        let collapsed_overlay_now = split.is_collapsed();
        assert!((sidebar.width() - expected_width).abs() <= 1,
            "{layout}/{destination}: sidebar did not follow pointer BEFORE release: start={sidebar_start} movement={movement} actual={}", sidebar.width());
        let content_delta = if collapsed_overlay_now {
            0
        } else {
            expected_width - sidebar_start
        };
        assert!(
            (split.content().unwrap().width() - content_start + content_delta).abs() <= 1,
            "{layout}/{destination}: gallery did not resize live: window={} split={} collapsed={} sidebar_start={} sidebar_now={} content_start={} content_now={} expected_delta={}",
            window.width(),
            split.width(),
            split.is_collapsed(),
            sidebar_start,
            sidebar.width(),
            content_start,
            split.content().unwrap().width(),
            content_delta,
        );
        let tiles = visible_tiles();
        assert!(
            !tiles.is_empty(),
            "{layout}/{destination}: tiles disappeared during resize"
        );
        assert!(
            tiles
                .iter()
                .any(|tile| tile.transition_paintable().is_some()),
            "{layout}/{destination}: live tiles lost their images"
        );
        let bounds = tiles
            .iter()
            .filter_map(|tile| Some((tile.photo()?.id(), tile.compute_bounds(&scroll)?)))
            .collect::<std::collections::HashMap<_, _>>();
        if let Some((last_movement, last_scroll, last_bounds)) = &previous {
            if *last_movement == movement {
                assert!(
                    (scroll.vadjustment().value() - last_scroll).abs() < 1.0,
                    "stationary pointer moved the scroll position"
                );
                for (id, rect) in &bounds {
                    let old = last_bounds
                        .get(id)
                        .expect("stationary pointer replaced a tile");
                    assert!(
                        (rect.x() - old.x()).abs() < 1.0
                            && (rect.y() - old.y()).abs() < 1.0
                            && (rect.width() - old.width()).abs() < 1.0
                            && (rect.height() - old.height()).abs() < 1.0,
                        "{layout}/{destination}: tile {id} jittered under a stationary pointer"
                    );
                }
            }
        }
        previous = Some((movement, scroll.vadjustment().value(), bounds));
    }
    drag.emit_by_name::<()>("drag-end", &[&0.0_f64, &0.0_f64]);
    settle();
    assert!(
        (sidebar.width() - sidebar_start).abs() <= 1,
        "release changed the final width"
    );
    if layout != "grid" {
        assert!(
            (scroll.vadjustment().value() - original_scroll).abs() < 4.0,
            "resizing back to the starting width lost the photo wall scroll anchor"
        );
    }
    drag.emit_by_name::<()>("drag-begin", &[&press_x, &150.0_f64]);
    drag.emit_by_name::<()>("drag-end", &[&0.0_f64, &0.0_f64]);
    settle();
    assert!(
        (sidebar.width() - sidebar_start).abs() <= 1,
        "click without motion resized the sidebar"
    );
    window.close();
    settle();
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn sidebar_drag_resizes_photos_grid_live() {
    check_live_sidebar_drag("grid", "all", false);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn sidebar_drag_resizes_folder_grid_live() {
    check_live_sidebar_drag("grid", "folder:1", false);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn sidebar_drag_keeps_photo_wall_stable_under_stationary_pointer() {
    check_live_sidebar_drag("photo_wall", "all", false);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn sidebar_drag_keeps_masonry_stable_under_stationary_pointer() {
    check_live_sidebar_drag("masonry", "all", false);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn sidebar_drag_resizes_compact_sidebar_live() {
    check_live_sidebar_drag("photo_wall", "all", true);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn full_window_can_resize_narrow_and_restore_sidebar() {
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("io.pic.ResponsiveWindowTest")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let path =
        std::env::temp_dir().join(format!("pic-responsive-window-{}.db", std::process::id()));
    let window = build(&app, db::open(&path).unwrap());
    window.present();
    settle();
    let split = split(window.upcast_ref()).unwrap();
    for (width, height) in [
        (1920, 1000),
        (960, 650),
        (600, 650),
        (1440, 900),
        (960, 650),
        (600, 650),
    ] {
        // Continue native resize requests while responsive fields release
        // their previous minimum. A permanent size floor cannot pass.
        for attempt in 0..6 {
            window.set_default_size(width - (attempt % 2), height);
            settle();
            if window.width() <= width + 2 {
                break;
            }
        }
        assert!(
            window.width() <= width + 2,
            "requested {width}, actual {}, minimum {}",
            window.width(),
            window.measure(gtk::Orientation::Horizontal, -1).0
        );
        eprintln!(
            "resize requested={width} actual={} collapsed={}",
            window.width(),
            split.is_collapsed()
        );
        assert_eq!(split.is_collapsed(), width <= 1050);
        assert_eq!(split.shows_sidebar(), width > 1080);
        if split.is_collapsed() {
            split.set_show_sidebar(true);
            settle();
            assert!(
                split.sidebar().unwrap().width() < split.width(),
                "sidebar covers the entire window: sidebar={} split={}",
                split.sidebar().unwrap().width(),
                split.width()
            );
            split.set_show_sidebar(false);
            settle();
        }
    }
    window.close();
    let _ = std::fs::remove_file(path);
}

#[test]
#[ignore = "requires a GTK display; run individually for each PIC_TEST_THEME"]
fn theme_header_edges_align() {
    adw::init().unwrap();
    let theme = std::env::var("PIC_TEST_THEME").unwrap_or_else(|_| "lars".into());
    let app = adw::Application::builder()
        .application_id("io.pic.HeaderAlignmentTest")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let directory = std::env::temp_dir().join(format!("pic-header-test-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let connection = db::open(&directory.join("library.db")).unwrap();
    for (key, value) in [
        ("appearance-theme", theme.as_str()),
        (WINDOW_WIDTH_SETTING_KEY, "1440"),
        (WINDOW_HEIGHT_SETTING_KEY, "900"),
        (SIDEBAR_WIDTH_FRACTION_SETTING_KEY, "0.22"),
    ] {
        db::set_setting(&connection, key, value).unwrap();
    }
    let compact = std::env::var_os("PIC_TEST_COMPACT").is_some();
    db::set_setting(
        &connection,
        "compact-sidebar-enabled",
        if compact { "true" } else { "false" },
    )
    .unwrap();
    let window = build(&app, connection);
    window.present();
    settle();
    if !compact {
        split(window.upcast_ref()).unwrap().set_show_sidebar(true);
        settle();
    }
    let widgets = descendants(window.upcast_ref());
    let left = widgets
        .iter()
        .find(|w| w.has_css_class("layout-left-header") && w.is_mapped())
        .unwrap();
    let right = widgets
        .iter()
        .find(|w| w.has_css_class("layout-right-header"))
        .unwrap();
    if compact {
        let dock = widgets
            .iter()
            .find(|w| w.has_css_class("compact-sidebar-dock"))
            .unwrap();
        let page = dock.first_child().unwrap();
        let d = dock.compute_bounds(&window).unwrap();
        let p = page.compute_bounds(&window).unwrap();
        assert!((d.y() - p.y()).abs() < 0.1, "compact dock has top padding");
        assert!(
            (d.y() + d.height() - p.y() - p.height()).abs() < 0.1,
            "compact dock has bottom padding"
        );
    }
    for width in [1440, 1100, 1600] {
        window.set_default_size(width, 900);
        settle();
        let l = left.compute_bounds(&window).unwrap();
        let r = right.compute_bounds(&window).unwrap();
        let left_bottom = l.y() + l.height();
        let right_bottom = r.y() + r.height();
        assert!(
            (l.y() - r.y()).abs() < 0.1,
            "{theme}: header top edges differ: left={}, right={}",
            l.y(),
            r.y()
        );
        eprintln!("{theme} width={width}: left bottom={left_bottom}, right bottom={right_bottom}");
        assert!(
            (left_bottom - right_bottom).abs() < 0.1,
            "{theme}: header bottom edges differ: left={left_bottom}, right={right_bottom}"
        );
    }
    if std::env::var_os("PIC_TEST_THEME_SWITCHES").is_some() {
        let appearance = widgets
            .iter()
            .find(|w| w.tooltip_text().as_deref() == Some("Appearance"))
            .unwrap()
            .downcast_ref::<gtk::Button>()
            .unwrap();
        appearance.emit_clicked();
        settle();
        let settings = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Window>().ok())
            .find(|w| w.title().as_deref() == Some("Settings"))
            .unwrap();
        let checks: Vec<_> = descendants(settings.upcast_ref())
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::CheckButton>().ok())
            .filter(|w| {
                w.tooltip_text()
                    .is_some_and(|id| std::path::Path::new("themes").join(id.as_str()).is_dir())
            })
            .collect();
        assert_eq!(
            checks.len(),
            crate::css::theme_discovery::discover(std::path::Path::new("themes")).len()
        );
        for check in checks {
            let id = check.tooltip_text().unwrap();
            let row = check.ancestor(gtk::ListBoxRow::static_type()).unwrap();
            assert!(row.grab_focus());
            assert!(std::process::Command::new("xdotool")
                .args([
                    "search",
                    "--name",
                    "^Settings$",
                    "windowfocus",
                    "--sync",
                    "key",
                    "Return"
                ])
                .status()
                .unwrap()
                .success());
            settle();
            let saved = db::open(&directory.join("library.db")).unwrap();
            assert_eq!(
                db::setting(&saved, "appearance-theme").unwrap().as_deref(),
                Some(id.as_str()),
                "Enter did not activate {id}"
            );
            let l = left.compute_bounds(&window).unwrap();
            let r = right.compute_bounds(&window).unwrap();
            eprintln!(
                "switch + Enter {id}: left bottom={}, right bottom={}",
                l.y() + l.height(),
                r.y() + r.height()
            );
            assert!(
                (l.y() + l.height() - r.y() - r.height()).abs() < 0.1,
                "misaligned after switching to {id}"
            );
        }
        settings.close();
    }
    window.close();
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn honeycomb_properties_preserves_visible_photo_through_repeated_toggles() {
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("io.pic.HoneycombInspectorTest")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let directory =
        std::env::temp_dir().join(format!("pic-inspector-anchor-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let mut connection = db::open(&directory.join("library.db")).unwrap();
    for (key, value) in [
        (LAST_VIEW_SETTING_KEY, "all"),
        (db::START_ON_HOME_SETTING_KEY, "false"),
        ("photo_layout", "honeycomb"),
        (GRID_THUMBNAIL_SIZE_SETTING_KEY, "180"),
        (WINDOW_WIDTH_SETTING_KEY, "1440"),
        (WINDOW_HEIGHT_SETTING_KEY, "900"),
    ] {
        db::set_setting(&connection, key, value).unwrap();
    }
    connection
        .execute(
            "INSERT INTO folders(id,path,name) VALUES (1,?1,'Inspector test')",
            [directory.to_str().unwrap()],
        )
        .unwrap();
    let real_library = std::env::var_os("PIC_TEST_INSPECTOR_LIBRARY");
    let photos = if let Some(path) = real_library {
        let source =
            rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let mut query = source
            .prepare("SELECT path,width,height FROM photos WHERE trashed=0")
            .unwrap();
        let rows = query
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .unwrap();
        let photos = rows
            .filter_map(Result::ok)
            .filter(|(path, _, _)| std::path::Path::new(path).is_file())
            .take(4708)
            .collect::<Vec<_>>();
        assert_eq!(
            photos.len(),
            4708,
            "real library needs 4,708 available photos"
        );
        photos
    } else {
        let image_path = directory.join("sample.jpg");
        image::RgbImage::from_pixel(32, 24, image::Rgb([80, 140, 210]))
            .save(&image_path)
            .unwrap();
        (1..=4708)
            .map(|id| {
                let photo_path = directory.join(format!("photo-{id}.jpg"));
                std::fs::hard_link(&image_path, &photo_path).unwrap();
                (photo_path.to_string_lossy().into_owned(), 32, 24)
            })
            .collect()
    };
    {
        let transaction = connection.transaction().unwrap();
        for (index, (path, width, height)) in photos.iter().enumerate() {
            let id = index as i64 + 1;
            transaction.execute(
                "INSERT INTO photos(id,path,folder_id,width,height,added_at) VALUES (?1,?2,1,?3,?4,?1)",
                rusqlite::params![id, path, width, height],
            ).unwrap();
        }
        transaction.commit().unwrap();
    }
    let window = build(&app, connection);
    window.present();
    settle();
    let visible_tiles = || {
        descendants(window.upcast_ref())
            .into_iter()
            .filter_map(|widget| widget.downcast::<grid::SquareTile>().ok())
            .filter(|tile| tile.is_mapped() && tile.photo().is_some())
            .collect::<Vec<_>>()
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while visible_tiles().is_empty() && Instant::now() < deadline {
        settle();
    }
    let tile = visible_tiles()
        .into_iter()
        .next()
        .expect("Honeycomb did not load");
    assert!(tile.has_css_class("honeycomb-tile"));
    let mut ancestor = tile.parent();
    let scroll = loop {
        let widget = ancestor.expect("tile has no scroller");
        if let Ok(scroll) = widget.clone().downcast::<gtk::ScrolledWindow>() {
            break scroll;
        }
        ancestor = widget.parent();
    };
    let inspector = descendants(window.upcast_ref())
        .into_iter()
        .filter_map(|widget| widget.downcast::<adw::OverlaySplitView>().ok())
        .find(|split| split.sidebar_position() == gtk::PackType::End)
        .expect("Properties split missing");
    let capture = |name: &str| {
        let Some(directory) = std::env::var_os("PIC_TEST_INSPECTOR_CAPTURE_DIR") else {
            return;
        };
        let snapshot = gtk::Snapshot::new();
        gtk::WidgetPaintable::new(Some(&window)).snapshot(
            &snapshot,
            window.width() as f64,
            window.height() as f64,
        );
        let node = snapshot.to_node().expect("window screenshot is empty");
        std::fs::create_dir_all(&directory).unwrap();
        window
            .renderer()
            .unwrap()
            .render_texture(&node, None)
            .save_to_png(std::path::Path::new(&directory).join(format!("{name}.png")))
            .unwrap();
    };
    let adjustment = scroll.vadjustment();
    adjustment.set_value((adjustment.upper() - adjustment.page_size()) * 0.5);
    settle();
    let zoom = descendants(window.upcast_ref())
        .into_iter()
        .find_map(|widget| {
            if widget.has_css_class("infobar-zoom") {
                widget.downcast::<gtk::Scale>().ok()
            } else {
                None
            }
        })
        .expect("gallery zoom slider missing");
    for cycle in 0..10 {
        if cycle == 0 || cycle == 5 {
            let before_width = visible_tiles()[0].width();
            zoom.set_value(if cycle == 0 { 2.0 } else { 5.0 });
            settle();
            settle();
            assert_ne!(
                visible_tiles()[0].width(),
                before_width,
                "zoom did not change tile size"
            );
        }
        if cycle == 3 || cycle == 7 {
            let before_width = window.width();
            window.set_default_size(if cycle == 3 { 1250 } else { 1440 }, 900);
            settle();
            assert_ne!(window.width(), before_width, "window did not resize");
        }
        for open in [true, false] {
            let center = adjustment.page_size() as f32 * 0.5;
            let tiles = visible_tiles();
            let (_, anchor_y) = tiles
                .iter()
                .filter_map(|tile| {
                    let bounds = tile.compute_bounds(&scroll)?;
                    (bounds.y() <= center && bounds.y() + bounds.height() > center)
                        .then_some((tile.photo()?.id(), bounds.y()))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            // The geometry anchor is the first photo in the row nearest the center.
            let (anchor_id, anchor_y, _) = tiles
                .iter()
                .filter_map(|tile| {
                    let bounds = tile.compute_bounds(&scroll)?;
                    ((bounds.y() - anchor_y).abs() < 1.0).then_some((
                        tile.photo()?.id(),
                        bounds.y(),
                        bounds.x(),
                    ))
                })
                .min_by(|left, right| left.2.total_cmp(&right.2))
                .unwrap();
            if cycle == 0 && open {
                capture("before");
            }
            inspector.set_show_sidebar(open);
            if cycle % 2 == 0 {
                let context = glib::MainContext::default();
                let until = Instant::now() + Duration::from_millis(75);
                while Instant::now() < until {
                    while context.pending() {
                        context.iteration(false);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                inspector.set_show_sidebar(!open);
                inspector.set_show_sidebar(open);
            }
            settle();
            settle();
            let actual = visible_tiles()
                .into_iter()
                .find(|tile| tile.photo().is_some_and(|photo| photo.id() == anchor_id))
                .and_then(|tile| tile.compute_bounds(&scroll))
                .unwrap_or_else(|| panic!("anchor photo {anchor_id} disappeared in cycle {cycle}"));
            assert!(
                (actual.y() - anchor_y).abs() <= 3.0,
                "anchor photo {anchor_id} shifted in cycle {cycle}: {} -> {}",
                anchor_y,
                actual.y()
            );
            if cycle == 0 {
                capture(if open { "open" } else { "closed" });
            }
            assert_eq!(scroll.hadjustment().value(), scroll.hadjustment().lower());
            assert_eq!(scroll.hscrollbar_policy(), gtk::PolicyType::Never);
            if cycle == 2 && open {
                let handle = descendants(inspector.upcast_ref())
                    .into_iter()
                    .find(|widget| widget.has_css_class("pic-properties-resize-handle"))
                    .expect("Properties divider missing");
                let controllers = handle.observe_controllers();
                let drag = (0..controllers.n_items())
                    .find_map(|index| controllers.item(index).and_downcast::<gtk::GestureDrag>())
                    .expect("Properties divider gesture missing");
                let width = inspector.sidebar().unwrap().width();
                drag.emit_by_name::<()>("drag-begin", &[&6.0_f64, &150.0_f64]);
                drag.emit_by_name::<()>("drag-update", &[&-60.0_f64, &0.0_f64]);
                drag.emit_by_name::<()>("drag-end", &[&-60.0_f64, &0.0_f64]);
                settle();
                assert_ne!(
                    inspector.sidebar().unwrap().width(),
                    width,
                    "divider did not resize"
                );
            }
        }
    }
    window.close();
    settle();
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn rotating_a_photo_redraws_only_its_tile() {
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("io.pic.RotateRefreshTest")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let directory = std::env::temp_dir().join(format!("pic-rotate-refresh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let connection = db::open(&directory.join("library.db")).unwrap();
    for (key, value) in [
        (LAST_VIEW_SETTING_KEY, "all"),
        (db::START_ON_HOME_SETTING_KEY, "false"),
        ("photo_layout", "grid"),
        (GRID_THUMBNAIL_SIZE_SETTING_KEY, "180"),
        (WINDOW_WIDTH_SETTING_KEY, "1440"),
        (WINDOW_HEIGHT_SETTING_KEY, "900"),
    ] {
        db::set_setting(&connection, key, value).unwrap();
    }
    connection
        .execute(
            "INSERT INTO folders(id,path,name) VALUES (1,?1,'Rotate test')",
            [directory.to_str().unwrap()],
        )
        .unwrap();
    for id in 1..=24i64 {
        let path = directory.join(format!("photo-{id}.jpg"));
        image::RgbImage::from_pixel(64, 48, image::Rgb([(id * 9) as u8, 120, 200]))
            .save(&path)
            .unwrap();
        connection
            .execute(
                "INSERT INTO photos(id,path,folder_id,width,height,added_at) VALUES (?1,?2,1,64,48,?1)",
                rusqlite::params![id, path.to_str().unwrap()],
            )
            .unwrap();
    }
    let window = build(&app, connection);
    window.present();
    let tiles = || {
        descendants(window.upcast_ref())
            .into_iter()
            .filter_map(|widget| widget.downcast::<grid::SquareTile>().ok())
            .filter(|tile| tile.is_mapped() && tile.photo().is_some())
            .collect::<Vec<_>>()
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    while (tiles().len() < 6
        || tiles()
            .iter()
            .any(|tile| tile.transition_paintable().is_none()))
        && Instant::now() < deadline
    {
        settle();
    }
    let rotate = descendants(window.upcast_ref())
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
        .find(|button| {
            button
                .tooltip_text()
                .is_some_and(|text| text.starts_with("Rotate clockwise"))
        })
        .expect("InfoBar rotate button missing");
    let selection = descendants(window.upcast_ref())
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk::GridView>().ok())
        .and_then(|view| view.model())
        .expect("gallery selection missing");
    selection.select_item(0, true);
    settle();
    let rotated = selection
        .item(0)
        .and_downcast::<crate::photo_object::PhotoObject>()
        .unwrap()
        .id();
    let before = tiles()
        .iter()
        .map(|tile| (tile.photo().unwrap().id(), tile.transition_paintable()))
        .collect::<Vec<_>>();
    assert!(before.len() > 6, "too few tiles to see a flash");

    rotate.emit_clicked();
    // Sample every few milliseconds: a gallery-wide refresh blanks the
    // other tiles only until their thumbnails reload.
    let mut disturbed = std::collections::BTreeSet::new();
    let context = glib::MainContext::default();
    let until = Instant::now() + Duration::from_millis(800);
    while Instant::now() < until {
        for tile in tiles() {
            let id = tile.photo().unwrap().id();
            let shown = before.iter().find(|(photo, _)| *photo == id);
            if id != rotated && shown.is_some_and(|(_, old)| tile.transition_paintable() != *old) {
                disturbed.insert(id);
            }
        }
        while context.pending() {
            context.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(
        disturbed.is_empty(),
        "rotating one photo redrew {} other tiles: {disturbed:?}",
        disturbed.len()
    );
    let tile = tiles()
        .into_iter()
        .find(|tile| tile.photo().is_some_and(|photo| photo.id() == rotated))
        .expect("rotated tile missing");
    assert_eq!(tile.photo().unwrap().rotation(), 90);
    let old = before.iter().find(|(photo, _)| *photo == rotated).unwrap();
    assert_ne!(
        tile.transition_paintable(),
        old.1,
        "the rotated tile was not redrawn"
    );
    window.close();
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn normal_window_shrinks_like_immersive_by_folding_header_tools() {
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("io.pic.HeaderFoldTest")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let path = std::env::temp_dir().join(format!("pic-header-fold-{}.db", std::process::id()));
    let connection = db::open(&path).unwrap();
    for (key, value) in [
        (LAST_VIEW_SETTING_KEY, "all"),
        (db::START_ON_HOME_SETTING_KEY, "false"),
        // Every InfoBar button pinned, as a user can choose.
        (
            "infobar_visible_actions",
            "[true,true,true,true,true,true,true,true,true,false,true,true]",
        ),
    ] {
        db::set_setting(&connection, key, value).unwrap();
    }
    let window = build(&app, connection);
    window.present();
    settle();
    let header = descendants(window.upcast_ref())
        .into_iter()
        .find(|widget| widget.has_css_class("layout-right-header"))
        .unwrap();
    let tools = descendants(&header)
        .into_iter()
        .find(|widget| widget.has_css_class("pic-header-tools"))
        .unwrap();
    let tool_count = |tools: &gtk::Widget| {
        let mut count = 0;
        let mut child = tools.first_child();
        while let Some(widget) = child {
            count += 1;
            child = widget.next_sibling();
        }
        count
    };
    let wide_tools = tool_count(&tools);
    // The window's own floor is 360 px: the same as Immersive Mode.
    for width in [1400, 900, 600, 420, 370] {
        for attempt in 0..16 {
            window.set_default_size(width - attempt % 2, 700);
            settle();
            if window.width() <= width + 2 {
                break;
            }
        }
        eprintln!(
            "header-fold requested={width} actual={} min={} tools={}",
            window.width(),
            window.measure(gtk::Orientation::Horizontal, -1).0,
            tool_count(&tools)
        );
        assert!(
            window.width() <= width + 2,
            "normal mode trapped at {} for {width}",
            window.width()
        );
    }
    assert!(
        tool_count(&tools) < wide_tools,
        "header tools move into the menu"
    );
    for attempt in 0..16 {
        window.set_default_size(1400 - attempt % 2, 700);
        settle();
        if tool_count(&tools) == wide_tools {
            break;
        }
    }
    assert_eq!(
        tool_count(&tools),
        wide_tools,
        "header tools return when there is room"
    );
    window.close();
    let _ = std::fs::remove_file(path);
}

/// The toolbar rating filter has no effect on the sidebar rating
/// destinations, so its button must say so there and come back afterwards.
#[test]
#[ignore = "requires a GTK display; run individually"]
fn sidebar_album_counts_ignore_a_rating_saved_by_the_last_session() {
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("io.pic.SidebarAlbumCountsTest")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let path = std::env::temp_dir().join(format!(
        "pic-sidebar-album-counts-{}.db",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let connection = db::open(&path).unwrap();
    connection
        .execute_batch(
            "INSERT INTO photos (id, path, rating) VALUES (1, '/s/a.jpg', 0), (2, '/s/b.jpg', 3);",
        )
        .unwrap();
    let album = db::create_album(&connection, "Trip").unwrap();
    db::add_photos_to_album(&connection, album.id, &[1, 2]).unwrap();
    for (key, value) in [
        (LAST_VIEW_SETTING_KEY, "all"),
        (db::START_ON_HOME_SETTING_KEY, "false"),
        (WINDOW_WIDTH_SETTING_KEY, "1400"),
        (WINDOW_HEIGHT_SETTING_KEY, "900"),
        // Left behind by the last session; startup clears it.
        ("photo-rating-filter", "3"),
    ] {
        db::set_setting(&connection, key, value).unwrap();
    }
    let window = build(&app, connection);
    window.present();
    settle();
    let row = descendants(window.upcast_ref())
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::ListBoxRow>().ok())
        .find(|row| {
            unsafe { row.data::<sidebar::SidebarFilter>("picasa-filter") }.is_some_and(
                |value| unsafe { *value.as_ref() } == sidebar::SidebarFilter::Album(album.id),
            )
        })
        .expect("album row");
    let count = descendants(row.upcast_ref())
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
        .find(|label| label.has_css_class("sidebar-count"))
        .map(|label| label.text().to_string());
    // The sidebar counts whole albums.
    assert_eq!(count.as_deref(), Some("2"));
    window.close();
    settle();
    let _ = std::fs::remove_file(&path);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn toolbar_rating_filter_shows_it_is_off_in_ratings() {
    adw::init().unwrap();
    let app = adw::Application::builder()
        .application_id("io.pic.ToolbarRatingScopeTest")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let path = std::env::temp_dir().join(format!(
        "pic-toolbar-rating-scope-{}.db",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let connection = db::open(&path).unwrap();
    for (key, value) in [
        (LAST_VIEW_SETTING_KEY, "all"),
        (db::START_ON_HOME_SETTING_KEY, "false"),
        (WINDOW_WIDTH_SETTING_KEY, "1400"),
        (WINDOW_HEIGHT_SETTING_KEY, "900"),
    ] {
        db::set_setting(&connection, key, value).unwrap();
    }
    let window = build(&app, connection);
    window.present();
    settle();
    let widgets = descendants(window.upcast_ref());
    let rating_button = widgets
        .iter()
        .filter_map(|widget| widget.downcast_ref::<gtk::MenuButton>())
        .find(|button| {
            button
                .popover()
                .and_then(|popover| popover.child())
                .is_some_and(|child| child.has_css_class("rating-filter-popover-content"))
        })
        .cloned()
        .expect("toolbar rating filter button");
    let rating_choice = |label: &str| {
        descendants(rating_button.popover().unwrap().upcast_ref())
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::CheckButton>().ok())
            .find(|check| check.label().as_deref() == Some(label))
            .unwrap()
    };
    let select_destination = |destination: sidebar::SidebarFilter| {
        let row = widgets
            .iter()
            .filter_map(|widget| widget.downcast_ref::<gtk::ListBoxRow>())
            .find(|row| {
                unsafe { row.data::<sidebar::SidebarFilter>("picasa-filter") }
                    .is_some_and(|value| unsafe { *value.as_ref() } == destination)
            })
            .cloned()
            .expect("sidebar row");
        row.parent()
            .and_downcast::<gtk::ListBox>()
            .unwrap()
            .select_row(Some(&row));
        settle();
    };

    rating_choice("Unrated").set_active(true);
    settle();
    assert!(rating_button.is_sensitive());
    assert_eq!(
        rating_button.tooltip_text().as_deref(),
        Some("Rating filter: Unrated")
    );

    for destination in [
        sidebar::SidebarFilter::Ratings,
        sidebar::SidebarFilter::Rating(4),
    ] {
        select_destination(destination);
        assert!(!rating_button.is_sensitive(), "{destination:?}");
        assert_eq!(
            rating_button.tooltip_text().as_deref(),
            Some("Filter unavailable in Ratings"),
            "{destination:?}"
        );
    }

    select_destination(sidebar::SidebarFilter::All);
    assert!(rating_button.is_sensitive());
    assert_eq!(
        rating_button.tooltip_text().as_deref(),
        Some("Rating filter: Unrated")
    );
    window.close();
    settle();
    let _ = std::fs::remove_file(&path);
}

/// Every toolbar action in the header and the InfoBar has the one geometry
/// of `crate::toolbar_action` in the theme `PIC_TEST_THEME`: a 34 px tall
/// box (34 wide, except the InfoBar Rating, which shows its value), a 16 px
/// glyph, the shared gap to its neighbour and vertical centring in its bar;
/// it takes keyboard focus, a toggle shows it is checked and a menu opens.
/// `scripts/test-toolbar-actions.sh` runs it for every theme; with
/// `PIC_TEST_SCREENSHOT=<dir>` it also saves cropped toolbar images.
#[test]
#[ignore = "requires a GTK display; run individually for each PIC_TEST_THEME"]
fn toolbar_actions_share_one_geometry() {
    adw::init().unwrap();
    // As `main` does at startup, so the screenshot shows PIC's own icons.
    crate::register_bundled_icons();
    gtk::IconTheme::for_display(&gtk::gdk::Display::default().unwrap())
        .add_resource_path("/picrs/icons");
    let theme = std::env::var("PIC_TEST_THEME").unwrap_or_else(|_| "PIC-Default".into());
    let app = adw::Application::builder()
        .application_id("io.pic.ToolbarActionsTest")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let directory =
        std::env::temp_dir().join(format!("pic-toolbar-actions-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let connection = db::open(&directory.join("library.db")).unwrap();
    connection
        .execute_batch(
            "INSERT INTO photos (id, path, rating, width, height) VALUES \
             (1, '/s/a.jpg', 3, 6000, 4000), (2, '/s/b.jpg', 0, 4000, 6000);",
        )
        .unwrap();
    for (key, value) in [
        ("appearance-theme", theme.as_str()),
        (LAST_VIEW_SETTING_KEY, "all"),
        (db::START_ON_HOME_SETTING_KEY, "false"),
        (WINDOW_WIDTH_SETTING_KEY, "1600"),
        (WINDOW_HEIGHT_SETTING_KEY, "900"),
        (SIDEBAR_WIDTH_FRACTION_SETTING_KEY, "0.22"),
        // Every InfoBar action in the bar, as a user can choose.
        (
            "infobar_visible_actions",
            "[true,true,true,true,true,true,true,true,true,false,true,true]",
        ),
    ] {
        db::set_setting(&connection, key, value).unwrap();
    }
    let window = build(&app, connection);
    window.present();
    settle();
    for widget in descendants(window.upcast_ref()) {
        if let Some(grid) = widget.downcast_ref::<gtk::GridView>() {
            if let Some(model) = grid.model() {
                model.select_item(0, true);
            }
        }
    }
    settle();

    let all = descendants(window.upcast_ref());
    let bar = |class: &str| {
        all.iter()
            .find(|widget| widget.has_css_class(class) && widget.is_mapped())
            .unwrap_or_else(|| panic!("{theme}: no mapped .{class}"))
            .clone()
    };
    let header = bar("layout-right-header");
    let infobar = bar("photo-info-bar");
    let screenshot_dir = std::env::var_os("PIC_TEST_SCREENSHOT");
    let shot = |name: &str, bar: &gtk::Widget| {
        let Some(dir) = &screenshot_dir else { return };
        let source = bar
            .ancestor(gtk::Popover::static_type())
            .unwrap_or_else(|| window.clone().upcast());
        let scale = source.scale_factor() as f32;
        let capture = || {
            let paintable = gtk::WidgetPaintable::new(Some(&source));
            let snapshot = gtk::Snapshot::new();
            snapshot.scale(scale, scale);
            paintable.snapshot(&snapshot, source.width() as f64, source.height() as f64);
            snapshot.to_node()
        };
        let node = capture()
            .or_else(|| {
                // A layout transition can invalidate the paintable between GTK frames.
                source.queue_draw();
                settle();
                capture()
            })
            .unwrap_or_else(|| panic!("{theme}: no rendered frame for {name}"));
        let bounds = bar.compute_bounds(&source).unwrap();
        let viewport = gtk::graphene::Rect::new(
            (bounds.x() * scale).floor(),
            (bounds.y() * scale).floor(),
            (bounds.width() * scale).ceil(),
            (bounds.height() * scale).ceil(),
        );
        let texture = source
            .native()
            .unwrap()
            .renderer()
            .unwrap()
            .render_texture(&node, Some(&viewport));
        let path = std::path::Path::new(dir).join(format!("{theme}-{name}.png"));
        texture.save_to_png(&path).unwrap();
    };
    let header_tools = bar("pic-header-tools");
    shot("header", &header_tools);
    shot("infobar", &infobar);
    let icons = gtk::IconTheme::for_display(&gtk::gdk::Display::default().unwrap());
    let assert_symbolic = |name: &str| {
        assert!(icons.has_icon(name), "{theme}: missing icon {name}");
        let paintable = icons.lookup_icon(
            name,
            &[],
            16,
            window.scale_factor(),
            gtk::TextDirection::None,
            gtk::IconLookupFlags::FORCE_SYMBOLIC,
        );
        assert!(paintable.is_symbolic(), "{theme}: {name} must be symbolic");
    };
    let mut checked = 0;
    for (name, bar) in [("header", &header), ("InfoBar", &infobar)] {
        let b = bar.compute_bounds(&window).unwrap();
        let actions: Vec<gtk::Widget> = descendants(bar)
            .into_iter()
            .filter(|widget| {
                widget.has_css_class(crate::toolbar_action::CLASS) && widget.is_mapped()
            })
            .collect();
        assert!(
            actions.len() >= 6,
            "{theme}: only {} {name} actions",
            actions.len()
        );
        for action in &actions {
            let label = action
                .tooltip_text()
                .map(|text| text.to_string())
                .unwrap_or_default();
            let a = action.compute_bounds(&window).unwrap();
            let wide = action.has_css_class("rating-btn");
            assert_eq!(
                a.height(),
                34.0,
                "{theme} {name} '{label}': height {}",
                a.height()
            );
            assert!(
                if wide {
                    a.width() >= 34.0
                } else {
                    a.width() == 34.0
                },
                "{theme} {name} '{label}': width {}",
                a.width()
            );
            // One vertical centre for every action in the bar, whatever the
            // theme's bar height and padding: none is stretched or offset.
            let middle = a.y() + a.height() / 2.0;
            let first = actions[0].compute_bounds(&window).unwrap();
            let first_middle = first.y() + first.height() / 2.0;
            assert!(
                (middle - first_middle).abs() <= 0.5,
                "{theme} {name} '{label}': centre {middle} vs {first_middle}"
            );
            if let Some(image) = descendants(action)
                .into_iter()
                .find(|child| child.is::<gtk::Image>())
            {
                let size = image.measure(gtk::Orientation::Horizontal, -1).1;
                assert_eq!(size, 16, "{theme} {name} '{label}': glyph {size}");
                if let Some(icon) = image.downcast_ref::<gtk::Image>().unwrap().icon_name() {
                    assert_symbolic(&icon);
                }
            }
            let focus = action
                .downcast_ref::<gtk::MenuButton>()
                .and_then(|menu| menu.first_child())
                .unwrap_or_else(|| action.clone());
            assert!(
                focus.is_focusable(),
                "{theme} {name} '{label}': not focusable"
            );
            // The gap to the next toolbar action in the same row.
            let mut next = action.next_sibling();
            while let Some(widget) = next.as_ref().filter(|widget| !widget.is_mapped()) {
                next = widget.next_sibling();
            }
            if let Some(next) =
                next.filter(|widget| widget.has_css_class(crate::toolbar_action::CLASS))
            {
                let n = next.compute_bounds(&window).unwrap();
                let gap = n.x() - a.x() - a.width();
                assert_eq!(
                    gap,
                    crate::toolbar_action::SPACING as f32,
                    "{theme} {name} '{label}': gap {gap}"
                );
            }
            checked += 1;
        }
        eprintln!(
            "{theme} {name}: {} actions, bar {}x{}",
            actions.len(),
            b.width(),
            b.height()
        );
    }

    // A toggle shows its checked state; a menu button opens its menu.
    let find = |tooltip: &str| {
        descendants(&header)
            .into_iter()
            .find(|widget| {
                widget
                    .tooltip_text()
                    .is_some_and(|text| text.starts_with(tooltip))
            })
            .unwrap_or_else(|| panic!("{theme}: no header action '{tooltip}'"))
    };
    let focus_mode = find("Focus mode").downcast::<gtk::ToggleButton>().unwrap();
    focus_mode.set_active(!focus_mode.is_active());
    settle();
    assert_eq!(
        focus_mode.state_flags().contains(gtk::StateFlags::CHECKED),
        focus_mode.is_active(),
        "{theme}: focus mode toggle state"
    );
    focus_mode.set_active(!focus_mode.is_active());
    let rating = find("Filter by rating")
        .downcast::<gtk::MenuButton>()
        .unwrap();
    rating.popup();
    settle();
    assert!(
        rating.popover().unwrap().is_visible(),
        "{theme}: rating filter menu did not open"
    );
    rating.popdown();
    settle();

    let collage = descendants(&infobar)
        .into_iter()
        .find(|widget| widget.tooltip_text().as_deref() == Some("New collage"))
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    let info_compare = descendants(&infobar)
        .into_iter()
        .find(|widget| {
            widget
                .tooltip_text()
                .is_some_and(|text| text == "Compare (Shift+C)")
        })
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    info_compare.emit_clicked();
    settle();
    let compare_bar = bar("compare-bar");
    let compare_control = |prefix: &str| {
        descendants(&compare_bar)
            .into_iter()
            .find(|widget| {
                widget
                    .tooltip_text()
                    .is_some_and(|text| text.starts_with(prefix))
            })
            .unwrap()
    };
    let promote = compare_control("Swap reference photo");
    let sync = compare_control("Sync zoom and pan");
    let done = compare_control("Back to gallery");
    shot("compare-header", &compare_bar);
    let glyph = |widget: &gtk::Widget| {
        descendants(widget)
            .into_iter()
            .find_map(|child| child.downcast::<gtk::Image>().ok())
            .unwrap()
    };
    let pane_header = bar("compare-pane-header");
    let pin = descendants(&pane_header)
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk::ToggleButton>().ok())
        .unwrap();
    let pin_widget = pin.upcast_ref::<gtk::Widget>();
    for button in [&promote, &sync, &done, pin_widget] {
        assert!(button.has_css_class(crate::toolbar_action::CLASS));
        let bounds = button.compute_bounds(&window).unwrap();
        assert_eq!(bounds.height(), 34.0, "{theme}: Compare control height");
        assert!(bounds.width() >= 34.0, "{theme}: Compare control width");
    }
    assert_eq!(
        pin.compute_bounds(&window).unwrap().width(),
        34.0,
        "{theme}: Pin width"
    );
    for button in [&promote, &sync, pin_widget] {
        let icon = glyph(button);
        assert_symbolic(&icon.icon_name().unwrap());
        let glyph_width = icon.measure(gtk::Orientation::Horizontal, -1).1;
        assert_eq!(glyph_width, 16, "{theme}: Compare glyph width");
    }
    {
        let a = promote.compute_bounds(&compare_bar).unwrap();
        let b = sync.compute_bounds(&compare_bar).unwrap();
        assert_eq!(b.x() - a.x() - a.width(), 4.0, "{theme}: Compare gap");
        assert_eq!(a.y(), b.y(), "{theme}: Compare alignment");
        let pin = pin_widget.compute_bounds(&compare_bar).unwrap();
        assert_eq!(a.y(), pin.y(), "{theme}: Compare is one row");
    }
    assert!(!promote.is_sensitive(), "{theme}: Promote starts disabled");
    pin.set_active(true);
    sync.downcast::<gtk::ToggleButton>()
        .unwrap()
        .set_active(true);
    settle();
    assert!(promote.is_sensitive(), "{theme}: pin enables Promote");
    shot("compare-header-active", &compare_bar);
    shot("compare-pin", &pane_header);
    shot("compare-view", &bar("compare-view"));
    eprintln!(
        "{theme}: Compare bar minimum {} px",
        compare_bar.measure(gtk::Orientation::Horizontal, -1).0
    );
    done.downcast::<gtk::Button>().unwrap().emit_clicked();
    settle();
    assert!(!compare_bar.is_mapped(), "{theme}: Done closes Compare");

    let properties = descendants(&infobar)
        .into_iter()
        .find(|widget| widget.has_css_class("properties-toggle"))
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    properties.emit_clicked();
    settle();
    assert!(
        properties.has_css_class("properties-active"),
        "{theme}: Properties opens"
    );

    let more = descendants(&infobar)
        .into_iter()
        .find(|widget| widget.has_css_class("photo-actions-overflow"))
        .unwrap()
        .downcast::<gtk::MenuButton>()
        .unwrap();
    let menu_layout = std::env::var("PIC_TEST_MORE_LAYOUT").unwrap_or_default();
    if menu_layout == "narrow" {
        window.set_default_size(1200, 600);
        settle();
        assert!(window.width() <= 1202, "{theme}: narrow window allocation");
    } else if menu_layout == "maximised" {
        window.maximize();
        settle();
        assert!(
            window.is_maximized(),
            "{theme}: maximised window allocation"
        );
    }
    more.popup();
    settle();
    let popover = more.popover().unwrap();
    let menu = popover.child().unwrap();
    assert!(popover.is_mapped(), "{theme}: More opens");
    assert!(!descendants(&menu)
        .iter()
        .any(|child| child.is::<gtk::CheckButton>()));
    shot("more-menu-overflow", &menu);
    let quick_toggle = menu.last_child().unwrap();
    let quick_label = descendants(&quick_toggle)
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk::Label>().ok())
        .unwrap();
    assert_eq!(quick_label.text(), "Hide toolbar");
    let customise = quick_toggle
        .prev_sibling()
        .and_downcast::<gtk::Button>()
        .unwrap();
    assert!(descendants(&customise.clone().upcast())
        .iter()
        .any(|widget| {
            widget
                .downcast_ref::<gtk::Label>()
                .is_some_and(|label| label.text() == "Customise…")
        }));
    let send_key = |key: &str| {
        assert!(std::process::Command::new("xdotool")
            .args(["key", "--clearmodifiers", key])
            .status()
            .unwrap()
            .success());
        settle();
    };
    if menu_layout == "keyboard" {
        assert!(customise.grab_focus());
        send_key("Return");
    } else {
        customise.emit_clicked();
    }
    settle();
    assert!(
        !popover.is_mapped(),
        "{theme}: More closes before the dialog"
    );
    let dialog = descendants(window.upcast_ref())
        .into_iter()
        .find_map(|widget| {
            widget
                .downcast::<adw::Dialog>()
                .ok()
                .filter(|dialog| dialog.is_mapped())
        })
        .expect("customisation dialog is mapped");
    let hide_buttons = descendants(dialog.upcast_ref())
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::CheckButton>().ok())
        .find(|check| check.label().as_deref() == Some("Hide all toolbar actions"))
        .unwrap();
    if menu_layout == "keyboard" {
        let row = descendants(dialog.upcast_ref())
            .into_iter()
            .find(|widget| widget.has_css_class("toolbar-customise-row") && widget.is_mapped())
            .unwrap()
            .next_sibling()
            .unwrap();
        let first = row.prev_sibling().unwrap();
        let check = descendants(&row)
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk::CheckButton>().ok())
            .unwrap();
        let shown = check.is_active();
        assert!(check.grab_focus());
        send_key("space");
        assert_ne!(check.is_active(), shown, "Space changes action visibility");
        send_key("ctrl+Up");
        assert_eq!(
            row.next_sibling().as_ref(),
            Some(&first),
            "Ctrl+Up reorders the action"
        );
        assert!(check.has_focus());
        send_key("ctrl+Down");
        assert_eq!(
            row.prev_sibling().as_ref(),
            Some(&first),
            "Ctrl+Down restores the order"
        );
        send_key("space");
        assert_eq!(check.is_active(), shown);
    }
    let dialog_icons: Vec<_> = descendants(dialog.upcast_ref())
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Image>().ok()?.icon_name())
        .collect();
    for icon in [
        crate::toolbar_action::icons::ZOOM_IN,
        crate::toolbar_action::icons::COLLAGE,
        crate::toolbar_action::icons::COMPARE,
        crate::toolbar_action::icons::ADD_TO_ALBUM,
        crate::toolbar_action::icons::REFRESH_LIBRARY,
        crate::toolbar_action::icons::LIBRARIES,
    ] {
        assert!(
            dialog_icons.iter().any(|name| name == icon),
            "{theme}: missing toolbar preview for {icon}"
        );
    }
    let dialog_labels: Vec<_> = descendants(dialog.upcast_ref())
        .into_iter()
        .filter_map(|widget| {
            widget
                .downcast::<gtk::Label>()
                .ok()
                .map(|label| label.text())
        })
        .collect();
    for text in ["Show in toolbar", "1:1"] {
        assert!(
            dialog_labels.iter().any(|label| label == text),
            "{theme}: missing {text}"
        );
    }
    shot("customise-toolbar", &dialog.child().unwrap());
    hide_buttons.set_active(true);
    let close = descendants(dialog.upcast_ref())
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
        .find(|button| button.has_css_class("close") && button.is_mapped())
        .expect("the dialog has a native close button");
    close.emit_clicked();
    settle();
    assert!(
        !dialog.is_mapped(),
        "{theme}: the close button closes customisation"
    );
    assert!(
        window.is_mapped(),
        "{theme}: the close button leaves PIC open"
    );

    more.popup();
    settle();
    assert!(
        popover.is_mapped(),
        "{theme}: More reopens with photo actions hidden"
    );
    assert_eq!(quick_label.text(), "Show toolbar");
    if menu_layout == "resize" {
        window.set_default_size(1200, 650);
        settle();
        assert!(window.width() <= 1202, "{theme}: resized window allocation");
        assert!(
            popover.is_mapped(),
            "{theme}: More stays open while resizing"
        );
    }
    let zoom = descendants(&menu)
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk::Scale>().ok())
        .unwrap();
    zoom.set_tooltip_text(Some("Updated zoom help"));
    assert!(
        !zoom.has_tooltip(),
        "{theme}: updated tooltips must stay out of More"
    );
    let action_list = descendants(&menu)
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk::ScrolledWindow>().ok())
        .unwrap();
    let horizontal = action_list.hadjustment();
    // Model the temporary horizontal range GTK can expose while the popup
    // is reallocated around a focused row during a window resize.
    horizontal.set_upper(horizontal.page_size() + 32.0);
    horizontal.set_value(24.0);
    assert_eq!(
        horizontal.value(),
        horizontal.lower(),
        "{theme}: More is vertical-only"
    );
    settle();
    shot("more-menu", &menu);
    assert!(
        zoom.width() > 0 && zoom.width() <= 76,
        "{theme}: More zoom slider width is {}",
        zoom.width()
    );
    let viewport = action_list.child().unwrap();
    let zoom_bounds = zoom.compute_bounds(&viewport).unwrap();
    assert!(
        zoom_bounds.x() >= 0.0 && zoom_bounds.x() + zoom_bounds.width() <= viewport.width() as f32,
        "{theme}: More zoom slider is clipped ({zoom_bounds:?}, viewport width {})",
        viewport.width()
    );
    let rating_value = descendants(&menu)
        .into_iter()
        .find(|widget| widget.has_css_class("rating-value") && widget.is_mapped())
        .unwrap();
    let value_bounds = rating_value.compute_bounds(&viewport).unwrap();
    assert!(
        value_bounds.x() + value_bounds.width() <= viewport.width() as f32,
        "{theme}: More rating value is clipped"
    );
    let rate = descendants(&menu)
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk::MenuButton>().ok())
        .unwrap();
    rate.popup();
    settle();
    assert!(!popover.is_mapped(), "{theme}: Rate closes More");
    let picker = descendants(&more.clone().upcast())
        .into_iter()
        .find_map(|widget| {
            widget
                .downcast::<gtk::Popover>()
                .ok()
                .filter(|picker| picker.is_mapped())
        })
        .expect("rating picker opens on the toolbar anchor");
    assert_eq!(picker.parent().as_ref(), Some(more.upcast_ref()));
    picker.popdown();
    settle();
    more.popup();
    settle();
    let album = descendants(&menu)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::MenuButton>().ok())
        .find(|button| {
            button.icon_name().as_deref() == Some(crate::toolbar_action::icons::ADD_TO_ALBUM)
        })
        .unwrap();
    album.popup();
    settle();
    assert!(!popover.is_mapped(), "{theme}: Add to Album closes More");
    let picker = descendants(&more.clone().upcast())
        .into_iter()
        .find_map(|widget| {
            widget
                .downcast::<gtk::Popover>()
                .ok()
                .filter(|picker| picker.is_mapped())
        })
        .expect("album picker opens on the toolbar anchor");
    assert_eq!(picker.parent().as_ref(), Some(more.upcast_ref()));
    picker.popdown();
    hide_buttons.set_active(false);
    properties.emit_clicked();
    if menu_layout == "maximised" {
        window.unmaximize();
    }
    if !menu_layout.is_empty() {
        window.set_default_size(1600, 900);
    }
    settle();
    assert!(
        zoom.has_tooltip(),
        "{theme}: the zoom tooltip returns to the toolbar"
    );

    let layout = find("Switch to Photo Wall")
        .downcast::<gtk::Button>()
        .unwrap();
    let mut layout_icons = std::collections::HashSet::from([collage.icon_name().unwrap()]);
    for (target, screenshot) in [
        ("Photo Wall", None),
        ("Masonry", Some("layout-masonry")),
        ("Honeycomb", Some("layout-honeycomb")),
        ("Grid", Some("layout-grid")),
    ] {
        let tooltip = format!("Switch to {target}");
        assert_eq!(layout.tooltip_text().as_deref(), Some(tooltip.as_str()));
        let icon = layout.icon_name().unwrap();
        assert_symbolic(&icon);
        assert!(
            layout_icons.insert(icon.clone()),
            "{theme}: duplicate layout icon {icon}"
        );
        if let Some(name) = screenshot {
            shot(name, &header_tools);
        }
        layout.emit_clicked();
        settle();
    }

    let missing = descendants(rating.popover().unwrap().upcast_ref())
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::CheckButton>().ok())
        .find(|button| button.label().as_deref() == Some("Missing"))
        .expect("Missing files filter");
    missing.set_active(true);
    settle();
    assert_eq!(
        rating.icon_name().as_deref(),
        Some("pic-photo-missing-symbolic")
    );
    assert_symbolic("pic-photo-missing-symbolic");
    shot("files-missing", &header_tools);

    eprintln!("{theme}: {checked} toolbar actions checked");
    window.close();
    settle();
    let _ = std::fs::remove_dir_all(&directory);
}
