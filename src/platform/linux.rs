use std::rc::Rc;

use gio::prelude::*;

use gtk4 as gtk;

/// Variables the AppImage/.deb/.rpm launcher (`usr/bin/pic-rs`) sets so PIC
/// loads its bundled GTK stack. A host program started with them loads those
/// libraries instead of its own and fails (#306).
const BUNDLED_LOADER_VARIABLES: [&str; 7] = [
    "LD_LIBRARY_PATH",
    "GIO_EXTRA_MODULES",
    "GDK_PIXBUF_MODULE_FILE",
    "G_RESOURCE_OVERLAYS",
    "GST_PLUGIN_SYSTEM_PATH_1_0",
    "GST_PLUGIN_SCANNER_1_0",
    "GST_REGISTRY_1_0",
];

/// Reveal through GTK: the FileManager1 D-Bus service (any desktop's file
/// manager, started by the bus with its own environment) or, sandboxed, the
/// portal. PIC spawns no file manager itself, so the bundled libraries never
/// reach it. Should that fail, open the parent folder with a clean launch.
pub(super) fn reveal_file(file: &gio::File) -> bool {
    let parent = file.parent();
    gtk::FileLauncher::new(Some(file)).open_containing_folder(
        None::<&gtk::Window>,
        None::<&gio::Cancellable>,
        move |result| {
            let Err(error) = result else {
                return;
            };
            eprintln!("Could not show the file in the file manager: {error}");
            if let Some(parent) = parent.as_ref() {
                if let Err(error) = gio::AppInfo::launch_default_for_uri(
                    &parent.uri(),
                    Some(&host_launch_context()),
                ) {
                    eprintln!("Could not open {}: {error}", parent.uri());
                }
            }
        },
    );
    true
}

/// A launch context whose children get the host's libraries, not PIC's.
pub(super) fn host_launch_context() -> gio::AppLaunchContext {
    let context = gio::AppLaunchContext::new();
    if std::env::var_os("APPDIR").is_some() {
        for variable in BUNDLED_LOADER_VARIABLES {
            context.unsetenv(variable);
        }
    }
    context
}

pub(super) fn install_native_mount_monitor(
    window: &libadwaita::ApplicationWindow,
    refresh: Rc<dyn Fn()>,
) {
    let monitor = gio::UnixMountMonitor::get();
    let refresh_mountpoints = refresh.clone();
    monitor.connect_mountpoints_changed(move |_| refresh_mountpoints());
    monitor.connect_mounts_changed(move |_| refresh());
    unsafe {
        window.set_data("picasa-unix-mount-monitor", monitor);
    }
}
