use super::*;
use std::time::{Duration, Instant};

fn settle() {
    let context = glib::MainContext::default();
    let until = Instant::now() + Duration::from_millis(400);
    while Instant::now() < until {
        while context.pending() {
            context.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn menu_row_visible(menu: &gtk::Box, title: &str) -> Option<bool> {
    let mut child = menu.first_child();
    while let Some(widget) = child {
        if let Some(row) = widget.downcast_ref::<gtk::Box>() {
            let mut item = row.first_child();
            while let Some(item_widget) = item {
                if item_widget
                    .downcast_ref::<gtk::Label>()
                    .is_some_and(|label| label.text() == title)
                {
                    return Some(row.get_visible());
                }
                item = item_widget.next_sibling();
            }
        }
        child = widget.next_sibling();
    }
    None
}

fn move_toolbar_choice(check: &gtk::CheckButton, key: gtk::gdk::Key) {
    let controller = check
        .observe_controllers()
        .iter::<glib::Object>()
        .filter_map(Result::ok)
        .find_map(|controller| controller.downcast::<gtk::EventControllerKey>().ok())
        .expect("toolbar keyboard reorder controller");
    assert!(controller.emit_by_name::<bool>(
        "key-pressed",
        &[&key, &0u32, &gtk::gdk::ModifierType::CONTROL_MASK],
    ));
}

fn wait_for_mapped(widgets: &[gtk::Widget]) {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(2);
    while widgets.iter().any(|widget| !widget.is_mapped()) && Instant::now() < deadline {
        while context.pending() {
            context.iteration(false);
        }
        std::thread::yield_now();
    }
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn compact_toolbar_keeps_actions_usable_and_restores_wide_layout() {
    libadwaita::init().unwrap();
    crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
    let bar = InfoBar::new();
    bar.clear_photo();
    let utilities: Vec<_> = ["Screensaver"]
        .into_iter()
        .map(|title| {
            let button = gtk::Button::from_icon_name("help-about-symbolic");
            button.set_tooltip_text(Some(title));
            bar.append_utility(&button, "Utility");
            button
        })
        .collect();
    let original_parent = bar.favorite.parent().unwrap();
    let clicks = Rc::new(Cell::new(0));
    let clicks_for_import = clicks.clone();
    bar.import_photos
        .connect_clicked(move |_| clicks_for_import.set(clicks_for_import.get() + 1));
    let window = gtk::Window::builder()
        .default_width(1400)
        .default_height(100)
        .child(&bar.root)
        .build();
    window.present();
    settle();
    let overflow = original_parent
        .last_child()
        .and_downcast::<gtk::MenuButton>()
        .unwrap();
    assert!(overflow.is_visible());
    // Secondary controls in default bar order; Draw follows the pinned Edit.
    let moved: Vec<gtk::Widget> = vec![
        bar.draw.clone().upcast(),
        bar.collage.clone().upcast(),
        bar.add_to_album.clone().upcast(),
        bar.one_to_one.clone().upcast(),
        bar.rotate.clone().upcast(),
        bar.export.clone().upcast(),
        bar.import_photos.clone().upcast(),
        bar.more.clone().upcast(),
        bar.print.clone().upcast(),
    ];
    for selected in [false, true] {
        if selected {
            let photo: PhotoObject = glib::Object::new();
            photo.set_filename("A long selected photo filename.jpg");
            photo.set_taken_at("2026-10-06");
            photo.set_camera("Camera with a long descriptive name");
            photo.set_width(6000);
            photo.set_height(4000);
            photo.set_aperture(5.6);
            bar.show_gallery_focus(Some(&photo));
        }
        for width in [960, 700, 600, 1400, 960, 700, 600] {
            // Continue native resize requests while responsive fields release
            // their previous minimum. A permanent size floor cannot pass.
            for attempt in 0..6 {
                window.set_default_size(width - (attempt % 2), 100);
                settle();
                if window.width() <= width + 2 {
                    break;
                }
            }
            eprintln!("TOOLBAR_RESIZE selected={selected} requested={width} actual={} minimum={} content={} actions={}", window.width(), bar.root.measure(gtk::Orientation::Horizontal, -1).0, bar.root.width(), original_parent.measure(gtk::Orientation::Horizontal, -1).0);
            assert!(
                window.width() <= width + 2,
                "selected={selected} requested={width} toolbar trapped at {}, minimum={} content={} actions={}",
                window.width(), bar.root.measure(gtk::Orientation::Horizontal, -1).0, bar.root.width(), original_parent.measure(gtk::Orientation::Horizontal, -1).0
            );
            for button in &utilities {
                assert!(button.is_mapped(), "utility hidden at {width}px");
                assert!(button.is_sensitive());
                assert_eq!(button.parent().as_ref(), Some(bar.utilities.upcast_ref()));
            }
            let visible_count = match bar.root.width() {
                ..=639 => 0,
                640..=759 => 2,
                760..=899 => 4,
                900..=1199 => 6,
                _ => moved.len(),
            };
            assert!(overflow.is_visible());
            assert_eq!(bar.export.is_sensitive(), selected);
            assert_eq!(bar.add_to_album.is_sensitive(), selected);
            assert!(bar.import_photos.is_sensitive());
            if selected && width == 960 {
                assert!(bar.filename.is_visible(), "filename hidden at 960px");
            }
            for (index, control) in moved.iter().enumerate() {
                assert_eq!(
                    control.parent().as_ref() == Some(&original_parent),
                    // Import (index 6) stays in the menu.
                    index != 6 && index < visible_count
                );
            }
            overflow.popup();
            wait_for_mapped(&moved);
            for (index, title) in [
                "Draw",
                "Collage",
                "Add to Album",
                "100%",
                "Rotate",
                "Export",
                "Import",
                "Settings",
                "Print",
            ]
            .iter()
            .enumerate()
            {
                assert_eq!(
                    menu_row_visible(&bar.overflow_actions, title),
                    Some(index == 6 || index >= visible_count),
                    "menu visibility mismatch for {title} at {width}px"
                );
            }
            if visible_count < moved.len()
                || bar.import_photos.parent().as_ref() != Some(&original_parent)
            {
                for control in &moved {
                    assert!(
                        control.is_mapped(),
                        "{} hidden in drawer: control={} row={:?} menu={} active={} mapped={}",
                        control.type_().name(),
                        control.get_visible(),
                        control.parent().map(|p| (p.get_visible(), p.is_mapped())),
                        overflow.popover().unwrap().get_visible(),
                        overflow.is_active(),
                        overflow.popover().unwrap().is_mapped()
                    );
                }
                if selected && width == 600 {
                    // Under Xvfb GTK's autohide can close a menu opened right
                    // after a resize on its own; that is not Rotate's doing.
                    // Make sure the menu is open, then check that Rotate
                    // itself leaves it open.
                    settle();
                    if !overflow.popover().unwrap().is_visible() {
                        overflow.popup();
                        wait_for_mapped(&moved);
                        settle();
                    }
                    assert!(
                        overflow.popover().unwrap().is_visible(),
                        "menu open before Rotate"
                    );
                    bar.rotate.emit_clicked();
                    settle();
                    assert!(
                        overflow.popover().unwrap().is_visible(),
                        "Rotate should leave the action menu open"
                    );
                }
                bar.import_photos.emit_clicked();
                settle();
                assert!(!overflow.popover().unwrap().is_visible());
            } else {
                overflow.popdown();
                bar.import_photos.emit_clicked();
            }
        }
    }
    let menu = overflow.popover().unwrap();
    let hide_buttons = &bar.menu_only_option;
    overflow.popup();
    settle();
    assert!(
        menu.get_visible(),
        "menu must be open before toggling Menu only"
    );
    hide_buttons.set_active(true);
    settle();
    assert!(overflow.is_visible());
    assert!(
        menu.is_visible(),
        "Menu only must apply without closing the menu"
    );
    assert_ne!(bar.utilities.parent().as_ref(), Some(&original_parent));
    assert!(
        utilities[0].is_mapped(),
        "screensaver must remain available in the menu"
    );
    assert_ne!(bar.grid_zoom.parent().as_ref(), Some(&original_parent));
    assert_ne!(bar.favorite.parent().as_ref(), Some(&original_parent));
    assert_ne!(bar.rating.parent().as_ref(), Some(&original_parent));
    assert_ne!(bar.edit.parent().as_ref(), Some(&original_parent));
    assert!(
        bar.details.is_visible(),
        "metadata should use the released toolbar width"
    );
    hide_buttons.set_active(false);
    settle();
    assert!(
        menu.is_visible(),
        "revealing buttons must keep the menu open"
    );
    assert_eq!(bar.utilities.parent().as_ref(), Some(&original_parent));
    assert!(utilities[0].is_mapped());
    assert_eq!(bar.grid_zoom.parent().as_ref(), Some(&original_parent));
    assert_eq!(bar.favorite.parent().as_ref(), Some(&original_parent));
    assert_eq!(bar.rating.parent().as_ref(), Some(&original_parent));
    assert_eq!(bar.edit.parent().as_ref(), Some(&original_parent));
    assert_eq!(
        clicks.get(),
        14,
        "action handler must survive every move exactly once"
    );
    bar.favorite.set_visible(false);
    utilities[0].set_visible(false);
    hide_buttons.set_active(true);
    settle();
    assert_eq!(
        menu_row_visible(&bar.overflow_actions, "Favourites"),
        Some(false)
    );
    assert_eq!(
        menu_row_visible(&bar.overflow_actions, "Screensaver"),
        Some(false)
    );
    hide_buttons.set_active(false);
    settle();
    assert!(!bar.favorite.is_visible());
    assert!(!utilities[0].is_visible());
    bar.favorite.set_visible(true);
    utilities[0].set_visible(true);
    settle();
    assert!(bar.favorite.is_mapped());
    assert!(utilities[0].is_mapped());
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn customise_toolbar_persists_choices_and_restores_defaults() {
    adw::init().unwrap();
    crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
    let connection = Rc::new(RefCell::new(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    connection
        .borrow()
        .execute_batch(crate::db::SCHEMA)
        .unwrap();
    let bar = InfoBar::new_with_settings(Some(connection.clone()));
    let help = gtk::Button::from_icon_name(icons::HELP);
    bar.append_menu_action(&help, "Help");
    help.set_visible(false);
    bar.import_photos.set_visible(false);
    let window = adw::Window::builder()
        .default_width(1600)
        .default_height(600)
        .content(&bar.root)
        .build();
    window.present();
    settle();

    bar.overflow.popup();
    settle();
    assert!(
        std::iter::successors(bar.overflow_actions.first_child(), |row| row.next_sibling())
            .all(|row| !row.get_visible()),
        "the fixture has no overflow actions"
    );
    let overflow_scroll = bar
        .overflow_actions
        .ancestor(gtk::ScrolledWindow::static_type())
        .unwrap();
    assert!(
        !overflow_scroll.is_mapped(),
        "an empty overflow list takes no space"
    );
    let quick_toggle = bar
        .overflow_popover
        .child()
        .unwrap()
        .last_child()
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    let customise = quick_toggle
        .prev_sibling()
        .and_downcast::<gtk::Button>()
        .expect("Customise toolbar above the quick action");
    let toolbar = bar.grid_zoom.parent().unwrap();
    assert!(quick_toggle.activate());
    settle();
    assert!(bar.menu_only_option.is_active());
    assert_ne!(bar.grid_zoom.parent().as_ref(), Some(&toolbar));
    assert!(bar.overflow_popover.is_mapped());
    assert!(
        overflow_scroll.is_mapped(),
        "overflow actions show when moved into More"
    );
    assert!(quick_toggle.activate());
    settle();
    assert!(!bar.menu_only_option.is_active());
    assert_eq!(bar.grid_zoom.parent().as_ref(), Some(&toolbar));
    assert!(
        !overflow_scroll.is_mapped(),
        "the empty list collapses while More is open"
    );
    assert!(customise.grab_focus());
    assert!(customise.activate());
    settle();
    assert!(bar.customise_dialog.is_mapped());
    assert!(!bar.overflow_popover.is_mapped());
    {
        let rows = bar.toolbar_order.rows.borrow();
        assert!(rows[1].check.grab_focus());
        assert!(rows[1].check.activate());
        assert!(rows[ACTION_COUNT].check.grab_focus());
        assert!(rows[ACTION_COUNT].check.activate());
        move_toolbar_choice(&rows[ACTION_COUNT].check, gtk::gdk::Key::Up);
        assert!(rows[ACTION_COUNT].check.has_focus());
        assert_ne!(bar.toolbar_order.indices().last(), Some(&ACTION_COUNT));

        let drop = rows[0]
            .row
            .observe_controllers()
            .iter::<glib::Object>()
            .filter_map(Result::ok)
            .find_map(|controller| controller.downcast::<gtk::DropTarget>().ok())
            .unwrap();
        let source = glib::BoxedValue((ACTION_COUNT as u32).to_value());
        assert!(drop.emit_by_name::<bool>("drop", &[&source, &0.0f64, &0.0f64]));
        assert_eq!(bar.toolbar_order.indices().first(), Some(&ACTION_COUNT));
    }
    bar.menu_only_option.set_active(true);
    bar.customise_dialog.close();
    settle();
    assert!(bar.menu_only_option.is_active());
    let saved = InfoBar::new_with_settings(Some(connection.clone()));
    saved.append_menu_action(&gtk::Button::from_icon_name(icons::HELP), "Help");
    {
        let rows = saved.toolbar_order.rows.borrow();
        assert!(!rows[1].check.is_active());
        assert!(rows[ACTION_COUNT].check.is_active());
    }
    assert_eq!(saved.toolbar_order.indices(), bar.toolbar_order.indices());
    assert_ne!(saved.toolbar_order.indices().last(), Some(&ACTION_COUNT));

    bar.overflow.popup();
    settle();
    customise.emit_clicked();
    settle();
    let view = bar.customise_dialog.child().unwrap();
    let find_button = |label: &str| {
        let mut widgets = vec![view.clone()];
        while let Some(widget) = widgets.pop() {
            if let Some(button) = widget.downcast_ref::<gtk::Button>() {
                if button.label().as_deref() == Some(label) {
                    return button.clone();
                }
            }
            widgets.extend(std::iter::successors(widget.first_child(), |child| {
                child.next_sibling()
            }));
        }
        panic!("missing {label} button");
    };
    find_button("Restore defaults").emit_clicked();
    assert!(!bar.menu_only_option.is_active());
    assert_eq!(bar.toolbar_order.indices().last(), Some(&ACTION_COUNT));
    let rows = bar.toolbar_order.rows.borrow();
    assert!(rows[1].check.is_active());
    assert!(!rows[ACTION_COUNT].check.is_active());
    drop(rows);
    let done = find_button("Done");
    assert!(done.grab_focus());
    assert!(done.activate());
    settle();
    assert!(!bar.customise_dialog.is_mapped());
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn adaptive_metadata_fills_space_without_constraining_resize() {
    libadwaita::init().unwrap();
    crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
    let display = gtk::gdk::Display::default().unwrap();
    let theme = gtk::CssProvider::new();
    theme.load_from_string(&format!(
        "{}\n{}",
        include_str!("../themes/iDark/theme.css"),
        include_str!("../themes/standard/theme.css")
    ));
    gtk::style_context_add_provider_for_display(
        &display,
        &theme,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let bar = InfoBar::new();
    let photo: PhotoObject = glib::Object::new();
    photo.set_filename("A long filename that should use the remaining metadata space.jpg");
    photo.set_taken_at("2026-10-14");
    photo.set_camera("Camera with a long descriptive name");
    photo.set_width(6000);
    photo.set_height(4000);
    photo.set_aperture(5.6);
    photo.set_iso(800);
    photo.set_shutter_speed(0.004);
    photo.set_focal_length(85.0);
    bar.show_gallery_focus(Some(&photo));
    let window = gtk::Window::builder()
        .default_width(1920)
        .default_height(100)
        .child(&bar.root)
        .build();
    window.present();
    settle();
    let actions = bar.grid_zoom.parent().unwrap();
    for scheme in [
        libadwaita::ColorScheme::ForceLight,
        libadwaita::ColorScheme::ForceDark,
    ] {
        libadwaita::StyleManager::default().set_color_scheme(scheme);
        window.maximize();
        settle();
        window.unmaximize();
        settle();
        for width in [1920, 1600, 1400, 1200, 1000, 800, 700, 600, 1920, 600] {
            for attempt in 0..6 {
                window.set_default_size(width - attempt % 2, 100);
                settle();
                if window.width() <= width + 2 {
                    break;
                }
            }
            assert!(
                window.width() <= width + 2,
                "resize trapped at {} for {width}",
                window.width()
            );
            let action_bounds = actions.compute_bounds(&bar.root).unwrap();
            assert!(action_bounds.x() >= 0.0);
            assert!(action_bounds.x() + action_bounds.width() <= bar.root.width() as f32 + 1.0);
            // Metadata must pack beside the filename, not be pushed against
            // the right-hand photo actions when there is surplus space.
            if bar.details.get_visible() && bar.filename.parent().unwrap().get_visible() {
                let filename_box = bar.filename.parent().unwrap();
                let name_bounds = filename_box.compute_bounds(&bar.root).unwrap();
                let mut metric = bar.details.first_child();
                while let Some(child) = metric {
                    if child.get_visible() {
                        let bounds = child.compute_bounds(&bar.root).unwrap();
                        let gap = bounds.x() - name_bounds.x() - name_bounds.width();
                        assert!(
                            (0.0..=24.0).contains(&gap),
                            "metadata not left-packed: gap {gap} at {width}"
                        );
                        break;
                    }
                    metric = child.next_sibling();
                }
            }
            let mut child = bar.details.first_child();
            let mut previous_right = -1.0;
            let mut previous_y = None;
            let mut exposure_count = 0;
            while let Some(metric) = child {
                let title = metric
                    .first_child()
                    .unwrap()
                    .downcast::<gtk::Label>()
                    .unwrap()
                    .text();
                let value = metric
                    .last_child()
                    .unwrap()
                    .downcast::<gtk::Label>()
                    .unwrap();
                if metric.get_visible() {
                    let bounds = metric.compute_bounds(&bar.root).unwrap();
                    assert!(bounds.x() >= previous_right, "metadata overlap at {width}");
                    assert!(bounds.x() + bounds.width() <= action_bounds.x());
                    if let Some(y) = previous_y {
                        assert_eq!(bounds.y(), y);
                    }
                    previous_y = Some(bounds.y());
                    previous_right = bounds.x() + bounds.width();
                    if let Some(expected) = match title.as_str() {
                        "Aperture" => Some("f/5.6"),
                        "ISO" => Some("800"),
                        "Shutter Speed" => Some("1/250 s"),
                        "Focal Length" => Some("85 mm"),
                        _ => None,
                    } {
                        assert_eq!(value.text().as_str(), expected);
                        exposure_count += 1;
                    }
                }
                child = metric.next_sibling();
            }
            if width >= 1600 {
                assert_eq!(exposure_count, 4);
            }
            if width >= 800 {
                assert!(
                    bar.preview.is_visible(),
                    "photo preview hidden at {width}px"
                );
            }
            if width == 600 {
                assert!(exposure_count < 4);
            }
            if width >= 600 {
                assert!(bar.filename.is_visible());
                assert!(bar.details.is_visible(), "Taken must survive at {width}");
            }
        }
    }
    photo.set_iso(0);
    photo.set_shutter_speed(0.0);
    photo.set_focal_length(0.0);
    photo.set_aperture(0.0);
    bar.photo_updated(&photo);
    window.set_default_size(1920, 100);
    settle();
    let mut child = bar.details.first_child();
    while let Some(metric) = child {
        let title = metric
            .first_child()
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap()
            .text();
        if ["Aperture", "ISO", "Shutter Speed", "Focal Length"].contains(&title.as_str()) {
            assert!(!metric.get_visible(), "missing EXIF must stay hidden");
        }
        child = metric.next_sibling();
    }
    window.close();
    gtk::style_context_remove_provider_for_display(&display, &theme);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn chosen_buttons_move_into_the_menu_from_the_right() {
    libadwaita::init().unwrap();
    crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
    let path = std::env::temp_dir().join(format!("pic-infobar-squeeze-{}.db", std::process::id()));
    let connection = crate::db::open(&path).unwrap();
    // The user pinned every button except Import through "Show in InfoBar".
    crate::db::set_setting(
        &connection,
        "infobar_visible_actions",
        "[true,true,true,true,true,true,true,true,true,false,true,true]",
    )
    .unwrap();
    let bar = InfoBar::new_with_settings(Some(Rc::new(RefCell::new(connection))));
    let photo: PhotoObject = glib::Object::new();
    photo.set_id(1);
    photo.set_filename("photo.jpg");
    bar.show_gallery_focus(Some(&photo));
    let window = gtk::Window::builder()
        .default_width(1600)
        .default_height(360)
        .child(&bar.root)
        .build();
    window.present();
    settle();
    let actions: gtk::Widget = bar.actions.clone().upcast();
    let in_toolbar = |control: &gtk::Widget| control.parent().as_ref() == Some(&actions);
    let print: gtk::Widget = bar.print.clone().upcast();
    let favorite: gtk::Widget = bar.favorite.clone().upcast();
    let zoom: gtk::Widget = bar.grid_zoom.clone().upcast();
    let properties: gtk::Widget = bar.properties_button.clone().upcast();
    // The pinned photo buttons, left to right (Import is not pinned).
    let pinned: Vec<gtk::Widget> = vec![
        bar.grid_zoom.clone().upcast(),
        bar.favorite.clone().upcast(),
        bar.rating.clone().upcast(),
        bar.edit.clone().upcast(),
        bar.collage.clone().upcast(),
        bar.add_to_album.clone().upcast(),
        bar.rotate.clone().upcast(),
        bar.export.clone().upcast(),
        bar.more.clone().upcast(),
        bar.print.clone().upcast(),
    ];
    assert!(
        in_toolbar(&print) && in_toolbar(&favorite),
        "chosen buttons start in the toolbar"
    );

    for width in [1200, 900, 700, 520, 420] {
        for attempt in 0..12 {
            window.set_default_size(width - attempt % 2, 360);
            settle();
            if window.width() <= width + 2 {
                break;
            }
        }
        eprintln!(
            "squeeze requested={width} actual={} print={} favourite={} size={}",
            window.width(),
            in_toolbar(&print),
            in_toolbar(&favorite),
            in_toolbar(&zoom)
        );
        assert!(
            window.width() <= width + 2,
            "chosen buttons trapped the window at {} for {width}",
            window.width()
        );
        // Buttons leave from the right: what stays is a run from the left.
        let kept = pinned
            .iter()
            .take_while(|control| in_toolbar(control))
            .count();
        assert!(
            pinned[kept..].iter().all(|control| !in_toolbar(control)),
            "a button left the bar before one to its right at {width}"
        );
        // Properties sits right of the photo buttons, so it goes first.
        assert!(in_toolbar(&properties) || !in_toolbar(&print));
        assert!(bar.overflow.is_mapped(), "the menu button stays at {width}");
    }
    assert!(
        !in_toolbar(&print),
        "Print goes into the menu on a narrow window"
    );
    assert!(bar.overflow.is_mapped(), "the menu button stays reachable");

    bar.overflow.popup();
    settle();
    assert!(bar.overflow_popover.is_mapped(), "More opens at 420 px");
    bar.menu_only_option.set_active(true);
    settle();
    assert!(
        bar.overflow_popover.is_mapped(),
        "More stays open when the toolbar is hidden"
    );
    let scroll = bar
        .overflow_actions
        .ancestor(gtk::ScrolledWindow::static_type())
        .unwrap()
        .downcast::<gtk::ScrolledWindow>()
        .unwrap();
    let adjustment = scroll.vadjustment();
    assert!(
        adjustment.upper() > adjustment.page_size(),
        "the action list scrolls"
    );
    assert!(
        adjustment.page_size() > 0.0
            && adjustment.page_size() <= f64::from(scroll.max_content_height())
    );
    let customise = bar
        .overflow_popover
        .child()
        .unwrap()
        .last_child()
        .unwrap()
        .prev_sibling()
        .and_downcast::<gtk::Button>()
        .unwrap();
    assert!(customise.grab_focus());
    assert!(customise.activate());
    settle();
    assert!(
        bar.customise_dialog.is_mapped(),
        "customisation opens at 420 px"
    );
    assert!(!bar.overflow_popover.is_mapped());
    bar.customise_dialog.close();
    bar.menu_only_option.set_active(false);
    settle();

    for attempt in 0..12 {
        window.set_default_size(1600 - attempt % 2, 360);
        settle();
        if in_toolbar(&print) {
            break;
        }
    }
    assert!(
        in_toolbar(&print) && in_toolbar(&favorite),
        "buttons return when there is room"
    );
    window.close();
    let _ = std::fs::remove_file(path);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn show_in_infobar_moves_a_button_along_the_bar() {
    libadwaita::init().unwrap();
    crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
    let bar = InfoBar::new();
    let window = gtk::Window::builder()
        .title("PIC InfoBar order regression")
        .default_width(1600)
        .default_height(100)
        .child(&bar.root)
        .build();
    window.present();
    settle();

    let position_in_bar = |widget: &gtk::Widget| {
        let mut child = bar.actions.first_child();
        let mut position = 0;
        while let Some(current) = child {
            if &current == widget {
                return Some(position);
            }
            position += 1;
            child = current.next_sibling();
        }
        None
    };
    let favorite: gtk::Widget = bar.favorite.clone().upcast();
    let rating: gtk::Widget = bar.rating.clone().upcast();
    assert!(position_in_bar(&favorite).unwrap() < position_in_bar(&rating).unwrap());

    let (check, favourites_row, rate_row) = {
        let rows = bar.toolbar_order.rows.borrow();
        (
            rows[1].check.clone(),
            rows[1].row.clone(),
            rows[2].row.clone(),
        )
    };
    move_toolbar_choice(&check, gtk::gdk::Key::Down);
    settle();

    assert!(
        position_in_bar(&rating).unwrap() < position_in_bar(&favorite).unwrap(),
        "Ctrl+Down should put Favourites after Rate in the bar"
    );
    assert_eq!(
        favourites_row.prev_sibling().as_ref(),
        Some(rate_row.upcast_ref()),
        "the list shows the new order"
    );

    bar.overflow.popup();
    settle();
    assert!(bar.overflow_popover.is_mapped(), "More opens");
    bar.menu_only_option.set_active(true);
    settle();
    assert!(
        bar.overflow_popover.is_mapped(),
        "hiding buttons keeps More open"
    );
    let drawer = favorite.parent().unwrap().parent().unwrap();
    let rows: Vec<_> =
        std::iter::successors(drawer.first_child(), |row| row.next_sibling()).collect();
    let rank = |button: &gtk::Widget| {
        rows.iter()
            .position(|row| Some(row) == button.parent().as_ref())
            .unwrap()
    };
    assert!(
        rank(&rating) < rank(&favorite),
        "More follows the saved action order"
    );
    assert!(bar.grid_zoom.width() <= 96, "zoom stays compact in More");
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn bar_actions_start_in_the_bar_and_anchor_their_popovers() {
    libadwaita::init().unwrap();
    crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
    let bar = InfoBar::new();
    bar.clear_photo();
    let libraries = gtk::Button::from_icon_name("x-office-address-book-symbolic");
    bar.append_bar_action(&libraries, "Libraries");
    let help = gtk::Button::from_icon_name("help-about-symbolic");
    bar.append_menu_action(&help, "Help");
    let window = gtk::Window::builder()
        .default_width(1600)
        .default_height(100)
        .child(&bar.root)
        .build();
    window.present();
    wait_for_mapped(&[libraries.clone().upcast()]);
    settle();
    // A bar action with no saved choice sits in the bar and anchors to itself.
    assert_eq!(libraries.parent().as_ref(), Some(bar.actions.upcast_ref()));
    assert_eq!(
        bar.action_anchor(&libraries),
        libraries.clone().upcast::<gtk::Widget>()
    );
    // A menu action stays in the drawer and anchors to the drawer button.
    assert_ne!(help.parent().as_ref(), Some(bar.actions.upcast_ref()));
    assert_eq!(
        bar.action_anchor(&help),
        bar.overflow.clone().upcast::<gtk::Widget>()
    );
    window.close();
}
