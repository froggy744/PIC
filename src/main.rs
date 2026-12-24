mod albums_view;
mod app_paths;
mod background_compute;
mod background_job;
mod card_copy;
mod collage;
mod coverflow;
mod css;
mod csv_file;
mod db;
mod delete_setting;
mod develop;
mod diagnostics;
mod duplicate_files;
mod edit;
mod full_resolution;
mod grid;
mod image_format;
mod infobar;
mod library_home;
mod lightbox;
mod metadata_index;
mod nav_transition_trace;
mod navigator;
#[cfg(target_os = "linux")]
mod network_picker;
#[cfg(target_os = "linux")]
mod network_shares;
mod operation_outcome;
mod photo_capabilities;
mod photo_loading;
mod photo_metadata;
mod photo_object;
mod photo_texture;
mod photostrip;
mod platform;
#[cfg(target_os = "linux")]
mod private_nfs;
#[cfg(target_os = "linux")]
mod private_smb;
mod save_dialog;
mod scanner;
mod screensaver;
mod scroll_trace;
mod sd_import;
mod settings;
mod sidebar;
mod similar;
mod source;
mod startup_trace;
mod thumbnail;
mod thumbnail_display;
mod thumbnail_trace;
mod toolbar_action;
mod update_check;
mod window;

/// Register the bundled hicolor icon subset (resources/icons.gresource).
/// Linux picks icons from the system Adwaita theme, but Windows/macOS
/// bundles ship no icon theme at all, leaving every symbolic icon blank.
/// The bundled subset guarantees all referenced names resolve everywhere.
fn register_bundled_icons() {
    const ICONS_GRESOURCE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icons.gresource"));
    let resource = gio::Resource::from_data(&glib::Bytes::from_static(ICONS_GRESOURCE))
        .expect("bundled icon resource is valid");
    gio::resources_register(&resource);
}

/// Register the two OFL scrapbook display faces for this process only.
/// Does not install fonts into the user's desktop or alter their fontconfig
/// files. On non-Linux platforms the theme falls back to available fonts.
#[cfg(target_os = "linux")]
fn register_scrapbook_fonts() {
    use libloading::{Library, Symbol};
    use std::ffi::{c_void, CString};
    use std::path::Path;

    let root = crate::css::resolve_runtime_dir(Path::new("themes"))
        .join("scrapbook")
        .join("fonts");
    let candidates = [
        root.join("Caveat-Variable.ttf"),
        root.join("PatrickHand-Regular.ttf"),
    ];
    if !candidates.iter().any(|path| path.is_file()) {
        return;
    }
    unsafe {
        let Ok(library) = Library::new("libfontconfig.so.1") else {
            eprintln!("PIC Scrapbook: Fontconfig unavailable, using fallback fonts");
            return;
        };
        type ConfigGetCurrent = unsafe extern "C" fn() -> *mut c_void;
        type AppFontAddFile = unsafe extern "C" fn(*mut c_void, *const u8) -> i32;
        type ConfigBuildFonts = unsafe extern "C" fn(*mut c_void) -> i32;
        let Ok(get_current): Result<Symbol<ConfigGetCurrent>, _> =
            library.get(b"FcConfigGetCurrent")
        else {
            return;
        };
        let Ok(add_file): Result<Symbol<AppFontAddFile>, _> =
            library.get(b"FcConfigAppFontAddFile")
        else {
            return;
        };
        let Ok(build_fonts): Result<Symbol<ConfigBuildFonts>, _> =
            library.get(b"FcConfigBuildFonts")
        else {
            return;
        };
        let config = get_current();
        if config.is_null() {
            return;
        }
        let mut registered = false;
        for path in candidates.iter().filter(|path| path.is_file()) {
            if let Ok(cpath) = CString::new(path.to_string_lossy().as_bytes()) {
                registered |= add_file(config, cpath.as_ptr().cast()) != 0;
            }
        }
        if registered {
            let _ = build_fonts(config);
        }
    }
}

