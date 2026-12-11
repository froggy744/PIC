//! Rendered theme baseline: builds the real window in one theme and saves
//! renders of Library home, Albums, the grid, the viewer, the editor and
//! Settings, plus a text record of the activation state. Run on two
//! revisions and compare the folders to prove a theme change keeps every
//! theme's appearance. `scripts/test-theme-baseline.sh` runs it for every
//! shipped theme in three configurations (see there).
//!
//! Environment: `PIC_TEST_THEME` (theme to check), `PIC_TEST_START_THEME`
//! (theme saved at startup; when it differs the check switches to
//! `PIC_TEST_THEME` in Settings > Themes, as a user does),
//! `PIC_TEST_CORNERS` (`rounded`, `balanced`, `square`),
//! `PIC_TEST_DECORATION` (`gtk-decoration-layout`), `PIC_TEST_BASELINE`
//! (output folder), `PIC_TEST_LABEL` (file name prefix).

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

fn settle_long() {
    for _ in 0..4 {
        settle();
    }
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

fn save_render(widget: &gtk::Widget, path: &std::path::Path) {
    // Xvfb parks the pointer mid-screen; whatever lies under it would be
    // hovered in one run and not the next.
    for child in descendants(widget) {
        child.unset_state_flags(gtk::StateFlags::PRELIGHT);
    }
    settle();
    let scale = widget.scale_factor() as f32;
    let capture = || {
        let paintable = gtk::WidgetPaintable::new(Some(widget));
        let snapshot = gtk::Snapshot::new();
        snapshot.scale(scale, scale);
        paintable.snapshot(&snapshot, widget.width() as f64, widget.height() as f64);
        snapshot.to_node()
    };
    let node = capture()
        .or_else(|| {
            widget.queue_draw();
            settle();
            capture()
        })
        .unwrap_or_else(|| panic!("no rendered frame for {}", path.display()));
    let viewport = gtk::graphene::Rect::new(
        0.0,
        0.0,
        widget.width() as f32 * scale,
        widget.height() as f32 * scale,
    );
    let texture = widget
        .native()
        .unwrap()
        .renderer()
        .unwrap()
        .render_texture(&node, Some(&viewport));
    texture.save_to_png(path).unwrap();
}

/// Activates the mapped sidebar row whose label reads `text`.
fn open_sidebar_row(root: &gtk::Widget, text: &str) {
    let row = descendants(root)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::ListBoxRow>().ok())
        .find(|row| {
            row.is_mapped()
                && descendants(row.upcast_ref()).iter().any(|child| {
                    child
                        .downcast_ref::<gtk::Label>()
                        .is_some_and(|label| label.label() == text)
                })
        })
        .unwrap_or_else(|| panic!("no sidebar row '{text}'"));
    row.activate();
    settle_long();
}

/// Clicks a sidebar section heading title (ALBUMS opens the Albums page).
fn press_heading(root: &gtk::Widget, text: &str) {
    let label = descendants(root)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
        .find(|label| {
            label.is_mapped()
                && label.has_css_class("sidebar-section-heading-title")
                && label.label() == text
        })
        .unwrap_or_else(|| panic!("no sidebar heading '{text}'"));
    let controllers = label.observe_controllers();
    let click = (0..controllers.n_items())
        .find_map(|index| controllers.item(index).and_downcast::<gtk::GestureClick>())
        .unwrap_or_else(|| panic!("heading '{text}' has no click"));
    click.emit_by_name::<()>("pressed", &[&1_i32, &4.0_f64, &4.0_f64]);
    settle_long();
}

fn photo_grid(root: &gtk::Widget) -> gtk::GridView {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let grid = descendants(root)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::GridView>().ok())
            .find(|grid| grid.is_mapped() && grid.model().is_some_and(|model| model.n_items() > 0));
        if let Some(grid) = grid {
            return grid;
        }
        assert!(Instant::now() < deadline, "All Photos grid did not load");
        settle();
    }
}

fn button_with_tooltip(root: &gtk::Widget, tooltip: &str) -> gtk::Button {
    descendants(root)
        .into_iter()
        .find(|widget| {
            widget.is::<gtk::Button>()
                && widget.is_drawable()
                && widget.tooltip_text().as_deref() == Some(tooltip)
        })
        .and_downcast::<gtk::Button>()
        .unwrap_or_else(|| panic!("no button '{tooltip}'"))
}

fn settings_window(main: &adw::ApplicationWindow) -> gtk::Window {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|window| window.downcast::<gtk::Window>().ok())
        .find(|window| window != main.upcast_ref::<gtk::Window>() && window.is_visible())
        .expect("Settings window did not open")
}

