use super::*;

// Immersive Mode owns the left navigation for the whole session. These
// tests cover the state ownership: entering the mode must hide every piece
// of left navigation (the 44px compact rail included) without touching the
// saved Compact UI preference, and leaving it must restore the exact
// configuration that was active before.
//
// Like the other display tests of the window they need a GTK display and
// must be started one per process, because GTK can only be initialized on
// the thread that owns the display:
//
//   xvfb-run -a env GSK_RENDERER=cairo cargo test --locked -- \
//       --test-threads=1 --exact window::immersive_window_tests::<name> --ignored

const COMPACT_SIDEBAR_MODE_SETTING: &str = "compact-sidebar-enabled";

fn settle() {
    let context = glib::MainContext::default();
    let until = Instant::now() + Duration::from_millis(700);
    while Instant::now() < until {
        while context.pending() {
            context.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(5));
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

fn main_split(widget: &gtk::Widget) -> Option<adw::OverlaySplitView> {
    descendants(widget)
        .into_iter()
        .find_map(|widget| widget.downcast::<adw::OverlaySplitView>().ok())
}

fn compact_dock(widget: &gtk::Widget) -> Option<gtk::Widget> {
    descendants(widget)
        .into_iter()
        .find(|widget| widget.has_css_class("compact-sidebar-dock"))
}

fn immersive_window(compact: bool, layout: &str) -> (adw::ApplicationWindow, std::path::PathBuf) {
    // GTK can only be initialized once per process, and the test harness
    // runs every test on its own thread.
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        adw::init().unwrap();
    });
    // Every window needs its own application id: an application can only
    // export its bus name once per process.
    static SEQUENCE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let app = adw::Application::builder()
        .application_id(format!("io.pic.ImmersiveSidebarTest{sequence}"))
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let directory = std::env::temp_dir().join(format!(
        "pic-immersive-test-{}-{compact}-{sequence}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("library.db");
    let connection = db::open(&path).unwrap();
    for (key, value) in [
        (LAST_VIEW_SETTING_KEY, "all"),
        (db::START_ON_HOME_SETTING_KEY, "false"),
        (
            COMPACT_SIDEBAR_MODE_SETTING,
            if compact { "true" } else { "false" },
        ),
        ("photo_layout.all", layout),
        (WINDOW_WIDTH_SETTING_KEY, "1400"),
        (WINDOW_HEIGHT_SETTING_KEY, "900"),
    ] {
        db::set_setting(&connection, key, value).unwrap();
    }
    let window = build(&app, connection);
    window.present();
    settle();
    (window, path)
}

fn saved_sidebar_mode(path: &std::path::Path) -> Option<String> {
    let connection = db::open_existing(path).unwrap();
    db::setting(&connection, COMPACT_SIDEBAR_MODE_SETTING)
        .ok()
        .flatten()
}

fn enter_immersive(window: &adw::ApplicationWindow) {
    gio::prelude::ActionGroupExt::activate_action(window, "immersive", None);
    settle();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn immersive_mode_hides_the_compact_rail_and_restores_it() {
    let (window, database) = immersive_window(true, "grid");
    let root = window.upcast_ref::<gtk::Widget>();
    let split = main_split(root).unwrap();
    let dock = compact_dock(root).unwrap();

    // Cold start with the compact rail: the rail is visible and the wide
    // sidebar is not part of the layout.
    assert!(dock.is_visible(), "the compact rail must start visible");
    assert!(!split.shows_sidebar());

    let shell = descendants(root)
        .into_iter()
        .find(|widget| widget.has_css_class("layout-left-column"))
        .unwrap()
        .parent()
        .unwrap();
    enter_immersive(&window);
    assert!(
        descendants(&shell)
            .iter()
            .any(|widget| widget.has_css_class("compact-sidebar")),
        "immersive sidebar must use the compact page on entry"
    );
    let handle = descendants(root)
        .into_iter()
        .find(|widget| widget.has_css_class("sidebar-resize-handle"))
        .expect("shared resize handle");
    // `is_visible()` also checks the parents, and the shell stays hidden
    // until the overlay is revealed. The divider's own flag is what matters.
    assert!(
        handle.get_visible(),
        "compact immersive sidebar needs its divider"
    );

    // Immersive Mode hides every piece of left navigation.
    assert!(!dock.is_visible(), "the compact rail must be hidden");
    assert!(!split.shows_sidebar(), "the sidebar must be hidden");
    assert!(
        split.is_collapsed(),
        "the sidebar must stay an overlay that cannot resize the gallery"
    );

    // The saved Compact UI preference is not touched by the session.
    assert_eq!(
        saved_sidebar_mode(&database).as_deref(),
        Some("true"),
        "immersive mode must not rewrite the saved sidebar mode"
    );

    // Leaving the session restores the exact previous configuration.
    enter_immersive(&window);
    assert!(dock.is_visible(), "the compact rail must come back");
    assert!(
        !handle.get_visible(),
        "windowed compact rail hides the divider"
    );
    assert!(!split.shows_sidebar());
    assert_eq!(saved_sidebar_mode(&database).as_deref(), Some("true"));

    // Re-entering starts from the hidden state again.
    enter_immersive(&window);
    assert!(!dock.is_visible());
    assert!(!split.shows_sidebar());
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn immersive_compact_switch_reuses_overlay_and_restores_compact_page() {
    let (window, database) = immersive_window(false, "grid");
    let root = window.clone().upcast::<gtk::Widget>();
    let split = main_split(&root).unwrap();
    let dock = compact_dock(&root).unwrap();
    let column = descendants(&root)
        .into_iter()
        .find(|w| w.has_css_class("layout-left-column"))
        .unwrap();
    let shell = column.parent().unwrap().downcast::<gtk::Overlay>().unwrap();

    enter_immersive(&window);
    let gallery_width = split.content().unwrap().width();
    gio::prelude::ActionGroupExt::activate_action(&window, "immersive-show-sidebar", None);
    settle_over_sidebar(&window);
    let full_toggle = descendants(&root)
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Button>().ok())
        .find(|b| b.tooltip_text().as_deref() == Some("Toggle compact sidebar"))
        .expect("normal sidebar compact button");
    full_toggle.emit_clicked();
    settle_over_sidebar(&window);

    assert!(
        !dock.is_visible(),
        "the separate windowed compact dock stays hidden"
    );
    assert!(shell.is_visible(), "the immersive sidebar remains open");
    assert!(
        descendants(&shell.clone().upcast::<gtk::Widget>())
            .iter()
            .any(|w| w.has_css_class("compact-sidebar")),
        "the original compact page must be inside the immersive overlay"
    );
    assert_eq!(split.content().unwrap().width(), gallery_width);
    assert_eq!(saved_sidebar_mode(&database).as_deref(), Some("true"));
    // The compact header holds the arrow and the title; both stay inside
    // the overlay instead of painting past its right edge.
    let shell_widget = shell.clone().upcast::<gtk::Widget>();
    for widget in descendants(&shell_widget).into_iter().filter(|widget| {
        widget.is_mapped()
            && (widget
                .downcast_ref::<gtk::Label>()
                .is_some_and(|label| label.text() == "PIC")
                || widget.downcast_ref::<gtk::Button>().is_some_and(|button| {
                    button.tooltip_text().as_deref() == Some("Show full sidebar")
                }))
    }) {
        let bounds = widget.compute_bounds(&shell_widget).expect("header bounds");
        assert!(
            bounds.x() >= -0.5 && bounds.x() + bounds.width() <= shell.width() as f32 + 0.5,
            "compact header item outside the overlay: x={} w={} shell={}",
            bounds.x(),
            bounds.width(),
            shell.width()
        );
    }

    let expand = descendants(&shell.clone().upcast::<gtk::Widget>())
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Button>().ok())
        .find(|b| b.tooltip_text().as_deref() == Some("Show full sidebar"))
        .expect("immersive compact expand button");
    expand.emit_clicked();
    settle_over_sidebar(&window);
    assert!(descendants(&shell.clone().upcast::<gtk::Widget>())
        .iter()
        .any(|w| w.has_css_class("layout-left-column")));
    assert!(!dock.is_visible());
    assert_eq!(split.content().unwrap().width(), gallery_width);
    assert_eq!(saved_sidebar_mode(&database).as_deref(), Some("false"));

    full_toggle.emit_clicked();
    settle();
    enter_immersive(&window);
    assert!(
        dock.is_visible(),
        "compact dock returns when immersive exits"
    );
    assert!(
        descendants(&dock)
            .iter()
            .any(|w| w.has_css_class("compact-sidebar")),
        "the same compact page must be restored to its original dock"
    );
    assert_eq!(saved_sidebar_mode(&database).as_deref(), Some("true"));
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn immersive_mode_hides_the_normal_sidebar_without_resizing_the_gallery() {
    let (window, database) = immersive_window(false, "grid");
    let root = window.upcast_ref::<gtk::Widget>();
    let split = main_split(root).unwrap();

    // Cold start with the normal sidebar: it is visible and the gallery
    // only gets the remaining width.
    assert!(split.shows_sidebar(), "the sidebar must start visible");
    let gallery_width = split.content().unwrap().width();
    assert!(gallery_width < split.width());

    enter_immersive(&window);

    assert!(!split.shows_sidebar(), "the sidebar must be hidden");
    assert!(split.is_collapsed());
    let immersive_width = split.content().unwrap().width();
    assert!(
        immersive_width > gallery_width,
        "the gallery must take the full width while the sidebar is hidden"
    );

    // The saved Compact UI preference is not touched by the session.
    assert_eq!(saved_sidebar_mode(&database).as_deref(), Some("false"));

    // Leaving the session restores the sidebar and the gallery width.
    enter_immersive(&window);
    assert!(split.shows_sidebar(), "the sidebar must come back");
    assert!(!split.is_collapsed());
    let restored_width = split.content().unwrap().width();
    assert!(
        (restored_width - gallery_width).abs() < 3,
        "the gallery width must be restored: before={gallery_width} after={restored_width}"
    );
    window.close();
}

fn left_column(widget: &gtk::Widget) -> Option<gtk::Widget> {
    descendants(widget)
        .into_iter()
        .find(|widget| widget.has_css_class("layout-left-column"))
}

fn pin_button(widget: &gtk::Widget) -> Option<gtk::Button> {
    descendants(widget)
        .into_iter()
        .find(|widget| widget.has_css_class("sidebar-toggle-button"))
        .and_then(|widget| widget.downcast::<gtk::Button>().ok())
}

fn grid_scroll(widget: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
    descendants(widget)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::ScrolledWindow>().ok())
        .find(|scroll| {
            scroll
                .child()
                .is_some_and(|child| child.has_css_class("photo-grid"))
        })
}

fn pump_for(duration: Duration) {
    let context = glib::MainContext::default();
    let until = Instant::now() + duration;
    while Instant::now() < until {
        while context.pending() {
            context.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ViewportSample {
    width: i32,
    value: f64,
    upper: f64,
    page: f64,
}

fn viewport_sample(content: &gtk::Widget, scroll: &gtk::ScrolledWindow) -> ViewportSample {
    let adjustment = scroll.vadjustment();
    ViewportSample {
        width: content.width(),
        value: adjustment.value(),
        upper: adjustment.upper(),
        page: adjustment.page_size(),
    }
}

/// Tell the immersive edge controller the pointer rests over the revealed
/// sidebar. Under Xvfb the real pointer sits still somewhere over the gallery
/// and GTK keeps reporting it there, so the (correct) auto-hide would close
/// the overlay 400 ms after every reveal.
fn hold_pointer_over_sidebar(window: &adw::ApplicationWindow) {
    let controllers = window.observe_controllers();
    for index in 0..controllers.n_items() {
        if let Some(motion) = controllers
            .item(index)
            .and_downcast::<gtk::EventControllerMotion>()
        {
            motion.emit_by_name::<()>("motion", &[&5.0_f64, &200.0_f64]);
        }
    }
}

/// [`settle`], with the pointer held over the revealed immersive sidebar.
fn settle_over_sidebar(window: &adw::ApplicationWindow) {
    let until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < until {
        hold_pointer_over_sidebar(window);
        pump_for(Duration::from_millis(10));
    }
}

fn reveal_sidebar(window: &adw::ApplicationWindow) {
    gio::prelude::ActionGroupExt::activate_action(window, "immersive-show-sidebar", None);
}

fn hide_sidebar(window: &adw::ApplicationWindow) {
    gio::prelude::ActionGroupExt::activate_action(window, "immersive-hide-sidebar", None);
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn pin_button_exits_immersive_and_restores_the_saved_pin_state() {
    let (window, _database) = immersive_window(false, "grid");
    let root = window.clone().upcast::<gtk::Widget>();
    let split = main_split(&root).unwrap();

    assert!(
        split.shows_sidebar(),
        "the normal layout starts pinned open"
    );
    enter_immersive(&window);
    assert!(!split.shows_sidebar(), "immersive hides the split sidebar");
    assert!(split.is_collapsed());

    // Immersive auto-hides the sidebar; the pin is reachable once the
    // overlay is revealed.
    reveal_sidebar(&window);
    settle_over_sidebar(&window);
    let pin = pin_button(&root).expect("the sidebar pin button");
    assert!(
        pin.is_visible(),
        "the pin button must be reachable in the revealed immersive sidebar"
    );
    pin.emit_clicked();
    settle();

    assert!(!split.is_collapsed(), "the pin must leave immersive mode");
    assert!(
        split.shows_sidebar(),
        "exiting must restore the saved open/pinned sidebar, not toggle it"
    );
    assert!(left_column(&root).unwrap().is_visible());

    // Outside immersive mode the button keeps its normal pin/unpin behaviour.
    pin.emit_clicked();
    settle();
    assert!(
        !split.shows_sidebar(),
        "the pin must still hide a pinned sidebar in the windowed layout"
    );
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn leaving_immersive_keeps_a_hidden_sidebar_hidden() {
    let (window, _database) = immersive_window(false, "grid");
    let root = window.clone().upcast::<gtk::Widget>();
    let split = main_split(&root).unwrap();
    pin_button(&root).unwrap().emit_clicked();
    settle();
    assert!(!split.shows_sidebar(), "unpin hides the sidebar");
    enter_immersive(&window);

    // Leaving used to switch the sidebar on and off forever. Fail instead of
    // hanging the test.
    let changes = Rc::new(Cell::new(0));
    let counter = changes.clone();
    split.connect_show_sidebar_notify(move |_| {
        counter.set(counter.get() + 1);
        if counter.get() > 50 {
            eprintln!("the sidebar keeps switching on and off");
            std::process::abort();
        }
    });
    // The same action leaves the mode again.
    enter_immersive(&window);
    assert!(!split.is_collapsed(), "the windowed layout is back");
    assert!(!split.shows_sidebar(), "the sidebar stays hidden");
    assert_eq!(changes.get(), 0, "the sidebar must not flash");
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn immersive_sidebar_slides_without_moving_the_gallery() {
    for layout in ["grid", "photo_wall", "masonry", "honeycomb"] {
        let (window, _database) = immersive_window(false, layout);
        // Exercise the real slide; a disabled animation setting would make
        // AdwAnimation jump straight to the final value.
        gtk::Settings::default()
            .expect("a display is required")
            .set_gtk_enable_animations(true);
        let root = window.clone().upcast::<gtk::Widget>();
        let split = main_split(&root).unwrap();
        let column = left_column(&root).expect("the immersive sidebar column");
        let shell = column.parent().expect("the sidebar presentation shell");
        let content = split.content().unwrap();
        let scroll = grid_scroll(&content).expect("the gallery scroll");
        enter_immersive(&window);
        // Entry moves the shell from the split onto the gallery overlay.
        let frame = shell.parent().expect("the gallery overlay");
        assert!(
            !split.shows_sidebar(),
            "{layout}: the sidebar must start hidden"
        );
        let baseline = viewport_sample(&content, &scroll);

        let mut slides = Vec::new();
        // Honeycomb once drifted a little further on every cycle; run it
        // long enough to show progressive drift.
        let cycles = if layout == "honeycomb" { 20 } else { 2 };
        for cycle in 0..cycles {
            reveal_sidebar(&window);
            let started = Instant::now();
            let mut min_x = f64::MAX;
            let mut positions = std::collections::BTreeSet::new();
            let mut drifted = Vec::new();
            while started.elapsed() < Duration::from_millis(750) {
                hold_pointer_over_sidebar(&window);
                pump_for(Duration::from_millis(10));
                if let Some(bounds) = shell.compute_bounds(&frame) {
                    let x = f64::from(bounds.x());
                    min_x = min_x.min(x);
                    positions.insert(x.round() as i32);
                }
                let sample = viewport_sample(&content, &scroll);
                if sample != baseline {
                    drifted.push(sample);
                }
            }
            assert!(
                drifted.is_empty(),
                "{layout} cycle {cycle}: the reveal moved the gallery viewport: {drifted:?}"
            );
            assert!(
                shell.is_visible(),
                "{layout} cycle {cycle}: the revealed sidebar must stay visible"
            );
            let final_x = shell
                .compute_bounds(&frame)
                .map(|bounds| f64::from(bounds.x()))
                .unwrap_or(f64::NEG_INFINITY);
            assert!(
                final_x.abs() < 2.0,
                "{layout} cycle {cycle}: the sidebar must settle flush left, x={final_x}"
            );
            assert!(
                positions.len() > 1,
                "{layout} cycle {cycle}: the sidebar must animate, positions={positions:?}"
            );
            assert!(
                min_x < -2.0,
                "{layout} cycle {cycle}: the sidebar must start off-screen, min_x={min_x}"
            );
            slides.push((min_x, final_x, positions.len()));

            hide_sidebar(&window);
            pump_for(Duration::from_millis(750));
            assert!(
                !shell.is_visible(),
                "{layout} cycle {cycle}: the hidden sidebar must stop being allocated"
            );
            let after = viewport_sample(&content, &scroll);
            assert_eq!(
                after, baseline,
                "{layout} cycle {cycle}: hiding the sidebar moved the gallery viewport"
            );
        }
        println!("{layout}: slides={slides:?}");
        window.close();
    }
}

#[test]
#[ignore = "requires GTK display; run with --ignored --test-threads=1"]
fn immersive_search_centers_selected_folder() {
    let (window, database) = immersive_window(false, "grid");
    let directory = database.parent().unwrap();
    let image_path = directory.join("sample.png");
    image::RgbImage::from_pixel(32, 24, image::Rgb([80, 140, 210]))
        .save(&image_path)
        .unwrap();
    let connection = db::open_existing(&database).unwrap();
    for id in 1..=80 {
        let name = if id == 75 {
            "Unique Search Destination".to_string()
        } else {
            format!("Folder {id:03}")
        };
        let folder = directory.join(&name);
        std::fs::create_dir_all(&folder).unwrap();
        let photo = folder.join("photo.png");
        std::fs::hard_link(&image_path, &photo).unwrap();
        connection
            .execute(
                "INSERT INTO folders(id,path,name) VALUES (?1,?2,?3)",
                rusqlite::params![id, folder.to_str().unwrap(), name],
            )
            .unwrap();
        connection.execute("INSERT INTO photos(id,path,folder_id,width,height,added_at) VALUES (?1,?2,?1,32,24,?1)", rusqlite::params![id, photo.to_str().unwrap()]).unwrap();
    }
    drop(connection);
    enter_immersive(&window);
    let root = window.clone().upcast::<gtk::Widget>();
    let search = descendants(&root)
        .into_iter()
        .find(|w| w.has_css_class("unified-search-entry"))
        .unwrap()
        .downcast::<gtk::SearchEntry>()
        .unwrap();
    let revealer = std::iter::successors(search.parent(), |w| w.parent())
        .find_map(|w| w.downcast::<gtk::Revealer>().ok())
        .unwrap();
    revealer.set_reveal_child(true);
    settle();
    assert!(search.grab_focus());
    search.set_text("Unique Search Destination");
    settle();
    search.emit_by_name::<()>("activate", &[]);
    pump_for(Duration::from_secs(3));
    let headings = descendants(&root)
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Label>().ok())
        .filter(|label| label.text().contains("Unique Search Destination") && label.is_mapped())
        .collect::<Vec<_>>();
    let heading_visible = headings.iter().any(|label| {
        label
            .compute_bounds(&root)
            .is_some_and(|b| b.y() >= 0.0 && b.y() < root.height() as f32)
    });
    assert!(
        heading_visible,
        "selected folder heading should be in the viewport"
    );
    gio::prelude::ActionGroupExt::activate_action(&window, "immersive-show-sidebar", None);
    settle();
    let surface = descendants(&root)
        .into_iter()
        .find(|widget| widget.has_css_class("sectioned-folder-view") && widget.is_mapped())
        .unwrap();
    let scroll = std::iter::successors(surface.parent(), |widget| widget.parent())
        .find_map(|widget| widget.downcast::<gtk::ScrolledWindow>().ok())
        .expect("gallery scroll");
    let destination = scroll.vadjustment().value();
    assert!(
        destination > 0.0,
        "the destination must be away from the top"
    );
    scroll.vadjustment().set_value(destination / 2.0);
    settle();
    let baseline = scroll.vadjustment().value();
    let compact = descendants(&root)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
        .find(|button| button.tooltip_text().as_deref() == Some("Toggle compact sidebar"))
        .unwrap();
    assert!(compact.grab_focus());
    gio::prelude::ActionGroupExt::activate_action(&window, "immersive-hide-sidebar", None);
    settle();
    assert_eq!(
        scroll.vadjustment().value(),
        baseline,
        "hiding the sidebar moved the gallery"
    );
    gio::prelude::ActionGroupExt::activate_action(&window, "immersive-show-sidebar", None);
    settle();
    assert!(compact.grab_focus());
    compact.emit_clicked();
    settle();
    assert_eq!(
        scroll.vadjustment().value(),
        baseline,
        "compacting moved the gallery"
    );
    let expand = descendants(&root)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
        .find(|button| button.tooltip_text().as_deref() == Some("Show full sidebar"))
        .unwrap();
    assert!(expand.grab_focus());
    expand.emit_clicked();
    settle();
    assert_eq!(
        scroll.vadjustment().value(),
        baseline,
        "expanding moved the gallery"
    );
    window.close();
}

/// One frame-by-frame sample of the windowed sidebar: its x inside the split
/// (while it is mapped) and the gallery's width.
#[derive(Debug, Clone, Copy)]
struct SlideSample {
    sidebar_x: Option<i32>,
    content_width: i32,
}

/// Pump frames for `duration`, sampling after every main-loop turn.
fn sample_slide(split: &adw::OverlaySplitView, duration: Duration) -> Vec<SlideSample> {
    let context = glib::MainContext::default();
    let until = Instant::now() + duration;
    let mut samples = Vec::new();
    while Instant::now() < until {
        while context.pending() {
            context.iteration(false);
        }
        let sidebar = split.sidebar().unwrap();
        samples.push(SlideSample {
            sidebar_x: sidebar
                .is_mapped()
                .then(|| sidebar.compute_bounds(split))
                .flatten()
                .map(|bounds| bounds.x().round() as i32),
            content_width: split.content().unwrap().width(),
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    samples
}

/// True when some sample sits strictly between the first and last state:
/// the sidebar moved through an intermediate position instead of cutting.
fn slid(samples: &[SlideSample], width: i32) -> bool {
    let partial_x = samples
        .iter()
        .filter_map(|sample| sample.sidebar_x)
        .any(|x| x < -2 && x > -(width - 2));
    let first = samples.first().map_or(0, |sample| sample.content_width);
    let last = samples.last().map_or(0, |sample| sample.content_width);
    let (low, high) = (first.min(last), first.max(last));
    let partial_content = high - low > 4
        && samples
            .iter()
            .any(|sample| sample.content_width > low + 2 && sample.content_width < high - 2);
    partial_x || partial_content
}

fn hover_strip(root: &gtk::Widget) -> gtk::Widget {
    descendants(root)
        .into_iter()
        .find(|widget| {
            widget.width_request() == 12
                && widget
                    .parent()
                    .is_some_and(|parent| parent.is::<gtk::Overlay>())
                && motion_controller(widget).is_some()
        })
        .expect("the left-edge hover strip")
}

fn motion_controller(widget: &gtk::Widget) -> Option<gtk::EventControllerMotion> {
    let controllers = widget.observe_controllers();
    (0..controllers.n_items()).find_map(|index| {
        controllers
            .item(index)
            .and_downcast::<gtk::EventControllerMotion>()
    })
}

fn button_with_tooltip(root: &gtk::Widget, tooltip: &str) -> gtk::Button {
    descendants(root)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
        .find(|button| button.is_visible() && button.tooltip_text().as_deref() == Some(tooltip))
        .unwrap_or_else(|| panic!("visible button {tooltip:?}"))
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn windowed_sidebar_slides_for_pin_hover_peek_and_breakpoint() {
    let (window, _database) = immersive_window(false, "grid");
    // A disabled animation setting makes libadwaita jump to the end.
    gtk::Settings::default()
        .expect("a display is required")
        .set_gtk_enable_animations(true);
    let root = window.clone().upcast::<gtk::Widget>();
    let split = main_split(&root).unwrap();
    assert!(split.shows_sidebar() && !split.is_collapsed());
    let width = split.sidebar().unwrap().width();
    assert!(width > 100, "sidebar width {width}");

    // Unpin: a real slide-out.
    pin_button(&root).unwrap().emit_clicked();
    let samples = sample_slide(&split, Duration::from_millis(700));
    assert!(!split.shows_sidebar(), "unpin hides the sidebar");
    assert!(slid(&samples, width), "unpin must slide out: {samples:?}");

    // Hover peek opens with a slide and closes with one after leaving.
    let strip = hover_strip(&root);
    motion_controller(&strip)
        .unwrap()
        .emit_by_name::<()>("enter", &[&4.0_f64, &300.0_f64]);
    let samples = sample_slide(&split, Duration::from_millis(700));
    assert!(split.shows_sidebar(), "hover peeks the unpinned sidebar");
    assert!(
        slid(&samples, width),
        "hover peek must slide in: {samples:?}"
    );
    let shell = split.sidebar().unwrap();
    motion_controller(&shell)
        .expect("the sidebar's leave controller")
        .emit_by_name::<()>("leave", &[]);
    let samples = sample_slide(&split, Duration::from_millis(900));
    assert!(!split.shows_sidebar(), "leaving hides the peek");
    assert!(
        slid(&samples, width),
        "the peek must slide out: {samples:?}"
    );

    // The header arrow pins it open again with a slide.
    button_with_tooltip(&root, "Show sidebar").emit_clicked();
    let samples = sample_slide(&split, Duration::from_millis(700));
    assert!(split.shows_sidebar(), "show pins the sidebar open");
    assert!(slid(&samples, width), "show must slide in: {samples:?}");

    // Narrowing past the breakpoint turns it into a drawer that slides out.
    window.set_default_size(960, 800);
    let samples = sample_slide(&split, Duration::from_millis(900));
    assert!(
        split.is_collapsed() && !split.shows_sidebar(),
        "narrow hides the drawer"
    );
    assert!(
        samples
            .iter()
            .filter_map(|s| s.sidebar_x)
            .any(|x| x < -2 && x > -(split.sidebar().unwrap().width() - 2)),
        "the drawer must slide out: {samples:?}"
    );
    // Widening expands while hidden, then slides the pinned sidebar back in.
    window.set_default_size(1600, 900);
    let samples = sample_slide(&split, Duration::from_millis(900));
    assert!(
        !split.is_collapsed() && split.shows_sidebar(),
        "wide restores the pinned sidebar"
    );
    assert!(slid(&samples, width), "widening must slide in: {samples:?}");
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn compact_start_keeps_the_pin_when_switching_to_normal() {
    let (window, _database) = immersive_window(true, "grid");
    let root = window.clone().upcast::<gtk::Widget>();
    let split = main_split(&root).unwrap();
    assert!(!split.shows_sidebar(), "the compact rail starts in place");
    button_with_tooltip(&root, "Show full sidebar").emit_clicked();
    settle();
    assert!(split.shows_sidebar(), "normal mode opens the sidebar");
    assert!(
        crate::sidebar::is_pinned(
            &left_column(&root)
                .and_then(|column| descendants(&column)
                    .into_iter()
                    .find_map(|widget| widget.downcast::<gtk::ScrolledWindow>().ok()))
                .expect("the sidebar scroller")
        ),
        "the sidebar must open pinned, not as a hover peek"
    );
    // Leaving the sidebar must not auto-hide a pinned sidebar.
    motion_controller(&split.sidebar().unwrap())
        .unwrap()
        .emit_by_name::<()>("leave", &[]);
    settle();
    assert!(split.shows_sidebar(), "a pinned sidebar never auto-hides");
    window.close();
}

/// Where the photos begin, frame by frame, and what the panel looks like.
fn sample_photo_edge(
    window: &adw::ApplicationWindow,
    split: &adw::OverlaySplitView,
    name: &str,
    duration: Duration,
) -> Vec<i32> {
    let context = glib::MainContext::default();
    let start = Instant::now();
    let content = split.content().unwrap();
    let mut edges: Vec<i32> = Vec::new();
    while start.elapsed() < duration {
        while context.pending() {
            context.iteration(false);
        }
        let edge = content.compute_bounds(window).unwrap().x().round() as i32;
        if edges.last() != Some(&edge) {
            edges.push(edge);
            save_window_frame(window, &format!("{name}-{:02}-{edge}", edges.len()));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    edges
}

/// Saves a picture for looking at, only when a run names a folder for them:
/// saving takes longer than a frame, so the glide then has fewer steps.
fn save_window_frame(window: &adw::ApplicationWindow, name: &str) {
    let Some(directory) = std::env::var_os("PIC_SIDEBAR_FRAMES") else {
        return;
    };
    let (width, height) = (window.width(), window.height());
    let snapshot = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(window)).snapshot(&snapshot, width as f64, height as f64);
    let (Some(node), Some(renderer)) = (snapshot.to_node(), window.renderer()) else {
        return;
    };
    let _ = renderer
        .render_texture(&node, None)
        .save_to_png(std::path::Path::new(&directory).join(format!("{name}.png")));
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn compact_and_full_sidebar_share_one_moving_edge() {
    let (window, _database) = immersive_window(false, "grid");
    gtk::Settings::default()
        .expect("a display is required")
        .set_gtk_enable_animations(true);
    let root = window.clone().upcast::<gtk::Widget>();
    let split = main_split(&root).unwrap();
    let dock = compact_dock(&root).unwrap();
    let column = left_column(&root).unwrap();
    let run = Duration::from_millis(700);
    let glides = |edges: &[i32], what: &str| {
        let (first, last) = (edges[0], *edges.last().unwrap());
        assert!((first - last).abs() > 40, "{what} must move: {edges:?}");
        assert!(edges.len() > 3, "{what} must glide, not cut: {edges:?}");
        assert!(
            edges
                .windows(2)
                .all(|pair| (pair[1] - pair[0]).signum() == (last - first).signum()),
            "{what} must move one way only: {edges:?}"
        );
    };

    let title_middle = |page: &gtk::Widget| {
        let title = descendants(page)
            .into_iter()
            .find(|widget| widget.has_css_class("brand-heading"))
            .unwrap();
        // The word itself: a theme's margins shift it inside the heading.
        let word = title.first_child().unwrap();
        word.compute_bounds(&window).unwrap().center().y()
    };
    let full_title = title_middle(&column);
    let to_compact = "Toggle compact sidebar";
    button_with_tooltip(&root, to_compact).emit_clicked();
    let edges = sample_photo_edge(&window, &split, "to-compact", run);
    glides(&edges, "full to compact");
    let rail = dock.width();
    assert_eq!(*edges.last().unwrap(), rail, "no gap beside the rail");
    assert!(!column.get_visible(), "the full page is gone once faded");
    let compact_title = title_middle(&dock);
    assert!(
        (compact_title - full_title).abs() <= 1.0,
        "the titles must be level: {full_title} and {compact_title}"
    );

    button_with_tooltip(&root, "Show full sidebar").emit_clicked();
    let edges = sample_photo_edge(&window, &split, "to-full", run);
    glides(&edges, "compact to full");
    assert!(!dock.is_visible(), "the rail is gone once faded");

    // Changing one's mind half-way turns around from where the edge is.
    button_with_tooltip(&root, to_compact).emit_clicked();
    let there = sample_photo_edge(&window, &split, "half", Duration::from_millis(80));
    button_with_tooltip(&root, "Show full sidebar").emit_clicked();
    let back = sample_photo_edge(&window, &split, "back", run);
    assert!(
        (back[0] - there.last().unwrap()).abs() < 40,
        "turning around must not jump: {there:?} then {back:?}"
    );
    assert_eq!(back.last(), edges.last());
    assert!(!dock.is_visible() && column.get_visible());

    // Window buttons on the left lift the content header over the rail. It
    // may only do so once the rail has arrived, so nothing moves up or down,
    // the search field glides on through it, and the rail brings no title of
    // its own to where the buttons are.
    let settings = gtk::Settings::default().unwrap();
    let decoration = settings.gtk_decoration_layout();
    settings.set_gtk_decoration_layout(Some("close,minimize,maximize:"));
    sample_photo_edge(&window, &split, "left-start", Duration::from_millis(300));
    let pill = descendants(&root)
        .into_iter()
        .find(|widget| widget.has_css_class("search-status-area"))
        .unwrap();
    let pill_steps = Rc::new(RefCell::new(Vec::<(i32, bool)>::new()));
    // After the paint: what is on screen, not a layout still to come.
    let clock = window.frame_clock().unwrap();
    let painted = clock.connect_after_paint({
        let (steps, window, dock) = (pill_steps.clone(), window.clone(), dock.clone());
        move |_| {
            let x = pill.compute_bounds(&window).unwrap().center().x();
            let rail_title = descendants(dock.upcast_ref())
                .iter()
                .any(|widget| widget.has_css_class("brand-heading") && widget.is_visible());
            steps.borrow_mut().push((x.round() as i32, rail_title));
        }
    });
    let check_pill = |what: &str| {
        let steps = pill_steps.take();
        assert!(
            steps.iter().all(|step| !step.1),
            "{what}: a title in the rail"
        );
        let xs: Vec<i32> = steps.iter().map(|step| step.0).collect();
        let (first, last) = (xs[0], *xs.last().unwrap());
        assert!((first - last).abs() > 40, "{what}: {xs:?}");
        assert!(
            xs.windows(2)
                .all(|pair| (pair[1] - pair[0]) * (last - first).signum() >= -1),
            "{what}: the search field must not turn back: {xs:?}"
        );
        // The header changes hands at the slow end of the spring.
        let near = |x: i32, end: i32| (x - end).abs() <= 3;
        let slow_end = xs.iter().rev().find(|x| **x != last).unwrap();
        assert!(near(*slow_end, last), "{what}: jumps at the end: {xs:?}");
    };
    button_with_tooltip(&root, to_compact).emit_clicked();
    let edges = sample_photo_edge(&window, &split, "left-to-compact", run);
    glides(&edges, "full to compact, buttons left");
    check_pill("full to compact");
    button_with_tooltip(&root, "Show full sidebar").emit_clicked();
    let edges = sample_photo_edge(&window, &split, "left-to-full", run);
    glides(&edges, "compact to full, buttons left");
    check_pill("compact to full");
    clock.disconnect(painted);
    settings.set_gtk_decoration_layout(decoration.as_deref());

    // A hidden sidebar has nothing to trade with: the rail slides in alone.
    pin_button(&root).unwrap().emit_clicked();
    let edges = sample_photo_edge(&window, &split, "hide", run);
    assert_eq!(edges.last(), Some(&0));
    button_with_tooltip(&root, to_compact).emit_clicked();
    let edges = sample_photo_edge(&window, &split, "hidden-to-compact", run);
    assert_eq!(edges.last(), Some(&rail));
    assert!(edges.len() > 3 && edges.is_sorted(), "slides in: {edges:?}");
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn the_rail_titles_fold_away_and_back_while_it_is_dragged() {
    let (window, _database) = immersive_window(true, "grid");
    gtk::Settings::default()
        .expect("a display is required")
        .set_gtk_enable_animations(true);
    let root = window.clone().upcast::<gtk::Widget>();
    let split = main_split(&root).unwrap();
    let dock = compact_dock(&root).unwrap();
    let handle = descendants(&dock)
        .into_iter()
        .find(|widget| widget.has_css_class("compact-resize-handle"))
        .unwrap();
    let controllers = handle.observe_controllers();
    let drag = (0..controllers.n_items())
        .find_map(|index| controllers.item(index).and_downcast::<gtk::GestureDrag>())
        .unwrap();
    let drag_to = |width: i32| {
        drag.emit_by_name::<()>("drag-begin", &[&6.0f64, &100.0f64]);
        let by = f64::from(width - dock.width());
        drag.emit_by_name::<()>("drag-update", &[&by, &0.0f64]);
    };
    let last_icon = descendants(&dock)
        .into_iter()
        .filter(|widget| widget.has_css_class("compact-sidebar-button"))
        .last()
        .and_then(|button| {
            descendants(&button)
                .into_iter()
                .find(|it| it.is::<gtk::Image>())
        })
        .unwrap();
    let painted = Rc::new(RefCell::new(Vec::<i32>::new()));
    let clock = window.frame_clock().unwrap();
    let watch = clock.connect_after_paint({
        let (painted, window) = (painted.clone(), window.clone());
        move |_| {
            let y = last_icon.compute_bounds(&window).unwrap().y().round() as i32;
            painted.borrow_mut().push(y);
        }
    });
    let run = |name: &str, width: i32, millis: u64| {
        painted.take();
        drag_to(width);
        let start = Instant::now();
        let mut frame = 0;
        while start.elapsed() < Duration::from_millis(millis) {
            while glib::MainContext::default().pending() {
                glib::MainContext::default().iteration(false);
            }
            if painted.borrow().len() > frame {
                frame = painted.borrow().len();
                save_window_frame(&window, &format!("{name}-{frame:02}"));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        painted.take()
    };
    let glides = |ys: &[i32], what: &str| {
        let (first, last) = (ys[0], *ys.last().unwrap());
        assert!((last - first).abs() > 4, "{what} must move: {ys:?}");
        assert!(
            ys.windows(2)
                .all(|pair| (pair[1] - pair[0]) * (last - first).signum() >= 0),
            "{what} must move one way only: {ys:?}"
        );
        let mut steps = ys.to_vec();
        steps.dedup();
        assert!(steps.len() > 3, "{what} must glide, not cut: {ys:?}");
    };

    let at_rest = run("labels-start", 110, 500);
    let folded = run("labels-out", 60, 500);
    glides(&folded, "dragged narrow");
    assert_eq!(
        dock.width(),
        60,
        "a leaving title must not hold the rail open"
    );
    let opened = run("labels-in", 110, 500);
    glides(&opened, "dragged wide");
    assert_eq!(opened.last(), at_rest.last(), "every title is back in full");

    // Turning around half-way continues from where the icons are.
    let there = run("labels-half", 60, 60);
    let back = run("labels-back", 110, 500);
    assert!(
        (back[0] - there.last().unwrap()).abs() <= 3,
        "turning around must not jump: {there:?} then {back:?}"
    );
    assert_eq!(back.last(), opened.last());
    clock.disconnect(watch);
    assert!(!split.shows_sidebar());
    window.close();
}

// The Properties inspector against Immersive Mode, the viewer and page
// navigation, driven through the real window. Immersive Mode suspends the
// inspector: it must stay hidden for the whole session without any
// transient show/hide, and come back afterwards on the current selection.
fn properties_window(photo_count: i64) -> adw::ApplicationWindow {
    properties_window_on(false, photo_count).0
}

/// The window with its library's database. `edited`: every photo has an
/// edit and the gallery is filtered on that.
fn properties_window_on(
    edited: bool,
    photo_count: i64,
) -> (adw::ApplicationWindow, std::path::PathBuf) {
    let (window, path) = {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            adw::init().unwrap();
        });
        let app = adw::Application::builder()
            .application_id("io.pic.ImmersivePropertiesTest")
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let directory =
            std::env::temp_dir().join(format!("pic-immersive-properties-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("library.db");
        let mut connection = db::open(&path).unwrap();
        for (key, value) in [
            (LAST_VIEW_SETTING_KEY, "all"),
            (db::START_ON_HOME_SETTING_KEY, "false"),
            (COMPACT_SIDEBAR_MODE_SETTING, "false"),
            ("photo_layout.all", "grid"),
            (WINDOW_WIDTH_SETTING_KEY, "1400"),
            (WINDOW_HEIGHT_SETTING_KEY, "900"),
        ] {
            db::set_setting(&connection, key, value).unwrap();
        }
        connection
            .execute(
                "INSERT INTO folders(id,path,name) VALUES (1,?1,'Properties test')",
                [directory.to_str().unwrap()],
            )
            .unwrap();
        let image_path = directory.join("sample.jpg");
        image::RgbImage::from_pixel(32, 24, image::Rgb([80, 140, 210]))
            .save(&image_path)
            .unwrap();
        let transaction = connection.transaction().unwrap();
        for id in 1..=photo_count {
            let photo_path = directory.join(format!("photo-{id}.jpg"));
            let _ = std::fs::remove_file(&photo_path);
            std::fs::hard_link(&image_path, &photo_path).unwrap();
            transaction
                .execute(
                    "INSERT INTO photos(id,path,folder_id,width,height,added_at) VALUES (?1,?2,1,32,24,?1)",
                    rusqlite::params![id, photo_path.to_string_lossy()],
                )
                .unwrap();
        }
        if edited {
            let mut filters = db::filters::Filters::default();
            filters.toggle(db::filters::Field::Edited, "1".into(), true);
            filters.save(&transaction).unwrap();
            transaction
                .execute("UPDATE photos SET edit_recipe='v=1|exposure=0.1'", [])
                .unwrap();
        }
        transaction.commit().unwrap();
        let window = build(&app, connection);
        window.present();
        settle();
        (window, path)
    };
    (window, path)
}

fn properties_split(root: &gtk::Widget) -> adw::OverlaySplitView {
    descendants(root)
        .into_iter()
        .filter_map(|widget| widget.downcast::<adw::OverlaySplitView>().ok())
        .find(|split| split.sidebar_position() == gtk::PackType::End)
        .expect("Properties split missing")
}

fn properties_button(root: &gtk::Widget) -> gtk::Button {
    descendants(root)
        .into_iter()
        .filter(|widget| widget.has_css_class("properties-toggle"))
        .find_map(|widget| widget.downcast::<gtk::Button>().ok())
        .expect("InfoBar Properties button missing")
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

/// Selects a grid position like a click and returns its file name.
fn select_grid_photo(grid: &gtk::GridView, position: u32) -> String {
    let model = grid.model().unwrap();
    model.select_item(position, true);
    settle();
    model
        .item(position)
        .and_downcast::<crate::photo_object::PhotoObject>()
        .expect("grid item is a photo")
        .filename()
}

/// The viewer's inspector panel: the right-aligned 300 px overlay that
/// shares the "scrapbook-inspector" class with the docked panel.
fn lightbox_properties_panel(root: &gtk::Widget, split: &adw::OverlaySplitView) -> gtk::Widget {
    let docked = split.sidebar().unwrap();
    descendants(root)
        .into_iter()
        .filter(|widget| widget.has_css_class("scrapbook-inspector"))
        .find(|widget| {
            widget.width_request() == 300
                && widget.halign() == gtk::Align::End
                && !widget.is_ancestor(&docked)
                && widget != &docked
        })
        .expect("viewer Properties panel missing")
}

fn shows_file_name(panel: &gtk::Widget, name: &str) -> bool {
    descendants(panel)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
        .any(|label| label.label() == name)
}

fn lightbox_root(root: &gtk::Widget) -> gtk::Widget {
    let backdrop = descendants(root)
        .into_iter()
        // Compare's hidden panes come first: it lies under the viewer.
        .filter(|widget| widget.has_css_class("lightbox-backdrop"))
        .last()
        .expect("lightbox missing");
    let mut ancestor = backdrop.parent();
    while let Some(widget) = ancestor {
        let controllers = widget.observe_controllers();
        if (0..controllers.n_items()).any(|index| {
            controllers
                .item(index)
                .and_downcast::<gtk::EventControllerKey>()
                .is_some()
        }) && widget.is::<gtk::Overlay>()
        {
            return widget;
        }
        ancestor = widget.parent();
    }
    panic!("lightbox root missing")
}

fn close_lightbox(lightbox: &gtk::Widget) {
    let controllers = lightbox.observe_controllers();
    let key = (0..controllers.n_items())
        .find_map(|index| {
            controllers
                .item(index)
                .and_downcast::<gtk::EventControllerKey>()
        })
        .unwrap();
    let _: bool = key.emit_by_name(
        "key-pressed",
        &[
            &gtk::glib::translate::IntoGlib::into_glib(gtk::gdk::Key::Escape),
            &0_u32,
            &gtk::gdk::ModifierType::empty(),
        ],
    );
    settle();
    settle();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn immersive_suspends_properties_without_transient_visibility() {
    let window = properties_window(24);
    let root = window.clone().upcast::<gtk::Widget>();
    let split = properties_split(&root);
    let button = properties_button(&root);
    let grid = photo_grid(&root);
    let viewer_panel = lightbox_properties_panel(&root, &split);
    let docked = split.sidebar().unwrap();

    // Every show/hide of either panel, as (panel, shown).
    let transitions: Rc<RefCell<Vec<(&'static str, bool)>>> = Rc::default();
    {
        let gallery = transitions.clone();
        split.connect_show_sidebar_notify(move |split| {
            gallery
                .borrow_mut()
                .push(("gallery", split.shows_sidebar()));
        });
        let transitions = transitions.clone();
        viewer_panel.connect_visible_notify(move |panel| {
            transitions
                .borrow_mut()
                .push(("viewer", panel.is_visible()));
        });
    }

    let first = select_grid_photo(&grid, 0);
    button.emit_clicked();
    settle();
    assert!(
        split.shows_sidebar(),
        "the InfoBar button opens the gallery inspector"
    );
    assert!(button.has_css_class("properties-active"));
    assert!(shows_file_name(&docked, &first));

    for session in 0..3 {
        transitions.borrow_mut().clear();
        enter_immersive(&window);
        assert_eq!(
            transitions.borrow().as_slice(),
            &[("gallery", false)],
            "one hide on entry"
        );
        assert!(
            !split.shows_sidebar(),
            "Immersive Mode hides the gallery inspector"
        );
        assert!(
            !button.is_sensitive(),
            "the InfoBar button is disabled in Immersive Mode"
        );
        transitions.borrow_mut().clear();
        let mut selected = String::new();
        for position in 1..=3 {
            selected = select_grid_photo(&grid, position + session * 3);
        }
        assert_eq!(
            transitions.borrow().as_slice(),
            &[],
            "selection changes in Immersive Mode must not show or hide an inspector (session {session})"
        );
        enter_immersive(&window);
        assert_eq!(
            transitions.borrow().as_slice(),
            &[("gallery", true)],
            "one show on exit"
        );
        assert!(
            split.shows_sidebar(),
            "leaving Immersive Mode resumes the inspector (session {session})"
        );
        assert!(button.is_sensitive() && button.has_css_class("properties-active"));
        assert!(
            shows_file_name(&docked, &selected),
            "the resumed inspector shows the current selection {selected} (session {session})"
        );
    }

    // The viewer has its own inspector; closing the viewer forgets only it.
    for cycle in 0..2 {
        grid.emit_by_name::<()>("activate", &[&2_u32]);
        settle();
        settle();
        let lightbox = lightbox_root(&root);
        assert!(lightbox.is_visible(), "the viewer opened (cycle {cycle})");
        assert!(
            !viewer_panel.is_visible(),
            "the viewer inspector starts closed (cycle {cycle})"
        );
        assert!(
            !button.has_css_class("properties-active"),
            "the button follows the viewer inspector"
        );
        button.emit_clicked();
        settle();
        assert!(
            viewer_panel.is_visible(),
            "the button opens the viewer inspector (cycle {cycle})"
        );
        assert!(button.has_css_class("properties-active"));
        assert!(
            split.shows_sidebar(),
            "the gallery inspector keeps its own state"
        );

        enter_immersive(&window);
        assert!(!viewer_panel.is_visible() && !split.shows_sidebar());
        transitions.borrow_mut().clear();
        enter_immersive(&window);
        assert!(
            viewer_panel.is_visible(),
            "leaving Immersive Mode resumes the viewer inspector"
        );
        assert!(split.shows_sidebar());

        close_lightbox(&lightbox);
        assert!(!lightbox.is_visible(), "the viewer closed (cycle {cycle})");
        assert!(
            !viewer_panel.is_visible(),
            "closing the viewer hides its inspector"
        );
        assert!(
            split.shows_sidebar(),
            "closing the viewer keeps the gallery inspector"
        );
        assert!(
            button.has_css_class("properties-active"),
            "the button follows the gallery inspector"
        );
    }

    // Leaving the Photos page closes the gallery inspector for good.
    let stack = descendants(&root)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Stack>().ok())
        .find(|stack| {
            stack.child_by_name("photos").is_some() && stack.child_by_name("albums").is_some()
        })
        .expect("main stack missing");
    stack.set_visible_child_name("albums");
    settle();
    assert!(!split.shows_sidebar(), "an index page closes the inspector");
    stack.set_visible_child_name("photos");
    settle();
    assert!(
        !split.shows_sidebar(),
        "returning to Photos keeps the inspector closed"
    );
    assert!(!button.has_css_class("properties-active"));
    transitions.borrow_mut().clear();
    enter_immersive(&window);
    enter_immersive(&window);
    assert_eq!(
        transitions.borrow().as_slice(),
        &[],
        "Immersive Mode never flashes a closed inspector"
    );
    assert!(
        !split.shows_sidebar(),
        "Immersive Mode does not reopen a closed inspector"
    );
    button.emit_clicked();
    settle();
    assert!(split.shows_sidebar(), "the inspector reopens on request");
    window.close();
    settle();
}

fn widget_with_class(root: &gtk::Widget, class: &str) -> gtk::Widget {
    descendants(root)
        .into_iter()
        .find(|widget| widget.has_css_class(class))
        .unwrap_or_else(|| panic!("no widget with .{class}"))
}

fn main_stack(root: &gtk::Widget) -> gtk::Stack {
    descendants(root)
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Stack>().ok())
        .find(|stack| {
            stack.child_by_name("photos").is_some() && stack.child_by_name("albums").is_some()
        })
        .expect("main stack missing")
}

/// Candidate 24's bug: the filter panel was open in All Photos, Immersive
/// Mode began, the Albums home closed the panel's toggle, Immersive Mode
/// ended. The panel must follow its toggle, not what it showed on entry.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn leaving_immersive_shows_the_metadata_panel_only_when_toggled() {
    let (window, _) = immersive_window(false, "grid");
    let root = window.clone().upcast::<gtk::Widget>();
    let toggle = widget_with_class(&root, "metadata-filter-toggle")
        .downcast::<gtk::ToggleButton>()
        .unwrap();
    let panel = widget_with_class(&root, "metadata-filter-panel");
    let stack = main_stack(&root);

    toggle.set_active(true);
    settle();
    assert!(
        panel.is_visible(),
        "the Filters toggle opens the panel in All Photos"
    );

    // Every show/hide of the panel while Immersive Mode is entered and left.
    let transitions: Rc<RefCell<Vec<bool>>> = Rc::default();
    {
        let transitions = transitions.clone();
        panel
            .connect_visible_notify(move |panel| transitions.borrow_mut().push(panel.is_visible()));
    }
    enter_immersive(&window);
    assert!(!panel.is_visible(), "Immersive Mode hides the panel");
    assert_eq!(
        transitions.borrow().as_slice(),
        &[false],
        "one hide on entry, no flash"
    );
    enter_immersive(&window);
    assert!(
        panel.is_visible() && toggle.is_active(),
        "leaving resumes an open panel"
    );

    enter_immersive(&window);
    stack.set_visible_child_name("albums");
    settle();
    assert!(
        !toggle.is_active(),
        "the Albums home closes an unpinned panel"
    );
    assert!(!panel.is_visible());
    enter_immersive(&window);
    assert_eq!(
        stack.visible_child_name().as_deref(),
        Some("albums"),
        "Immersive Mode left on the Albums home"
    );
    assert!(
        !panel.is_visible(),
        "leaving Immersive Mode must not show a panel whose toggle is off"
    );
    window.close();
    settle();
}

/// Press `key` as GTK's capture phase would deliver it: the window's key
/// controllers in order, then the viewer's, until one handles it.
fn press_key(
    window: &adw::ApplicationWindow,
    viewer: &gtk::Widget,
    key: gtk::gdk::Key,
    mods: gtk::gdk::ModifierType,
) {
    for widget in [window.upcast_ref::<gtk::Widget>(), viewer] {
        let controllers = widget.observe_controllers();
        for index in 0..controllers.n_items() {
            let Some(controller) = controllers
                .item(index)
                .and_downcast::<gtk::EventControllerKey>()
            else {
                continue;
            };
            if controller.propagation_phase() != gtk::PropagationPhase::Capture {
                continue;
            }
            let handled: bool = controller.emit_by_name(
                "key-pressed",
                &[
                    &gtk::glib::translate::IntoGlib::into_glib(key),
                    &0_u32,
                    &mods,
                ],
            );
            if handled {
                settle();
                return;
            }
        }
    }
    settle();
}

/// Candidate 23's bug: the viewer's arrow keys ignored modifiers, so
/// Alt+Left (or Ctrl+Right) changed the photo.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn viewer_arrows_with_a_modifier_keep_the_photo() {
    let window = properties_window(6);
    let root = window.clone().upcast::<gtk::Widget>();
    let split = properties_split(&root);
    let button = properties_button(&root);
    let grid = photo_grid(&root);
    let viewer_panel = lightbox_properties_panel(&root, &split);
    let shown = select_grid_photo(&grid, 2);
    grid.emit_by_name::<()>("activate", &[&2_u32]);
    settle();
    settle();
    let viewer = lightbox_root(&root);
    assert!(viewer.is_visible(), "the viewer opened");
    button.emit_clicked();
    settle();
    assert!(
        shows_file_name(&viewer_panel, &shown),
        "the viewer shows {shown}"
    );

    for (key, mods) in [
        (gtk::gdk::Key::Left, gtk::gdk::ModifierType::ALT_MASK),
        (gtk::gdk::Key::Right, gtk::gdk::ModifierType::ALT_MASK),
        (gtk::gdk::Key::Right, gtk::gdk::ModifierType::CONTROL_MASK),
        (gtk::gdk::Key::Left, gtk::gdk::ModifierType::SUPER_MASK),
    ] {
        press_key(&window, &viewer, key, mods);
        settle();
        assert!(
            shows_file_name(&viewer_panel, &shown),
            "{mods:?}+{key:?} must not change the photo"
        );
    }
    press_key(
        &window,
        &viewer,
        gtk::gdk::Key::Right,
        gtk::gdk::ModifierType::empty(),
    );
    settle();
    assert!(
        !shows_file_name(&viewer_panel, &shown),
        "plain Right still changes the photo"
    );
    window.close();
    settle();
}

/// A library photo edited from the viewer: closing the editor (here with
/// the InfoBar Edit toggle; Back and Done share its close) returns to the
/// viewer on the same photo, not to the gallery.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn closing_the_editor_returns_a_library_photo_to_the_viewer() {
    let window = properties_window(6);
    let root = window.clone().upcast::<gtk::Widget>();
    let split = properties_split(&root);
    let button = properties_button(&root);
    let grid = photo_grid(&root);
    let viewer_panel = lightbox_properties_panel(&root, &split);
    let stack = main_stack(&root);
    let shown = select_grid_photo(&grid, 2);
    grid.emit_by_name::<()>("activate", &[&2_u32]);
    settle();
    settle();
    let viewer = lightbox_root(&root);
    assert!(viewer.is_visible(), "the viewer opened");
    button.emit_clicked();
    settle();
    assert!(
        shows_file_name(&viewer_panel, &shown),
        "the viewer shows {shown}"
    );
    let edit = || {
        descendants(&root)
            .into_iter()
            .find(|widget| {
                widget.is::<gtk::Button>()
                    && widget.is_drawable()
                    && widget.tooltip_text().as_deref() == Some("Photo editor (Shift+E)")
            })
            .and_downcast::<gtk::Button>()
            .expect("Edit button missing")
    };
    edit().emit_clicked();
    settle();
    settle();
    assert_eq!(
        stack.visible_child_name().as_deref(),
        Some("edit"),
        "the editor opened"
    );
    assert!(!viewer.is_visible(), "the viewer handed over to the editor");
    edit().emit_clicked();
    settle();
    settle();
    assert!(
        viewer.is_visible(),
        "closing the editor must return to the viewer, not the gallery"
    );
    assert_eq!(stack.visible_child_name().as_deref(), Some("photos"));
    assert!(
        shows_file_name(&viewer_panel, &shown),
        "the viewer is back on {shown}"
    );
    window.close();
    settle();
}

/// Opening or closing the editor, or switching the sidebar, never leaves the
/// keyboard in the search field, where the next key would be typed as a search.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn the_editor_and_the_sidebar_leave_the_search_field_alone() {
    let window = properties_window(6);
    let root = window.clone().upcast::<gtk::Widget>();
    let grid = photo_grid(&root);
    let stack = main_stack(&root);
    let press_edit = || {
        descendants(&root)
            .into_iter()
            .find(|widget| {
                widget.is::<gtk::Button>()
                    && widget.is_drawable()
                    && widget.tooltip_text().as_deref() == Some("Photo editor (Shift+E)")
            })
            .and_downcast::<gtk::Button>()
            .expect("Edit button missing")
            .emit_clicked();
        settle();
        settle();
    };
    let mut wrong = Vec::new();
    let mut check = |when: &str| {
        let focus = gtk::prelude::RootExt::focus(&window);
        let searching = focus.as_ref().is_some_and(|focus| {
            focus.is::<gtk::SearchEntry>()
                || focus.ancestor(gtk::SearchEntry::static_type()).is_some()
        });
        let name = focus.map(|focus| focus.type_().name().to_owned());
        eprintln!("FOCUS {when}: {name:?} searching={searching}");
        if searching {
            wrong.push(when.to_owned());
        }
    };
    select_grid_photo(&grid, 2);
    grid.grab_focus();
    settle();
    check("gallery");
    press_edit();
    assert_eq!(stack.visible_child_name().as_deref(), Some("edit"));
    check("editor from the gallery");
    press_edit();
    check("back in the gallery");

    grid.emit_by_name::<()>("activate", &[&2_u32]);
    settle();
    settle();
    check("viewer");
    press_edit();
    assert_eq!(stack.visible_child_name().as_deref(), Some("edit"));
    check("editor from the viewer");
    press_edit();
    check("back in the viewer");

    // A click gives a button the keyboard before it runs, unless the button
    // declines it; the sidebar's buttons then leave with their panel.
    for (start, tooltip) in [
        ("viewer", "Toggle compact sidebar"),
        ("viewer", "Show full sidebar"),
        ("viewer", "Hide sidebar"),
        ("viewer", "Show sidebar"),
        ("button", "Toggle compact sidebar"),
        ("button", "Show full sidebar"),
        ("button", "Hide sidebar"),
        ("button", "Show sidebar"),
    ] {
        let button = button_with_tooltip(&root, tooltip);
        // "button": reached with Tab and pressed from the keyboard.
        if start == "button" || button.gets_focus_on_click() {
            button.grab_focus();
        }
        button.emit_clicked();
        settle();
        check(&format!("{tooltip} ({start})"));
    }
    assert!(
        wrong.is_empty(),
        "the search field took the keyboard: {wrong:?}"
    );
    window.close();
    settle();
}

/// The search field rests while the editor covers the gallery, and one
/// Escape leaves it even while it shows suggestions.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn the_search_field_rests_in_the_editor_and_escape_leaves_it() {
    use gtk::gdk::{Key, ModifierType};
    let window = properties_window(6);
    let root = window.clone().upcast::<gtk::Widget>();
    let grid = photo_grid(&root);
    let viewer = lightbox_root(&root);
    let search = descendants(&root)
        .into_iter()
        .find(|widget| widget.has_css_class("unified-search-entry"))
        .and_downcast::<gtk::SearchEntry>()
        .unwrap();
    let typing =
        || gtk::prelude::RootExt::focus(&window).is_some_and(|focus| focus.is_ancestor(&search));
    let find = || press_key(&window, &viewer, Key::f, ModifierType::CONTROL_MASK);

    find();
    assert!(typing(), "Ctrl+F searches the gallery");
    search.set_text("prop");
    settle();
    let popup = descendants(search.upcast_ref())
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk::Popover>().ok())
        .unwrap();
    assert!(popup.is_visible(), "the folder is suggested");
    let controllers = search.observe_controllers();
    let handled = (0..controllers.n_items())
        .filter_map(|index| {
            controllers
                .item(index)
                .and_downcast::<gtk::EventControllerKey>()
        })
        .any(|keys| {
            keys.emit_by_name::<bool>(
                "key-pressed",
                &[
                    &gtk::glib::translate::IntoGlib::into_glib(Key::Escape),
                    &0_u32,
                    &ModifierType::empty(),
                ],
            )
        });
    settle();
    assert!(handled && !popup.is_visible());
    assert_eq!(search.text(), "");
    assert!(!typing(), "one Escape leaves the field");

    select_grid_photo(&grid, 2);
    let edit = || {
        button_with_tooltip(&root, "Photo editor (Shift+E)").emit_clicked();
        settle();
        settle();
    };
    edit();
    assert_eq!(
        main_stack(&root).visible_child_name().as_deref(),
        Some("edit")
    );
    find();
    assert!(!search.is_sensitive() && !typing(), "no search in Edit");
    edit();
    find();
    assert!(typing(), "searching works again after Edit");
    window.close();
    settle();
}

/// Issue #316: the Shift keys do what the bottom bar's buttons do, in the
/// real window: favourite, open and close the editor, undo and redo in it,
/// zoom the viewer and open Settings. The plain keys do not.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn shift_keys_run_the_photo_actions() {
    use gtk::gdk::{Key, ModifierType};
    const NONE: ModifierType = ModifierType::empty();
    const SHIFT: ModifierType = ModifierType::SHIFT_MASK;
    const CTRL: ModifierType = ModifierType::CONTROL_MASK;
    let (window, path) = properties_window_on(false, 6);
    let root = window.clone().upcast::<gtk::Widget>();
    let grid = photo_grid(&root);
    let stack = main_stack(&root);
    select_grid_photo(&grid, 2);
    grid.emit_by_name::<()>("activate", &[&2_u32]);
    settle();
    settle();
    let viewer = lightbox_root(&root);
    assert!(viewer.is_visible(), "the viewer opened");
    let press = |key, mods| {
        press_key(&window, &viewer, key, mods);
        settle();
        settle();
    };

    let favourites = || -> i64 {
        rusqlite::Connection::open(&path)
            .unwrap()
            .query_row("SELECT count(*) FROM photos WHERE favorite", [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    press(Key::f, NONE);
    assert_eq!(favourites(), 0, "plain f is a search");
    press(Key::F, SHIFT);
    assert_eq!(favourites(), 1);

    let photo_width = || {
        descendants(&viewer)
            .into_iter()
            .filter(|widget| widget.is::<gtk::Picture>())
            .map(|picture| picture.width_request())
            .max()
            .unwrap()
    };
    let fit = photo_width();
    press(Key::plus, NONE);
    assert_eq!(photo_width(), fit, "plain + is typing");
    press(Key::plus, SHIFT);
    let zoomed = photo_width();
    assert!(zoomed > fit, "Shift++ zooms in: {fit} -> {zoomed}");
    press(Key::underscore, SHIFT);
    assert!(photo_width() < zoomed, "Shift+- zooms out");

    press(Key::E, SHIFT);
    assert_eq!(stack.visible_child_name().as_deref(), Some("edit"));
    let page = stack.visible_child().unwrap();
    let undo = descendants(&page)
        .into_iter()
        .find(|widget| widget.tooltip_text().as_deref() == Some("Undo (Ctrl+Z)"))
        .expect("the editor's Undo button");
    let slider = descendants(&page)
        .into_iter()
        .filter(|widget| widget.is_drawable() && widget.is_sensitive())
        .find_map(|widget| widget.downcast::<gtk::Scale>().ok())
        .expect("an adjustment slider");
    let before = slider.value();
    slider.set_value(slider.adjustment().upper());
    settle();
    assert!(undo.is_sensitive(), "the slider made an undo step");
    press(Key::z, CTRL);
    assert_eq!(slider.value(), before, "Ctrl+Z undoes it");
    press(Key::y, CTRL);
    assert_ne!(slider.value(), before, "Ctrl+Y brings it back");
    press(Key::z, CTRL);
    press(Key::E, SHIFT);
    assert_eq!(stack.visible_child_name().as_deref(), Some("photos"));

    press(Key::S, SHIFT);
    let settings = gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
        .find(|window| window.title().as_deref() == Some("Settings"))
        .expect("Shift+S opens Settings");
    assert!(settings.is_visible());
    settings.close();
    window.close();
    settle();
}

/// Issue #268: a search typed over the viewer and left half way is cleared
/// when the viewer closes, so the grid does not come back on partial results.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn closing_the_viewer_clears_a_half_typed_search() {
    let window = properties_window(6);
    let root = window.clone().upcast::<gtk::Widget>();
    let grid = photo_grid(&root);
    let search = descendants(&root)
        .into_iter()
        .find(|widget| widget.has_css_class("unified-search-entry"))
        .and_downcast::<gtk::SearchEntry>()
        .expect("search entry missing");

    grid.emit_by_name::<()>("activate", &[&2_u32]);
    settle();
    settle();
    let lightbox = lightbox_root(&root);
    assert!(lightbox.is_visible(), "the viewer opened");

    search.set_text("pho");
    pump_for(Duration::from_millis(400));
    assert!(lightbox.is_visible(), "searching keeps the viewer open");

    close_lightbox(&lightbox);
    pump_for(Duration::from_millis(600));
    assert!(!lightbox.is_visible(), "the viewer closed");
    assert_eq!(
        search.text(),
        "",
        "closing the viewer clears the half-typed search"
    );
    window.close();
}

/// The editor's photostrip: a click saves the open photo's edit, only when
/// it changed, and edits the clicked photo on the same tab.
fn the_editor_moves_through_the_strip(edited: bool, from_viewer: bool) {
    let (window, database) = properties_window_on(edited, 6);
    let root = window.clone().upcast::<gtk::Widget>();
    let grid = photo_grid(&root);
    let stack = main_stack(&root);
    let name = select_grid_photo(&grid, 2);
    let library = db::open(&database).unwrap();
    let recipes = || -> Vec<(String, String)> {
        let mut rows = library
            .prepare("SELECT path, edit_recipe FROM photos ORDER BY id")
            .unwrap();
        let rows = rows
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        rows.map(Result::unwrap).collect()
    };
    let recipe = |name: &str| {
        let suffix = format!("/{name}");
        let rows = recipes();
        rows.into_iter()
            .find(|(path, _)| path.ends_with(&suffix))
            .unwrap()
            .1
    };
    if from_viewer {
        grid.emit_by_name::<()>("activate", &[&2_u32]);
        settle();
        settle();
        assert!(lightbox_root(&root).is_visible());
    }
    let button = |tooltip: &str| {
        let found = descendants(&root).into_iter().find(|widget| {
            widget.is_drawable() && widget.tooltip_text().as_deref() == Some(tooltip)
        });
        found.and_downcast::<gtk::Button>().expect("button missing")
    };
    button("Photo editor (Shift+E)").emit_clicked();
    settle();
    settle();
    assert_eq!(stack.visible_child_name().as_deref(), Some("edit"));
    let page = stack.visible_child().unwrap();
    let track = descendants(&page)
        .into_iter()
        .find_map(|widget| widget.downcast::<crate::photostrip::Track>().ok())
        .expect("the editor has a strip");
    assert!(track.is_mapped());
    assert_eq!((track.photo_count(), track.shown().0), (6, 2));
    let click = |index: usize| {
        let controllers = track.observe_controllers();
        let gesture = (0..controllers.n_items())
            .find_map(|at| controllers.item(at).and_downcast::<gtk::GestureClick>())
            .unwrap();
        let (left, width) = track.cell(index);
        let x = left + width / 2.0;
        gesture.emit_by_name::<()>("released", &[&1_i32, &x, &20.0_f64]);
        settle();
        settle();
    };
    let tab = |label: &str| {
        let found = descendants(&page).into_iter().find(|widget| {
            widget
                .downcast_ref::<gtk::ToggleButton>()
                .is_some_and(|tab| tab.label().as_deref() == Some(label))
        });
        found.and_downcast::<gtk::ToggleButton>().unwrap()
    };
    let slider = || {
        let found = descendants(&page)
            .into_iter()
            .find(|widget| widget.is::<gtk::Scale>() && widget.is_drawable());
        found.and_downcast::<gtk::Scale>().expect("a tool slider")
    };
    let model = grid.model().unwrap();
    let names: Vec<String> = (0..model.n_items())
        .map(|at| {
            let photo = model
                .item(at)
                .and_downcast::<crate::photo_object::PhotoObject>();
            photo.unwrap().filename()
        })
        .collect();
    assert_eq!(names[2], name);
    let before = recipes();
    let shows = |name: &str| shows_file_name(&root, name);

    // Only looking: nothing is written.
    tab("Filters").set_active(true);
    click(3);
    assert_eq!(track.shown().0, 3, "the strip is on the clicked photo");
    assert!(tab("Filters").is_active(), "the tab stays");
    assert_eq!(recipes(), before, "browsing saves nothing");
    assert!(shows(&names[3]), "the InfoBar follows the photo");

    // An edit is saved by moving on, on its own photo.
    tab("Tools").set_active(true);
    settle();
    slider().set_value(slider().adjustment().upper() / 2.0);
    settle();
    click(4);
    assert_ne!(recipe(&names[3]), before[0].1, "the edit was saved");
    assert_eq!(track.shown().0, 4);
    let changed = recipes()
        .iter()
        .zip(&before)
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(changed, 1, "and nothing else");
    if !edited {
        assert_eq!(slider().value(), 0.0, "the next photo has its own edit");
    }
    assert!(shows(&names[4]), "the InfoBar still follows after a save");

    // Stars go to the photo being edited.
    // In the InfoBar's closed popover; the last, after Compare's own stars.
    let star = descendants(&root)
        .into_iter()
        .filter(|widget| widget.tooltip_text().as_deref() == Some("Rate 4 of 5"))
        .last();
    let star = star.and_downcast::<gtk::Button>().expect("star missing");
    star.emit_clicked();
    settle();
    let rated: String = library
        .query_row("SELECT path FROM photos WHERE rating=4", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(rated.ends_with(&format!("/{}", names[4])), "{rated}");

    // Crop: the tab stays, and a photo that cannot be saved stays open.
    tab("Crop").set_active(true);
    click(1);
    assert!(tab("Crop").is_active());
    assert_eq!(track.shown().0, 1);
    if let Ok(folder) = std::env::var("PIC_TEST_ARTIFACTS") {
        let paintable = gtk::WidgetPaintable::new(Some(&window));
        let snapshot = gtk::Snapshot::new();
        let (width, height) = (f64::from(window.width()), f64::from(window.height()));
        paintable.snapshot(&snapshot, width, height);
        let renderer = window.renderer().unwrap();
        let picture = renderer.render_texture(snapshot.to_node().unwrap(), None);
        let _ = picture.save_to_png(format!("{folder}/edit-strip-{edited}.png"));
    }
    tab("Tools").set_active(true);
    settle();
    slider().set_value(slider().adjustment().upper() / 2.0);
    settle();
    library
        .execute_batch(
            "CREATE TRIGGER full BEFORE UPDATE OF edit_recipe ON photos
             BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .unwrap();
    let kept = slider().value();
    click(5);
    assert_eq!(track.shown().0, 1, "not saved: the photo stays open");
    assert_eq!(slider().value(), kept, "with its edit");
    library.execute_batch("DROP TRIGGER full").unwrap();
    click(5);
    assert_eq!(track.shown().0, 5);
    assert_ne!(recipe(&names[1]), before[0].1);

    // The InfoBar's button shows and hides the strip.
    let strip_button = descendants(&root)
        .into_iter()
        .find(|widget| widget.tooltip_text().as_deref() == Some("Photostrip (Shift+T)"))
        .and_downcast::<gtk::ToggleButton>()
        .expect("strip button missing");
    assert!(strip_button.is_mapped() && strip_button.is_active());
    strip_button.emit_clicked();
    settle(); // It slides away.
    assert!(!track.is_mapped() && !strip_button.is_active());
    strip_button.emit_clicked();
    settle();
    assert!(track.is_mapped() && strip_button.is_active());
    // Shift+T is the shared switch; closing goes back on the last photo.
    crate::photostrip::apply(false);
    settle();
    assert!(!track.is_mapped());
    crate::photostrip::apply(true);
    button("Photo editor (Shift+E)").emit_clicked();
    settle();
    settle();
    assert_eq!(stack.visible_child_name().as_deref(), Some("photos"));
    assert_eq!(lightbox_root(&root).is_visible(), from_viewer);
    assert!(shows(&names[5]), "back on the photo edited last");
    assert_eq!(
        strip_button.get_visible(),
        from_viewer,
        "the gallery has no strip"
    );
    if from_viewer {
        press_key(
            &window,
            &lightbox_root(&root),
            gtk::gdk::Key::C,
            gtk::gdk::ModifierType::SHIFT_MASK,
        );
        settle();
        settle();
        let compare = descendants(&root)
            .into_iter()
            .filter(|widget| widget.is_mapped())
            .find_map(|widget| widget.downcast::<crate::photostrip::Track>().ok())
            .expect("Compare's strip");
        assert!(compare != track && strip_button.is_mapped());
        strip_button.emit_clicked();
        settle();
        assert!(!compare.is_mapped());
        strip_button.emit_clicked();
        assert!(compare.is_mapped());
        if let Ok(folder) = std::env::var("PIC_TEST_ARTIFACTS") {
            settle();
            let paintable = gtk::WidgetPaintable::new(Some(&window));
            let snapshot = gtk::Snapshot::new();
            let (width, height) = (f64::from(window.width()), f64::from(window.height()));
            paintable.snapshot(&snapshot, width, height);
            let renderer = window.renderer().unwrap();
            let picture = renderer.render_texture(snapshot.to_node().unwrap(), None);
            let _ = picture.save_to_png(format!("{folder}/strip-button.png"));
        }
    }
    window.close();
    settle();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn the_edit_strip_saves_and_keeps_the_tab_from_the_viewer() {
    the_editor_moves_through_the_strip(false, true);
}

/// Every save rebuilds the filtered gallery behind the editor.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn the_edit_strip_saves_and_keeps_the_tab_from_a_filtered_gallery() {
    the_editor_moves_through_the_strip(true, false);
}

/// Issue #315: the header's Filters button opens the panel above the photo,
/// and what is filtered there is what the viewer browses.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn the_filter_panel_opens_in_the_viewer_and_filters_it() {
    let (window, database) = properties_window_on(false, 6);
    db::open(&database)
        .unwrap()
        .execute("UPDATE photos SET camera='Nikon' WHERE id>=4", [])
        .unwrap();
    let root = window.clone().upcast::<gtk::Widget>();
    let grid = photo_grid(&root);
    let toggle = widget_with_class(&root, "metadata-filter-toggle");
    let toggle = toggle.downcast::<gtk::ToggleButton>().unwrap();
    let panel = widget_with_class(&root, "metadata-filter-panel");
    // Open in the gallery: the viewer still opens on the whole space.
    toggle.emit_clicked();
    settle();
    assert!(panel.is_mapped());
    grid.emit_by_name::<()>("activate", &[&2_u32]);
    settle();
    settle();
    let viewer = lightbox_root(&root);
    let surface = viewer.parent().unwrap();
    let top = || viewer.compute_bounds(&surface).unwrap().y();
    assert!(viewer.is_visible());
    assert!(toggle.is_drawable() && !toggle.is_active());
    assert!(!panel.is_visible());
    assert_eq!(top(), 0.0, "the photo has the whole space");

    toggle.emit_clicked();
    settle();
    assert!(panel.is_mapped() && viewer.is_visible());
    assert!(panel.height() > 0);
    assert_eq!(top(), panel.height() as f32, "the viewer starts under it");
    let all = descendants(&panel)
        .into_iter()
        .find(|widget| widget.tooltip_text().as_deref() == Some("Show all metadata columns"));
    all.and_downcast::<gtk::ToggleButton>()
        .unwrap()
        .set_active(true);
    pump_for(Duration::from_millis(1500));
    assert_eq!(top(), panel.height() as f32, "also when the panel grows");

    let track = descendants(&surface)
        .into_iter()
        .filter(|widget| widget.is_mapped())
        .find_map(|widget| widget.downcast::<crate::photostrip::Track>().ok())
        .expect("the viewer's strip");
    assert_eq!(track.photo_count(), 6);
    let nikon = descendants(&panel).into_iter().find(|widget| {
        widget
            .downcast_ref::<gtk::CheckButton>()
            .and_then(|check| check.label())
            .is_some_and(|label| label.starts_with("nikon"))
    });
    let nikon = nikon.and_downcast::<gtk::CheckButton>().unwrap_or_else(|| {
        let labels = descendants(&panel).into_iter();
        let labels = labels.filter_map(|it| it.downcast::<gtk::CheckButton>().ok()?.label());
        panic!("no camera to pick in {:?}", labels.collect::<Vec<_>>())
    });
    nikon.set_active(true);
    pump_for(Duration::from_millis(1500));
    assert!(viewer.is_visible());
    assert_eq!(
        track.photo_count(),
        3,
        "the viewer browses what is filtered"
    );
    if let Ok(folder) = std::env::var("PIC_TEST_ARTIFACTS") {
        let paintable = gtk::WidgetPaintable::new(Some(&window));
        let snapshot = gtk::Snapshot::new();
        let (width, height) = (f64::from(window.width()), f64::from(window.height()));
        paintable.snapshot(&snapshot, width, height);
        let renderer = window.renderer().unwrap();
        let picture = renderer.render_texture(snapshot.to_node().unwrap(), None);
        let _ = picture.save_to_png(format!("{folder}/viewer-filters.png"));
    }

    // Not pinned: gone when a photo opens again, though it was left open.
    let reopen = || {
        close_lightbox(&viewer);
        settle();
        assert!(!viewer.is_visible());
        assert!(
            toggle.is_active() && panel.is_mapped(),
            "open in the gallery"
        );
        grid.emit_by_name::<()>("activate", &[&0_u32]);
        settle();
        settle();
        assert!(viewer.is_visible());
    };
    reopen();
    assert!(!toggle.is_active() && !panel.is_visible());
    assert_eq!(top(), 0.0);
    // Pinned, in the viewer or in the gallery: it shows in both.
    let pin = widget_with_class(&root, "metadata-filter-pin");
    let pin = pin.downcast::<gtk::ToggleButton>().unwrap();
    toggle.emit_clicked();
    pin.set_active(true);
    settle();
    reopen();
    assert!(toggle.is_active() && panel.is_mapped());
    assert_eq!(top(), panel.height() as f32);
    // Unpinned in the viewer: it goes at once and stays away.
    pin.set_active(false);
    settle();
    assert!(!panel.is_visible());
    assert_eq!(top(), 0.0);
    // Also in the gallery it goes back to.
    close_lightbox(&viewer);
    settle();
    assert!(!viewer.is_visible());
    assert!(
        !toggle.is_active() && !panel.is_visible(),
        "unpinned in the viewer, back in the gallery"
    );
    window.close();
    settle();
}

/// The window's file drop area took a dragged toolbar row for files and kept
/// that drag after the row was dropped, so GTK warned about the next one.
#[test]
#[ignore = "moves the pointer: needs xdotool, a private Xvfb display and PIC_PRIVATE_DISPLAY=1"]
fn dragging_customise_rows_leaves_the_file_drop_area_alone() {
    let mouse = crate::grid::photo_drag_tests::Pointer::private();
    let window = properties_window(3);
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        // A Wayland window does not know where it is: make that the corner.
        window.maximize();
    }
    settle();
    let drop_area = window
        .observe_controllers()
        .iter::<gtk::glib::Object>()
        .find_map(|controller| controller.unwrap().downcast::<gtk::DropTarget>().ok())
        .expect("the window takes files");
    let labelled = |text: &str| {
        descendants(window.upcast_ref())
            .into_iter()
            .find(|widget| {
                widget
                    .downcast_ref::<gtk::Label>()
                    .is_some_and(|label| label.text() == text)
            })
            .unwrap_or_else(|| panic!("{text} is there"))
    };
    labelled("Customise…")
        .ancestor(gtk::Button::static_type())
        .and_downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    settle();
    settle();
    let rows = || -> Vec<gtk::Widget> {
        descendants(window.upcast_ref())
            .into_iter()
            .filter(|widget| widget.has_css_class("toolbar-customise-row"))
            .collect()
    };
    // The middle of the handle of the row at `place`, `down` px lower.
    let point = |place: usize, down: f64| {
        let handle = rows()[place].first_child().unwrap();
        let bounds = handle.compute_bounds(&window).unwrap();
        let (left, top) = window.surface_transform();
        (
            (f64::from(bounds.x() + bounds.width() / 2.0) + left) as i32,
            (f64::from(bounds.y() + bounds.height() / 2.0) + down + top) as i32,
        )
    };
    // Mutter's virtual mouse only exists from its first event on.
    mouse.run("mousemove 5 5");
    let mut held = false;
    for (from, to, down) in [(1, 5, 8.0), (5, 2, -8.0)] {
        let moved = rows()[from].clone();
        let ((x, y), (to_x, to_y)) = (point(from, 0.0), point(to, down));
        let mut path = format!("mousemove {x} {y} sleep 0.1 mousedown 1 sleep 0.1");
        for step in 1..=12 {
            let part = |a: i32, b: i32| a + (b - a) * step / 12;
            path += &format!(" mousemove {} {} sleep 0.03", part(x, to_x), part(y, to_y));
        }
        mouse.run(&(path + " sleep 0.1 mouseup 1"));
        settle();
        assert!(rows()[to] == moved, "the row from {from} is at {to}");
        held |= drop_area.current_drop().is_some();
    }
    assert!(!held, "the file drop area kept the toolbar row");
    window.close();
}

/// Issue #316, with real key presses: digits rate in the gallery, after a
/// search left with Escape (the empty field kept focus and took them), in the
/// viewer and in the editor; Ctrl+C and Ctrl+V copy a photo's edits onto the
/// selected photos.
#[test]
#[ignore = "types with xdotool: needs a private Xvfb display and PIC_PRIVATE_DISPLAY=1"]
fn digits_rate_everywhere_and_ctrl_c_v_copies_edits() {
    assert!(std::env::var("PIC_PRIVATE_DISPLAY").is_ok_and(|value| value == "1"));
    let (window, path) = properties_window_on(false, 6);
    let root = window.clone().upcast::<gtk::Widget>();
    let grid = photo_grid(&root);
    let stack = main_stack(&root);
    let press = |key: &str| {
        let done = std::process::Command::new("xdotool")
            .args(["key", key])
            .status()
            .unwrap();
        assert!(done.success(), "xdotool key {key}");
        settle();
        settle();
    };
    let column = |name: &str| -> Vec<String> {
        let connection = rusqlite::Connection::open(&path).unwrap();
        let mut query = connection
            .prepare(&format!(
                "SELECT CAST(COALESCE({name}, '') AS TEXT) FROM photos ORDER BY id"
            ))
            .unwrap();
        let values = query.query_map([], |row| row.get(0)).unwrap();
        values.map(|value| value.unwrap()).collect()
    };
    let rated = |stars: &str| {
        column("rating")
            .iter()
            .filter(|rating| *rating == stars)
            .count()
    };

    select_grid_photo(&grid, 2);
    press("3");
    assert_eq!(rated("3"), 1, "gallery");
    press("i");
    press("Escape");
    select_grid_photo(&grid, 2);
    press("2");
    assert_eq!(rated("2"), 1, "after a search left with Escape");
    grid.emit_by_name::<()>("activate", &[&2_u32]);
    settle();
    settle();
    press("1");
    assert_eq!(rated("1"), 1, "viewer");
    press("shift+e");
    assert_eq!(stack.visible_child_name().as_deref(), Some("edit"));
    press("5");
    assert_eq!(rated("5"), 1, "editor");
    press("0");
    assert_eq!(rated("0"), 6, "0 clears");

    let slider = descendants(&stack.visible_child().unwrap())
        .into_iter()
        .filter(|widget| widget.is_drawable() && widget.is_sensitive())
        .find_map(|widget| widget.downcast::<gtk::Scale>().ok())
        .expect("an adjustment slider");
    slider.set_value(slider.adjustment().upper());
    settle();
    press("shift+e");
    press("ctrl+c");
    press("Escape");
    let edits = || {
        column("edit_recipe")
            .into_iter()
            .filter(|recipe| !crate::edit::EditRecipe::decode(recipe).is_default())
            .collect::<Vec<_>>()
    };
    assert_eq!(edits().len(), 1, "one photo is edited");
    let model = grid.model().unwrap();
    model.select_item(4, true);
    model.select_item(5, false);
    settle();
    press("ctrl+v");
    let pasted = edits();
    assert_eq!(pasted.len(), 3, "pasted onto both selected photos");
    assert!(pasted.iter().all(|recipe| *recipe == pasted[0]));
    window.close();
    settle();
}

/// Issue #316: a click on a photo leaves the search field, also in Honeycomb,
/// whose tiles take no focus: the next digit rates instead of being typed.
#[test]
#[ignore = "moves the pointer: needs xdotool, a private Xvfb display and PIC_PRIVATE_DISPLAY=1"]
fn a_click_on_a_honeycomb_photo_leaves_the_search_field() {
    assert!(std::env::var("PIC_PRIVATE_DISPLAY").is_ok_and(|value| value == "1"));
    let (window, path) = properties_window_on(false, 6);
    let root = window.clone().upcast::<gtk::Widget>();
    let xdotool = |arguments: &str| {
        let done = std::process::Command::new("xdotool")
            .args(arguments.split(' '))
            .status()
            .unwrap();
        assert!(done.success(), "xdotool {arguments}");
        settle();
        settle();
    };
    let search = descendants(&root)
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk::SearchEntry>().ok())
        .unwrap();
    // Grid to Photo Wall, Masonry and Honeycomb.
    for next in ["Photo Wall", "Masonry", "Honeycomb"] {
        let tooltip = format!("Switch to {next}");
        descendants(&root)
            .into_iter()
            .find(|widget| widget.tooltip_text().as_deref() == Some(tooltip.as_str()))
            .and_downcast::<gtk::Button>()
            .unwrap_or_else(|| panic!("no {tooltip} button"))
            .emit_clicked();
        settle();
        settle();
    }
    xdotool("key p h");
    assert_eq!(search.text(), "ph");
    settle();
    settle();
    let tile = descendants(&root)
        .into_iter()
        .find(|widget| widget.is_drawable() && widget.has_css_class("honeycomb-tile"))
        .expect("a honeycomb tile");
    let bounds = tile.compute_bounds(&root).unwrap();
    let x = (bounds.x() + bounds.width() / 2.0) as i32;
    let y = (bounds.y() + bounds.height() / 2.0) as i32;
    xdotool(&format!("mousemove {x} {y} click 1"));
    xdotool("key 3");
    assert_eq!(search.text(), "ph", "the digit is not typed");
    let rated: i64 = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row("SELECT count(*) FROM photos WHERE rating = 3", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rated, 1, "it rates the clicked photo");
    window.close();
    settle();
}

/// The Photo Wall lays itself out once per sidebar or Properties slide, at
/// the end, also when one starts while the other still runs.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn the_photo_wall_waits_for_every_slide_to_end() {
    let window = properties_window(200);
    gtk::Settings::default()
        .expect("a display is required")
        .set_gtk_enable_animations(true);
    let root = window.clone().upcast::<gtk::Widget>();
    let properties = properties_split(&root);
    let probe = unsafe {
        window
            .data::<library_settings::SwitchProbe>(library_settings::SWITCH_PROBE)
            .unwrap()
            .as_ref()
    };
    let gallery = probe.gallery.clone();
    gallery.set_layout(grid::PhotoLayout::PhotoWall);
    settle();
    settle();
    let widths = |ms: u64| {
        let context = glib::MainContext::default();
        let until = Instant::now() + Duration::from_millis(ms);
        let mut widths = vec![gallery.wall_width_for_tests()];
        while Instant::now() < until {
            while context.pending() {
                context.iteration(false);
                let width = gallery.wall_width_for_tests();
                if widths.last() != Some(&width) {
                    widths.push(width);
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        widths
    };
    let mut early = Vec::new();
    let mut check = |slide: &str, widths: Vec<i32>| {
        // Where it was, and where it ends.
        if widths.len() != 2 {
            early.push(format!("{slide}: {widths:?}"));
        }
    };

    let start = gallery.wall_width_for_tests();
    pin_button(&root).unwrap().emit_clicked();
    check("hide the sidebar", widths(1300));
    button_with_tooltip(&root, "Show sidebar").emit_clicked();
    check("show the sidebar", widths(1300));
    assert_eq!(gallery.wall_width_for_tests(), start, "back at its width");

    pin_button(&root).unwrap().emit_clicked();
    let mut both = widths(250);
    properties.set_show_sidebar(true);
    both.extend(widths(1500));
    both.dedup();
    check("Properties opens while the sidebar hides", both);
    properties.set_show_sidebar(false);
    let mut both = widths(250);
    button_with_tooltip(&root, "Show sidebar").emit_clicked();
    both.extend(widths(1500));
    both.dedup();
    check("the sidebar shows while Properties closes", both);
    assert_eq!(gallery.wall_width_for_tests(), start, "back at its width");
    assert!(early.is_empty(), "{early:#?}");
    window.close();
}