/// Make glibc hand freed image buffers back to the system (candidate 84).
///
/// glibc normally raises its mmap threshold each time a large mmapped block is
/// freed, so later multi-megabyte image buffers come from the per-thread
/// arenas, and those keep the memory after the buffers are freed. With the
/// background pool's extra threads, settled memory grew by about 100 MB with
/// each export. Setting the threshold explicitly fixes it at 4 MiB and turns
/// off that adjustment, so every buffer above 4 MiB is mmapped and is unmapped
/// when it is freed. This is the same as `MALLOC_MMAP_THRESHOLD_=4194304`.
/// Measured on 61 RAW exports: settled RSS 1,052 → 293 MB after three exports,
/// peak back to main's, export time unchanged. Other C libraries (musl) are
/// left alone.
fn return_large_buffers_on_free() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: called first in main, before any other thread starts; mallopt
    // only changes allocator tuning.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 4 << 20);
    }
}

fn main() {
    return_large_buffers_on_free();
    startup_trace::start();
    #[cfg(target_os = "linux")]
    register_scrapbook_fonts();
    #[cfg(debug_assertions)]
    if let Some(album) = std::env::var_os("PIC_EXPORT_BENCH_ALBUM") {
        if let Err(error) = edit::export_benchmark::run(album.to_string_lossy().as_ref()) {
            eprintln!("PIC_EXPORT_BENCH result=error error={error:#}");
            std::process::exit(1);
        }
        return;
    }
    use gio::prelude::*;
    use gtk4 as gtk;
    use libadwaita as adw;
    use libadwaita::prelude::*;

    std::panic::set_hook(Box::new(|panic| {
        eprintln!("PICASA PANIC: {panic}");
        eprintln!(
            "PICASA PANIC BACKTRACE:\n{}",
            std::backtrace::Backtrace::force_capture()
        );
    }));

    adw::init().expect("libadwaita initialization failed");
    // PIC's sidebar, drawer and immersive slides are part of its design, so
    // they animate even when the desktop turns animations off. A value the
    // application sets takes precedence over the desktop setting.
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_enable_animations(true);
    }
    startup_trace::mark("adw_init_done", None);
    register_bundled_icons();
    let application = adw::Application::new(
        Some("io.github.froggy744.PIC"),
        // Files from the desktop ("Open With PIC", `pic-rs photo.jpg`) reach
        // `open`; a second launch hands them to the running instance.
        gio::ApplicationFlags::HANDLES_OPEN,
    );
    application.connect_shutdown(|_| window::shutdown_activity_persistence());
    startup_trace::mark("application_created", None);
    application.connect_open(|application, files, _hint| {
        // Build or present the main window exactly as a plain launch does,
        // then show the files in its viewer.
        application.activate();
        let paths = window::open_files::local_paths(files);
        // Only the main window has the viewer action; the startup recovery
        // window (no library open) does not.
        if let Some(window) = application
            .windows()
            .into_iter()
            .filter_map(|window| window.downcast::<adw::ApplicationWindow>().ok())
            .find(|window| window.lookup_action(window::open_files::ACTION).is_some())
        {
            window::open_files::open_in(&window, paths);
        }
    });
    application.connect_activate(|application| {
        let activation_started = std::time::Instant::now();
        startup_trace::mark("activation_start", None);
        if let Some(window) = application
            .windows()
            .into_iter()
            .find(|window| window.is::<adw::ApplicationWindow>())
        {
            startup_trace::mark("existing_window_present", Some(activation_started));
            window.present();
            return;
        }
        // Make the bundled hicolor subset resolvable. Windows/macOS bundles
        // ship no system icon theme, so every symbolic icon would be blank
        // without this (Linux keeps using the system Adwaita theme).
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::IconTheme::for_display(&display).add_resource_path("/picrs/icons");
        }
        // Startup loads indexed rows and recovers missing cached previews.
        // Folder discovery starts from explicit import/refresh actions, or
        // continuation of an unfinished import those actions authorized.
        let selected = db::initialize_library_manager();
        startup_trace::mark("library_manager_done", Some(activation_started));
        match selected.and_then(|library| {
            let existed = library.path.is_file();
            let connection = db::open(&library.path)?;
            if existed {
                std::thread::spawn(move || {
                    if let Err(error) = db::automatic_backup_if_due(&library) {
                        eprintln!("Could not create automatic library backup: {error:#}");
                    }
                    // After the backup, so it holds the recipes as they were.
                    edit::overlay_store::copy_library_overlays_in_background(library.path);
                });
            }
            Ok(connection)
        }) {
            Ok(connection) => {
                startup_trace::mark("database_open_done", Some(activation_started));
                let window = window::build(application, connection);
                startup_trace::mark("window_present_call", Some(activation_started));
                startup_trace::begin_present();
                window.present();
                startup_trace::mark("window_present_return", startup_trace::present_started());
            },
            Err(error) => {
                eprintln!("Could not open photo library: {error:#}");
                // Startup recovery needs an application-owned parent even though the
                // normal main window cannot be built until a database is open. Keeping
                // this tiny window alive also gives native choosers a valid transient
                // parent instead of triggering GtkDialog's unparented-dialog warning.
                let recovery_parent = adw::ApplicationWindow::builder()
                    .application(application)
                    .title("PIC")
                    .default_width(1)
                    .default_height(1)
                    .build();
                recovery_parent.present();

                let dialog = adw::AlertDialog::builder()
                    .heading("Could not open the photo library")
                    .body(format!("{error:#}\n\nChoose another PIC database, create a new library, or close the app."))
                    .close_response("close")
                    .build();
                dialog.add_response("close", "Close");
                dialog.add_response("create", "Create New Library");
                dialog.add_response("choose", "Choose Database…");
                dialog.set_response_appearance("choose", adw::ResponseAppearance::Suggested);
                let application = application.clone();
                let recovery_parent_for_response = recovery_parent.clone();
                dialog.connect_response(None, move |_, response| {
                    let recovery_parent = recovery_parent_for_response.clone();
                    if response == "create" {
                        let result = db::suggested_library_path("Default Library")
                            .and_then(|path| db::create_library(&path, "Default Library", ""))
                            .and_then(|library| db::select_library(&library.id));
                        match result {
                            Ok((_library, connection)) => {
                                window::build(&application, connection).present();
                                recovery_parent.close();
                            }
                            Err(error) => {
                                eprintln!("Could not create a new photo library: {error:#}");
                                recovery_parent.close();
                            }
                        }
                        return;
                    }

                    if response != "choose" {
                        recovery_parent.close();
                        return;
                    }
                    let filter = gtk::FileFilter::new();
                    filter.set_name(Some("SQLite databases"));
                    filter.add_pattern("*.db");
                    let filters = gio::ListStore::new::<gtk::FileFilter>();
                    filters.append(&filter);
                    let chooser = gtk::FileDialog::builder()
                        .title("Open PIC Database")
                        .accept_label("Open")
                        .filters(&filters)
                        .modal(true)
                        .build();
                    let application = application.clone();
                    let recovery_parent_for_open = recovery_parent.clone();
                    chooser.open(Some(&recovery_parent), None::<&gio::Cancellable>, move |result| {
                        let recovery_parent = recovery_parent_for_open;
                        if let Ok(file) = result {
                            if let Some(path) = file.path() {
                                let known = db::known_libraries()
                                    .ok()
                                    .and_then(|libraries| {
                                        libraries.into_iter().find(|library| library.path == path)
                                    });
                                let selected = known.map(Ok).unwrap_or_else(|| {
                                    let name = path
                                        .file_stem()
                                        .and_then(|stem| stem.to_str())
                                        .unwrap_or("PIC Library");
                                    db::add_existing_library(&path, name, "")
                                });
                                match selected.and_then(|library| db::select_library(&library.id)) {
                                    Ok((_library, connection)) => {
                                        window::build(&application, connection).present();
                                        recovery_parent.close();
                                    }
                                    Err(error) => eprintln!("Could not open selected library: {error:#}"),
                                }
                            }
                        }
                    });
                });
                dialog.present(Some(&recovery_parent));
            }
        }
    });
    startup_trace::mark("application_run_call", None);
    application.run();
    // A second launch only asks the running instance (possibly the installed
    // Flatpak) to present its window, then exits. Say so, rather than
    // returning silently as if nothing had started. The primary instance is
    // unregistered once run() returns, and is_remote() asserts on that.
    if application.is_registered() && application.is_remote() {
        eprintln!(
            "PIC is already running (another instance owns {}); activated that window instead.",
            application.application_id().unwrap_or_default()
        );
    }
}