/// Theme picker order as shown: section headings and theme ids.
fn picker_order(settings: &gtk::Window) -> Vec<String> {
    let mut order = Vec::new();
    for widget in descendants(settings.upcast_ref()) {
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            if label.has_css_class("settings-section-title")
                && label
                    .next_sibling()
                    .is_some_and(|next| next.is::<gtk::FlowBox>())
            {
                order.push(format!("# {}", label.label()));
            }
        }
        if let Some(check) = widget.downcast_ref::<gtk::CheckButton>() {
            if check.ancestor(gtk::FlowBox::static_type()).is_some() {
                if let Some(id) = check.tooltip_text() {
                    order.push(format!("{id}{}", if check.is_active() { " *" } else { "" }));
                }
            }
        }
    }
    order
}

/// What the theme activation decided, as far as the window shows it.
fn activation_state(window: &adw::ApplicationWindow) -> Vec<String> {
    let root = window.clone().upcast::<gtk::Widget>();
    let manager = adw::StyleManager::default();
    let all = descendants(&root);
    let mapped_with = |class: &str| {
        all.iter()
            .filter(|widget| widget.has_css_class(class) && widget.is_mapped())
            .count()
    };
    let mut state = vec![
        format!("color-scheme {:?}", manager.color_scheme()),
        format!("dark {}", manager.is_dark()),
        format!("window classes {:?}", window.css_classes()),
        format!(
            "appearance icon {:?}",
            all.iter()
                .filter_map(|widget| widget.downcast_ref::<gtk::Button>())
                .find(|button| button.tooltip_text().as_deref() == Some("Appearance"))
                .and_then(|button| {
                    button.icon_name().or_else(|| {
                        descendants(button.upcast_ref())
                            .into_iter()
                            .find_map(|child| child.downcast::<gtk::Image>().ok()?.icon_name())
                    })
                })
        ),
        format!("scrapbook-only mapped {}", mapped_with("scrapbook-only")),
        format!(
            "scrapbook-standard-only mapped {}",
            mapped_with("scrapbook-standard-only")
        ),
    ];
    for widget in &all {
        if let Some(controls) = widget.downcast_ref::<gtk::WindowControls>() {
            if controls.is_mapped() && !controls.is_empty() {
                let mut header = String::new();
                let mut ancestor = controls.parent();
                while let Some(widget) = ancestor {
                    if let Some(class) = widget
                        .css_classes()
                        .iter()
                        .find(|class| class.starts_with("layout-") && class.ends_with("header"))
                    {
                        header = class.to_string();
                        break;
                    }
                    ancestor = widget.parent();
                }
                state.push(format!("window controls {:?} in {header}", controls.side()));
            }
        }
    }
    state
}

