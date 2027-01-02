use super::*;

#[test]
fn captures_preserve_png_and_survive_a_watcher_rescan() {
    let dir = std::env::temp_dir().join(glib::uuid_string_random());
    fs::create_dir(&dir).unwrap();
    let source = dir.join("portal #1.png");
    image::RgbaImage::from_pixel(17, 11, image::Rgba([28, 39, 55, 128]))
        .save(&source)
        .unwrap();
    let uri = gio::File::for_path(&source).uri();
    let folder = dir.join("Screenshots");
    let path = save(&uri, &folder, "2026-01-01 12-00-00").unwrap();
    let other = save(&uri, &folder, "2026-01-01 12-00-00").unwrap();
    assert_ne!(path, other);
    assert_eq!(fs::read(&path).unwrap(), fs::read(&source).unwrap());
    let database = dir.join("library.db");
    let connection = db::open(&database).unwrap();
    db::mark_import_root(&connection, dir.to_str().unwrap()).unwrap();
    let id = crate::scanner::index_saved_photo(&database, &path).unwrap();
    let photo = db::photo(&connection, id).unwrap().unwrap();
    assert_eq!((photo.width, photo.height), (Some(17), Some(11)));
    assert!(db::photo_by_path(&connection, other.to_str().unwrap())
        .unwrap()
        .is_none());
    let (tx, rx) = std::sync::mpsc::channel();
    let _scan = crate::scanner::spawn_scan_mode(
        folder.to_str().unwrap().into(),
        database.clone(),
        tx,
        false,
    );
    loop {
        if let crate::scanner::ScanEvent::Finished { failed, .. } =
            rx.recv_timeout(Duration::from_secs(15)).unwrap()
        {
            assert_eq!(failed, 0);
            break;
        }
    }
    assert_eq!(
        crate::scanner::index_saved_photo(&database, &path).unwrap(),
        id
    );
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM photos", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db::imported_root_paths(&connection).unwrap(),
        [dir.to_str().unwrap()]
    );
    drop(connection);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_capture_leaves_no_partial_png() {
    let dir = std::env::temp_dir().join(glib::uuid_string_random());
    fs::create_dir(&dir).unwrap();
    let source = dir.join("broken.png");
    fs::write(&source, b"\x89PNG\r\n\x1a\n").unwrap();
    assert!(save(&gio::File::for_path(source).uri(), &dir.join("out"), "test").is_err());
    assert!(!dir.join("out").exists());
    fs::remove_dir_all(dir).unwrap();
}