#[test]
#[ignore = "requires a GTK display; run through scripts/test-theme-baseline.sh"]
fn theme_appearance_baseline() {
    adw::init().unwrap();
    crate::register_bundled_icons();
    gtk::IconTheme::for_display(&gtk::gdk::Display::default().unwrap())
        .add_resource_path("/picrs/icons");
    let theme = std::env::var("PIC_TEST_THEME").unwrap_or_else(|_| "PIC-Default".into());
    let start_theme = std::env::var("PIC_TEST_START_THEME").unwrap_or_else(|_| theme.clone());
    let corners = std::env::var("PIC_TEST_CORNERS").unwrap_or_else(|_| "balanced".into());
    let out = std::path::PathBuf::from(
        std::env::var("PIC_TEST_BASELINE").expect("PIC_TEST_BASELINE output folder"),
    );
    let label = std::env::var("PIC_TEST_LABEL").unwrap_or_else(|_| "startup".into());
    std::fs::create_dir_all(&out).unwrap();
    let gtk_settings = gtk::Settings::default().unwrap();
    // Repeatable frames: no caret blink, no transitions mid-capture, and
    // scrollbars that do not fade in and out.
    gtk_settings.set_gtk_cursor_blink(false);
    gtk_settings.set_gtk_enable_animations(false);
    gtk_settings.set_gtk_overlay_scrolling(false);
    if let Ok(layout) = std::env::var("PIC_TEST_DECORATION") {
        gtk_settings.set_gtk_decoration_layout(Some(&layout));
    }

    let app = adw::Application::builder()
        .application_id("io.pic.ThemeBaselineTest")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    // A fixed path per theme and configuration, so renders that show it
    // match between runs.
    let directory = std::env::temp_dir().join(format!("pic-theme-baseline-{theme}-{label}"));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    let mut connection = db::open(&directory.join("library.db")).unwrap();
    for (key, value) in [
        ("appearance-theme", start_theme.as_str()),
        (crate::db::CORNER_STYLE_SETTING_KEY, corners.as_str()),
        (LAST_VIEW_SETTING_KEY, "library"),
        ("compact-sidebar-enabled", "false"),
        ("photo_layout.all", "grid"),
        (WINDOW_WIDTH_SETTING_KEY, "1600"),
        (WINDOW_HEIGHT_SETTING_KEY, "900"),
        (SIDEBAR_WIDTH_FRACTION_SETTING_KEY, "0.22"),
    ] {
        db::set_setting(&connection, key, value).unwrap();
    }
    connection
        .execute(
            "INSERT INTO folders(id,path,name) VALUES (1,?1,'Baseline')",
            [directory.to_str().unwrap()],
        )
        .unwrap();
    let transaction = connection.transaction().unwrap();
    for id in 1..=8_i64 {
        let photo_path = directory.join(format!("photo-{id}.jpg"));
        let hue = id as f32 / 8.0;
        image::RgbImage::from_fn(640, 427, |x, y| {
            let fx = x as f32 / 640.0;
            let fy = y as f32 / 427.0;
            image::Rgb([
                (255.0 * ((hue + fx * 0.3) % 1.0)) as u8,
                (255.0 * (0.3 + 0.6 * fy)) as u8,
                (255.0 * (1.0 - hue * fx)) as u8,
            ])
        })
        .save(&photo_path)
        .unwrap();
        transaction
            .execute(
                "INSERT INTO photos(id,path,folder_id,width,height,added_at) \
                 VALUES (?1,?2,1,640,427,?3)",
                rusqlite::params![id, photo_path.to_string_lossy(), 1_700_000_000_i64 + id],
            )
            .unwrap();
    }
    transaction
        .execute(
            "INSERT INTO albums(id,name) VALUES (1,'Baseline album')",
            [],
        )
        .unwrap();
    transaction
        .execute(
            "INSERT INTO album_photos(album_id,photo_id) SELECT 1, id FROM photos",
            [],
        )
        .unwrap();
    transaction.commit().unwrap();

    let window = build(&app, connection);
    window.present();
    settle_long();
    let root = window.clone().upcast::<gtk::Widget>();
    let shot = |name: &str, widget: &gtk::Widget| {
        save_render(widget, &out.join(format!("{theme}--{label}--{name}.png")));
    };

    let open_settings = || {
        // Settings > Themes, from the header's appearance button (it may sit
        // in an overflow menu, so it need not be drawable).
        descendants(&root)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
            .find(|button| button.tooltip_text().as_deref() == Some("Appearance"))
            .expect("no Appearance button")
            .emit_clicked();
        settle_long();
        settings_window(&window)
    };
    let mut record = Vec::new();
    if start_theme != theme {
        record.push(format!("before switch: {:?}", activation_state(&window)));
        let settings = open_settings();
        let check = descendants(settings.upcast_ref())
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::CheckButton>().ok())
            .find(|check| check.tooltip_text().as_deref() == Some(theme.as_str()))
            .unwrap_or_else(|| panic!("no picker tile for {theme}"));
        check.set_active(true);
        settle_long();
        shot("settings", settings.upcast_ref());
        settings.close();
        settle_long();
    }
    record.extend(activation_state(&window));

    shot("home", &root);
    press_heading(&root, "ALBUMS");
    shot("albums", &root);
    open_sidebar_row(&root, "All Photos");
    let grid = photo_grid(&root);
    grid.model().unwrap().select_item(2, true);
    settle_long();
    shot("grid", &root);
    grid.emit_by_name::<()>("activate", &[&2_u32]);
    settle_long();
    shot("viewer", &root);
    button_with_tooltip(&root, "Open or close photo editor").emit_clicked();
    settle_long();
    settle_long();
    shot("editor", &root);
    button_with_tooltip(&root, "Open or close photo editor").emit_clicked();
    settle_long();

    if start_theme == theme {
        let settings = open_settings();
        shot("settings", settings.upcast_ref());
        let order = picker_order(&settings);
        std::fs::write(
            out.join(format!("{theme}--{label}--picker.txt")),
            order.join("\n") + "\n",
        )
        .unwrap();
        settings.close();
        settle_long();
    }
    std::fs::write(
        out.join(format!("{theme}--{label}--state.txt")),
        record.join("\n") + "\n",
    )
    .unwrap();
    window.close();
    settle();
}