// Run alone with the ignored-test Xvfb flags, PIC_SCREENSHOT_TEST_DIR set to
// a new temporary directory, and XDG_CONFIG_HOME, XDG_DATA_HOME and
// XDG_CACHE_HOME under it. Never call a real portal or write real Pictures.
#[test]
#[ignore = "requires isolated Xvfb, D-Bus and XDG directories"]
fn interactive_screenshot_window() {
    use std::cell::Cell;
    let dir = PathBuf::from(std::env::var_os("PIC_SCREENSHOT_TEST_DIR").unwrap());
    let config = dirs::config_dir().unwrap();
    assert!(config.starts_with(&dir));
    fs::create_dir_all(&config).unwrap();
    let pictures = dir.join("Pictures");
    fs::write(
        config.join("user-dirs.dirs"),
        format!("XDG_PICTURES_DIR=\"{}\"\n", pictures.display()),
    )
    .unwrap();
    assert_eq!(dirs::picture_dir().unwrap(), pictures);
    let display = std::env::var("DISPLAY").unwrap();
    let private = gio::TestDBus::new(gio::TestDBusFlags::NONE);
    private.up();
    // GTK retains the shared bus until process exit. Let GTestDBus's child
    // watcher stop the isolated daemon then, without waiting for GTK refs.
    std::mem::forget(private);
    std::env::set_var("DISPLAY", display);
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
    let name = "org.freedesktop.portal.Desktop";
    let acquired = bus
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            Some(&(name, 4u32).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            1000,
            gio::Cancellable::NONE,
        )
        .unwrap();
    assert_eq!(acquired.child_get::<u32>(0), 1);
    let source = dir.join("desktop.png");
    image::RgbImage::new(320, 240).save(&source).unwrap();
    let uri = gio::File::for_path(&source).uri();
    let interface = gio::DBusNodeInfo::for_xml(r#"<node><interface name="org.freedesktop.portal.Screenshot">
    <property name="version" type="u" access="read"/>
    <method name="Screenshot"><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
    </interface></node>"#).unwrap().interfaces()[0].clone();
    let state = Rc::new(Cell::new(1u32));
    let interactive = Rc::new(Cell::new(false));
    let _registration = bus
        .register_object("/org/freedesktop/portal/desktop", &interface)
        .property(|_, _, _, _, _| 2u32.to_variant())
        .method_call({
            let state = state.clone();
            let interactive = interactive.clone();
            move |bus, sender, _, _, _, params, invocation| {
                let opts = glib::VariantDict::new(Some(&params.child_value(1)));
                interactive.set(opts.lookup::<bool>("interactive").unwrap() == Some(true));
                let token = opts.lookup::<String>("handle_token").unwrap().unwrap();
                let id = sender.unwrap().trim_start_matches(':').replace('.', "_");
                let path = format!("/org/freedesktop/portal/desktop/request/{id}/{token}");
                let results = glib::VariantDict::new(None);
                results.insert("uri", uri.as_str());
                let reply =
                    glib::Variant::tuple_from_iter([state.get().to_variant(), results.end()]);
                // Deliberately race the method reply.
                bus.emit_signal(
                    sender,
                    &path,
                    "org.freedesktop.portal.Request",
                    "Response",
                    Some(&reply),
                )
                .unwrap();
                invocation.return_value(Some(
                    &(glib::variant::ObjectPath::try_from(path).unwrap(),).to_variant(),
                ));
            }
        })
        .build()
        .unwrap();
    libadwaita::init().unwrap();
    let app = libadwaita::Application::builder()
        .application_id("io.pic.ScreenshotTest")
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let database = dir.join("library.db");
    let connection = db::open(&database).unwrap();
    use crate::window::session_state::{record, SessionChange};
    record(
        &connection,
        SessionChange::View(crate::sidebar::SidebarFilter::All),
    )
    .unwrap();
    let window = crate::window::build(&app, connection);
    window.present();
    fn find(root: &gtk::Widget, test: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
        if test(root) {
            return Some(root.clone());
        }
        std::iter::successors(root.first_child(), |c| c.next_sibling()).find_map(|c| find(&c, test))
    }
    #[track_caller]
    fn wait(test: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while !test() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timed out waiting for GTK"
            );
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let root = window.upcast_ref::<gtk::Widget>();
    let more = find(root, &|w| w.has_css_class("photo-actions-overflow"))
        .and_downcast::<gtk::MenuButton>()
        .unwrap();
    wait(|| more.is_mapped() && more.width() > 0);
    let ready = std::time::Instant::now();
    wait(|| ready.elapsed() > Duration::from_millis(800));
    let capture = find(root, &|w| {
        w.tooltip_text().as_deref() == Some("Take Screenshot…")
    })
    .and_downcast::<gtk::Button>()
    .unwrap();
    let take = |label: &str, include: bool| {
        wait(|| more.is_mapped() && more.width() > 0);
        more.popup();
        wait(|| capture.is_mapped());
        capture.emit_clicked();
        let choice = || {
            find(root, &|w| {
                w.is_mapped()
                    && w.downcast_ref::<gtk::Button>()
                        .is_some_and(|b| b.label().as_deref() == Some(label))
            })
        };
        wait(|| choice().is_some());
        let tick = find(root, &|w| {
            w.downcast_ref::<gtk::CheckButton>()
                .is_some_and(|b| b.label().as_deref() == Some("Include PIC"))
        })
        .and_downcast::<gtk::CheckButton>()
        .unwrap();
        tick.set_active(include);
        let hidden = Rc::new(Cell::new(false));
        let watch = window.connect_hide({
            let hidden = hidden.clone();
            move |_| hidden.set(true)
        });
        choice()
            .and_downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        wait(|| !capture.is_sensitive());
        wait(|| window.is_mapped() && capture.is_sensitive());
        assert_eq!(hidden.get(), !include, "PIC hides unless it is included");
        window.disconnect(watch);
        assert!(interactive.replace(false));
    };
    take("Now", false);
    assert!(!pictures.join("Screenshots").exists());
    state.set(2);
    let started = std::time::Instant::now();
    take("3 s", true);
    assert!(started.elapsed() >= Duration::from_secs(3));
    assert!(!pictures.join("Screenshots").exists());
    state.set(0);
    take("Now", false);
    wait(|| {
        find(root, &|w| {
            w.is_mapped() && w.has_css_class("pic-editor-draw-controls")
        })
        .is_some()
    });
    let file = fs::read_dir(pictures.join("Screenshots"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(db::photo_by_path(
        &db::open_existing(&database).unwrap(),
        file.to_str().unwrap()
    )
    .unwrap()
    .is_some());
    window.destroy();
}
