use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4 as gtk;
use libadwaita as adw;
use libadwaita::prelude::*;
use rusqlite::Connection;

use super::{DatabaseManagement, LibraryMaintenance};
use crate::db::library_arrival::{name_of, LibraryArrival};

/// Settings > Maintenance: the shared thumbnail cache, overlay copies, and
/// clearing the open library. Moved out of the Libraries page by Settings
/// 2.0 (#284) so the Library Manager is only about libraries.
pub(super) fn maintenance_page(
    parent: &adw::Window,
    connection: Rc<RefCell<Connection>>,
    maintenance: LibraryMaintenance,
) -> gtk::ScrolledWindow {
    let content = super::page_content(
        "Maintenance",
        "Thumbnail storage, overlay copies, and clearing the open library. Original photos are never touched.",
    );

    let thumbnail_title = gtk::Label::new(Some("Thumbnail cache"));
    thumbnail_title.set_xalign(0.0);
    thumbnail_title.add_css_class("settings-section-title");
    content.append(&thumbnail_title);

    let thumbnail_actions = super::settings_list();

    let make_button = gtk::Button::with_label("Make now");
    make_button.set_valign(gtk::Align::Center);
    super::append_row(
        &thumbnail_actions,
        "Make all thumbnails",
        Some("Make the missing thumbnails of this library now, and replace those smaller than the quality you chose. A large library can take hours and many GB of disk space; you can stop at any time and continue later."),
        Some(make_button.upcast_ref()),
    );

    let clean_button = gtk::Button::with_label("Clean cache");
    clean_button.set_valign(gtk::Align::Center);
    super::append_row(
        &thumbnail_actions,
        "Thumbnail maintenance",
        Some("Remove thumbnails not referenced by this library. The cache is shared, so other libraries may regenerate them."),
        Some(clean_button.upcast_ref()),
    );

    let clear_thumbnails_button = gtk::Button::with_label("Clear");
    clear_thumbnails_button.set_valign(gtk::Align::Center);
    clear_thumbnails_button.add_css_class("clear-action-button");
    super::append_row(
        &thumbnail_actions,
        "Clear thumbnails",
        Some("Delete every cached thumbnail. Photos and the database remain."),
        Some(clear_thumbnails_button.upcast_ref()),
    );
    content.append(&thumbnail_actions);

    let thumbnail_status = gtk::Label::new(None);
    thumbnail_status.set_xalign(0.0);
    thumbnail_status.set_hexpand(true);
    thumbnail_status.set_wrap(true);
    thumbnail_status.add_css_class("dim-label");
    content.append(&thumbnail_status);

    {
        let make_thumbnails = maintenance.make_thumbnails.clone();
        let thumbnail_status = thumbnail_status.clone();
        make_button.connect_clicked(move |_| {
            make_thumbnails();
            thumbnail_status
                .set_text("Making thumbnails in the background. Activity shows the progress and Stop.");
        });
    }

    let photos_title = gtk::Label::new(Some("Photos"));
    photos_title.set_xalign(0.0);
    photos_title.add_css_class("settings-section-title");
    content.append(&photos_title);
    let photo_actions = super::settings_list();
    let damaged_button = gtk::Button::with_label("Show");
    damaged_button.set_valign(gtk::Align::Center);
    super::append_row(
        &photo_actions,
        "Damaged photos",
        Some("List the photos whose file is empty or cannot be read, so you can restore them from a backup."),
        Some(damaged_button.upcast_ref()),
    );
    let missing_button = gtk::Button::with_label("Show");
    missing_button.set_valign(gtk::Align::Center);
    super::append_row(
        &photo_actions,
        "Missing photos",
        Some("List the photos whose file is gone, and tidy the old records of photos that were moved."),
        Some(missing_button.upcast_ref()),
    );
    photo_actions.set_margin_bottom(22);
    content.append(&photo_actions);
    {
        let show_damaged_photos = maintenance.show_damaged_photos.clone();
        let parent = parent.downgrade();
        let parent_for_missing = parent.clone();
        damaged_button.connect_clicked(move |_| {
            if let Some(parent) = parent.upgrade() {
                show_damaged_photos(&parent);
            }
        });
        let show_missing_photos = maintenance.show_missing_photos.clone();
        let parent = parent_for_missing;
        missing_button.connect_clicked(move |_| {
            if let Some(parent) = parent.upgrade() {
                show_missing_photos(&parent);
            }
        });
    }

    let cleanup_running = Rc::new(Cell::new(false));
    {
        let connection = connection.clone();
        let thumbnail_status = thumbnail_status.clone();
        let button_for_click = clean_button.clone();
        let cleanup_running = cleanup_running.clone();
        button_for_click.connect_clicked(move |button| {
            if cleanup_running.replace(true) {
                return;
            }
            maintenance_trace("action=clean_cache phase=start");
            button.set_sensitive(false);
            thumbnail_status.set_text("Cleaning thumbnail cache…");

            let database_path = match crate::db::connection_path(&connection.borrow()) {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("Could not identify the active library database: {error:#}");
                    thumbnail_status.set_text(&format!(
                        "Could not identify the active library database: {error:#}"
                    ));
                    button.set_sensitive(true);
                    cleanup_running.set(false);
                    return;
                }
            };

            let status = thumbnail_status.clone();
            let button = button.clone();
            let running = cleanup_running.clone();
            crate::background_job::run(
                move || {
                    let database = crate::db::open_existing(&database_path)?;
                    let valid = crate::thumbnail::valid_cache_paths(&database)?;
                    if std::env::var_os("PIC_LIBRARY_MAINTENANCE_TRACE").is_some() {
                        eprintln!(
                            "PIC_LIBRARY_MAINTENANCE action=clean_cache phase=keys_ready paths={}",
                            valid.len()
                        );
                    }
                    crate::thumbnail::cleanup_cache(&valid)
                },
                move |result| {
                    match result {
                        Ok(cleanup) => {
                            maintenance_trace(&format!(
                                "action=clean_cache phase=complete valid={} removed={} bytes_freed={}",
                                cleanup.valid, cleanup.removed, cleanup.bytes_freed
                            ));
                            status.set_text(&super::cleanup_result_text(&cleanup));
                        }
                        Err(error) => {
                            maintenance_trace(&format!("action=clean_cache phase=failed error={error}"));
                            eprintln!("Could not clean thumbnail cache: {error}");
                            status.set_text(&format!("Could not clean the thumbnail cache: {error}"));
                        }
                    }
                    button.set_sensitive(true);
                    running.set(false);
                },
            );
        });
    }

    overlay_section(&content);

    let maintenance_title = gtk::Label::new(Some("Library maintenance"));
    maintenance_title.set_xalign(0.0);
    maintenance_title.add_css_class("settings-section-title");
    content.append(&maintenance_title);

    let maintenance_list = super::settings_list();

    let clear_database_button = gtk::Button::with_label("Clear");
    clear_database_button.set_valign(gtk::Align::Center);
    clear_database_button.add_css_class("clear-action-button");
    super::append_row(
        &maintenance_list,
        "Clear database",
        Some("Remove indexed photos, album links, and their edit history. Registered folders remain."),
        Some(clear_database_button.upcast_ref()),
    );

    let clear_all_button = gtk::Button::with_label("Clear all");
    clear_all_button.set_valign(gtk::Align::Center);
    clear_all_button.add_css_class("clear-action-button");
    super::append_row(
        &maintenance_list,
        "Clear all",
        Some("Delete indexed photos, albums, registered folders, and cached thumbnails."),
        Some(clear_all_button.upcast_ref()),
    );

    content.append(&maintenance_list);

    {
        let parent = parent.clone();
        let thumbnail_status = thumbnail_status.clone();
        clear_thumbnails_button.connect_clicked(move |button| {
            let button = button.clone();
            let thumbnail_status = thumbnail_status.clone();
            super::confirm_destructive(
                &parent,
                "Clear thumbnails?",
                "The shared thumbnail cache will be deleted. Other libraries may need to regenerate thumbnails. Your photos and database will remain.",
                Rc::new(move || {
                    maintenance_trace("action=clear_thumbnails phase=confirmed");
                    clear_thumbnail_cache_async(
                        button.clone(),
                        thumbnail_status.clone(),
                        "clear_thumbnails",
                        "Thumbnail cache cleared. Reopen Stats to refresh cache totals.",
                        "Could not fully clear thumbnail cache: ",
                    );
                }),
            );
        });
    }

    {
        let maintenance = maintenance.clone();
        let parent = parent.clone();
        let thumbnail_status = thumbnail_status.clone();
        clear_database_button.connect_clicked(move |_| {
            let maintenance = maintenance.clone();
            let thumbnail_status = thumbnail_status.clone();
            super::confirm_destructive(
                &parent,
                "Clear database?",
                "Indexed photos, album links, and their edit history will be removed. Registered folders will remain.",
                Rc::new(move || {
                    maintenance_trace("action=clear_database phase=confirmed");
                    match (maintenance.clear_database)() {
                        Ok(()) => thumbnail_status.set_text(
                            "Indexed photos, album links, and their edit history removed. Registered folders remain.",
                        ),
                        Err(error) => thumbnail_status
                            .set_text(&format!("Could not clear library database: {error}")),
                    }
                }),
            );
        });
    }

    {
        let maintenance = maintenance.clone();
        let parent = parent.clone();
        let thumbnail_status = thumbnail_status.clone();
        clear_all_button.connect_clicked(move |button| {
            let button = button.clone();
            let maintenance = maintenance.clone();
            let thumbnail_status = thumbnail_status.clone();
            super::confirm_destructive(
                &parent,
                "Clear library data?",
                "Indexed photos, albums, registered folders, and the shared thumbnail cache will be cleared. Original photo files and library preferences will remain.",
                Rc::new(move || {
                    maintenance_trace("action=clear_all phase=confirmed");
                    match (maintenance.clear_all)() {
                        Ok(()) => clear_thumbnail_cache_async(
                            button.clone(),
                            thumbnail_status.clone(),
                            "clear_all",
                            "Library records and thumbnail cache cleared.",
                            "Library records were cleared, but thumbnail cache clearing failed: ",
                        ),
                        Err(error) => thumbnail_status
                            .set_text(&format!("Could not clear library: {error}")),
                    }
                }),
            );
        });
    }

    super::scroll_page(content)
}

/// Unregister every library except the open one. Database files stay on disk.
pub(super) fn remove_other_libraries(
    parent: &adw::Window,
    status: gtk::Label,
    refresh: Rc<dyn Fn()>,
) {
    let (active, libraries) = match crate::db::active_library()
        .and_then(|active| crate::db::known_libraries().map(|libraries| (active, libraries)))
    {
        Ok(result) => result,
        Err(error) => {
            status.set_text(&format!(
                "Could not inspect registered libraries: {error:#}"
            ));
            return;
        }
    };
    let old_count = libraries
        .iter()
        .filter(|library| library.id != active.id)
        .count();
    if old_count == 0 {
        status.set_text("There are no other libraries to remove.");
        return;
    }
    let message = format!(
        "Remove {old_count} other librar{} from PIC’s list? Their database files will not be deleted and their photos are not touched. You can add them again with Add Existing. The open library stays.",
        if old_count == 1 { "y" } else { "ies" }
    );
    super::confirm_destructive(
        parent,
        "Remove other libraries?",
        &message,
        Rc::new(
            move || match crate::db::remove_old_libraries_from_registry() {
                Ok(removed) => {
                    status.set_text(&format!(
                        "Removed {} other librar{} from PIC’s list. Their files remain on disk.",
                        removed.len(),
                        if removed.len() == 1 { "y" } else { "ies" }
                    ));
                    refresh();
                }
                Err(error) => {
                    status.set_text(&format!("Could not remove the libraries: {error:#}"))
                }
            },
        ),
    );
}

/// Choose a PIC database, register it if needed, and open it.
pub(super) fn add_existing_dialog(
    parent: &adw::Window,
    status: gtk::Label,
    refresh: Rc<dyn Fn()>,
    management: DatabaseManagement,
) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("SQLite databases"));
    filter.add_pattern("*.db");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let chooser = gtk::FileDialog::builder()
        .title("Add existing PIC database")
        .accept_label("Open")
        .filters(&filters)
        .modal(true)
        .build();
    let parent = parent.downgrade();
    chooser.open(
        parent.upgrade().as_ref(),
        None::<&gio::Cancellable>,
        move |result| {
            if let Some(path) = result.ok().and_then(|file| file.path()) {
                bring_in(
                    &parent,
                    LibraryArrival::Open(path),
                    "Opening the library…",
                    "Could not open library",
                    status,
                    refresh,
                    management,
                );
            }
        },
    );
}

/// Bring a library in on a worker and open it. Opening closes Settings and
/// names the library in the main window's title; only a failure is said here.
fn bring_in(
    parent: &glib::WeakRef<adw::Window>,
    request: LibraryArrival,
    working: &str,
    failed: &'static str,
    status: gtk::Label,
    refresh: Rc<dyn Fn()>,
    management: DatabaseManagement,
) {
    status.set_text(working);
    let parent = parent.clone();
    crate::background_job::run(
        move || request.bring_in(),
        move |result| {
            let opened = result.and_then(|library| {
                (management.switch_library)(&library.id).map_err(|error| {
                    format!(
                        "{} is in the library list, but could not be opened: {error}",
                        library.name
                    )
                })
            });
            if let Err(error) = opened {
                show_save_failed(&parent, &status, failed, &error);
                refresh();
            }
        },
    );
}

/// Save a snapshot of `library` to a chosen file on a worker thread.
/// `running` is told when the backup starts and ends.
pub(super) fn backup_dialog(
    parent: &adw::Window,
    library: crate::db::LibraryEntry,
    status: gtk::Label,
    running: Rc<dyn Fn(bool)>,
) {
    let chooser = gtk::FileDialog::builder()
        .title("Back up library")
        .accept_label("Back up")
        .initial_name(&format!(
            "{}-backup-{}.db",
            name_of(&library.path),
            chrono::Local::now().format("%Y-%m-%d-%H%M%S")
        ))
        .modal(true)
        .build();
    if let Some(folder) = library_folder(&library) {
        chooser.set_initial_folder(Some(&gio::File::for_path(folder)));
    }
    let weak_parent = parent.downgrade();
    chooser.save(Some(parent), None::<&gio::Cancellable>, move |result| {
        let Ok(file) = result else {
            return;
        };
        let Some(mut destination) = file.path() else {
            return;
        };
        if destination.extension().is_none() {
            destination.set_extension("db");
        }
        if let Some(parent) = weak_parent.upgrade() {
            back_up(&parent, library, destination, &status, running);
        }
    });
}

/// Back `library` up to `destination` on a worker thread and say how it
/// ended.
fn back_up(
    parent: &adw::Window,
    library: crate::db::LibraryEntry,
    destination: PathBuf,
    status: &gtk::Label,
    running: Rc<dyn Fn(bool)>,
) {
    running(true);
    status.set_text(&format!("Backing up {}…", library.name));
    let status = status.clone();
    let parent = parent.downgrade();
    crate::background_job::run(
        move || crate::db::backup_library_to_path(&library, &destination),
        move |result| {
            match result {
                Ok(path) => show_saved(
                    &parent,
                    &status,
                    "Backup saved",
                    &format!("Backup saved to {}", path.display()),
                    path,
                ),
                Err(error) => show_save_failed(&parent, &status, "Backup failed", &error),
            }
            running(false);
        },
    );
}

/// Say in a window, and on the page's message line, that `path` was saved.
/// With Settings closed meanwhile there is no window to show it in.
fn show_saved(
    parent: &glib::WeakRef<adw::Window>,
    status: &gtk::Label,
    heading: &str,
    message: &str,
    path: PathBuf,
) {
    status.set_text(message);
    let Some(parent) = parent.upgrade().filter(|parent| parent.is_visible()) else {
        return;
    };
    let dialog = adw::AlertDialog::new(Some(heading), Some(message));
    dialog.add_response("show", "_Show in Folder");
    dialog.add_response("close", "_Close");
    dialog.set_default_response(Some("close"));
    dialog.set_close_response("close");
    dialog.connect_response(Some("show"), move |_, _| {
        crate::platform::reveal_file(&gio::File::for_path(&path));
    });
    dialog.present(Some(&parent));
}

fn show_save_failed(
    parent: &glib::WeakRef<adw::Window>,
    status: &gtk::Label,
    heading: &str,
    error: &str,
) {
    match parent.upgrade().filter(|parent| parent.is_visible()) {
        Some(parent) => show_library_error(&parent, status, heading, error),
        None => status.set_text(&format!("{heading}: {error}")),
    }
}

/// Save the metadata of `library`'s photos to a chosen CSV file on a worker
/// thread. `running` is told when the export starts and ends.
pub(super) fn export_metadata_dialog(
    parent: &adw::Window,
    library: crate::db::LibraryEntry,
    status: gtk::Label,
    running: Rc<dyn Fn(bool)>,
) {
    let name = format!(
        "{}-metadata-{}.csv",
        name_of(&library.path),
        chrono::Local::now().format("%Y-%m-%d")
    );
    let weak_parent = parent.downgrade();
    crate::save_dialog::choose_export_save_path(
        parent.upcast_ref(),
        "Export metadata",
        "Export",
        &name,
        Some("csv"),
        None,
        Rc::new(move |destination, _confirmed_replace| {
            let weak_parent = weak_parent.clone();
            running(true);
            status.set_text(&format!("Exporting metadata from {}…", library.name));
            let database = library.path.clone();
            let target = destination.clone();
            let status = status.clone();
            let running = running.clone();
            crate::background_job::run(
                move || crate::db::metadata_csv::export(&database, &target),
                move |result| {
                    match result {
                        Ok(photos) => show_saved(
                            &weak_parent,
                            &status,
                            "Metadata exported",
                            &format!(
                                "Exported metadata for {} {} to {}",
                                super::format_count(photos as u64),
                                if photos == 1 { "photo" } else { "photos" },
                                destination.display()
                            ),
                            destination,
                        ),
                        Err(error) => show_save_failed(
                            &weak_parent,
                            &status,
                            "Metadata export failed",
                            &error,
                        ),
                    }
                    running(false);
                },
            );
        }),
    );
}

pub(super) fn show_library_error(
    parent: &adw::Window,
    status: &gtk::Label,
    heading: &str,
    message: &str,
) {
    status.set_text(message);
    let dialog = adw::AlertDialog::new(Some(heading), Some(message));
    dialog.add_response("close", "Close");
    dialog.set_default_response(Some("close"));
    dialog.set_close_response("close");
    dialog.present(Some(parent));
}

pub(super) fn show_default_database_files(
    parent: &adw::Window,
    files: Vec<PathBuf>,
    management: DatabaseManagement,
    status: gtk::Label,
    refresh: Rc<dyn Fn()>,
) {
    let window = gtk::Window::builder()
        .title("Library and backup databases")
        .transient_for(parent)
        .modal(true)
        .default_width(680)
        .default_height(520)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);

    let root = dirs::data_dir().map(|directory| directory.join(crate::app_paths::APP_DIRECTORY));
    let description = match root {
        Some(path) => format!(
            "{} database file(s) found under {}",
            files.len(),
            path.display()
        ),
        None => format!(
            "{} database file(s) found in PIC’s default data folder",
            files.len()
        ),
    };
    let heading = gtk::Label::new(Some(&description));
    heading.set_xalign(0.0);
    heading.set_wrap(true);
    heading.add_css_class("dim-label");
    content.append(&heading);

    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    if files.is_empty() {
        let empty = gtk::Label::new(Some("No library or backup database files were found."));
        empty.set_xalign(0.0);
        empty.set_margin_top(12);
        empty.set_margin_bottom(12);
        empty.set_margin_start(12);
        empty.set_margin_end(12);
        list.append(&empty);
    } else {
        for path in files {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.set_margin_top(8);
            row.set_margin_bottom(8);
            row.set_margin_start(12);
            row.set_margin_end(12);
            let labels = gtk::Box::new(gtk::Orientation::Vertical, 2);
            labels.set_hexpand(true);
            let filename = path.file_name().and_then(|name| name.to_str());
            let name = gtk::Label::new(filename);
            name.set_xalign(0.0);
            name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            labels.append(&name);
            let full_path = gtk::Label::new(Some(&path.display().to_string()));
            full_path.set_xalign(0.0);
            full_path.set_wrap(true);
            full_path.add_css_class("dim-label");
            labels.append(&full_path);
            row.append(&labels);

            // A backup stays a backup: PIC opens a restored copy of it.
            let is_backup = crate::db::library_arrival::is_pic_backup(&path);
            let open = gtk::Button::with_label(if is_backup { "Restore" } else { "Open" });
            open.set_valign(gtk::Align::Center);
            let parent = parent.downgrade();
            let status = status.clone();
            let refresh = refresh.clone();
            let window_for_open = window.downgrade();
            let management = management.clone();
            open.connect_clicked(move |_| {
                if let Some(window) = window_for_open.upgrade() {
                    window.close();
                }
                bring_in(
                    &parent,
                    LibraryArrival::Open(path.clone()),
                    if is_backup {
                        "Restoring the backup…"
                    } else {
                        "Opening the library…"
                    },
                    "Could not open database",
                    status.clone(),
                    refresh.clone(),
                    management.clone(),
                );
            });
            row.append(&open);
            list.append(&row);
        }
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list));
    content.append(&scroll);

    let close = gtk::Button::with_label("Close");
    close.set_halign(gtk::Align::End);
    let window_for_close = window.downgrade();
    close.connect_clicked(move |_| {
        if let Some(window) = window_for_close.upgrade() {
            window.close();
        }
    });
    content.append(&close);
    window.set_child(Some(&content));
    window.present();
}

pub(super) fn create_dialog(
    parent: &adw::Window,
    status: gtk::Label,
    refresh: Rc<dyn Fn()>,
    management: DatabaseManagement,
) {
    let form = gtk::Box::new(gtk::Orientation::Vertical, 8);
    form.set_margin_top(16);
    form.set_margin_bottom(16);
    form.set_margin_start(16);
    form.set_margin_end(16);
    let name = gtk::Entry::new();
    name.set_placeholder_text(Some("Library name"));
    let description = gtk::Entry::new();
    description.set_placeholder_text(Some("Description (optional)"));
    form.append(&name);
    form.append(&description);
    let dialog = adw::AlertDialog::builder()
        .heading("Create database")
        .extra_child(&form)
        .close_response("cancel")
        .default_response("create")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("create", "Create");
    dialog.set_response_appearance("create", adw::ResponseAppearance::Suggested);
    let weak_parent = parent.downgrade();
    dialog.connect_response(Some("create"), move |_, _| {
        bring_in(
            &weak_parent,
            LibraryArrival::Create {
                name: name.text().into(),
                description: description.text().into(),
            },
            "Creating the library…",
            "Could not create database",
            status.clone(),
            refresh.clone(),
            management.clone(),
        );
    });
    dialog.present(Some(parent));
}

pub(super) fn restore_dialog(
    parent: &adw::Window,
    status: gtk::Label,
    refresh: Rc<dyn Fn()>,
    management: DatabaseManagement,
) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("PIC database backups"));
    filter.add_pattern("*.db");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let chooser = gtk::FileDialog::builder()
        .title("Restore database backup")
        .accept_label("Restore")
        .filters(&filters)
        .modal(true)
        .build();
    if let Ok(library) = crate::db::active_library() {
        if let Some(folder) = library_folder(&library) {
            chooser.set_initial_folder(Some(&gio::File::for_path(folder)));
        }
    }
    let weak_parent = parent.downgrade();
    chooser.open(Some(parent), None::<&gio::Cancellable>, move |result| {
        if let Some(path) = result.ok().and_then(|file| file.path()) {
            bring_in(
                &weak_parent,
                LibraryArrival::Restore(path),
                "Restoring the backup…",
                "Restore failed",
                status,
                refresh,
                management,
            );
        }
    });
}

fn library_folder(library: &crate::db::LibraryEntry) -> Option<PathBuf> {
    library
        .path
        .parent()
        .map(Path::to_path_buf)
        .filter(|path| path.is_dir())
        .or_else(|| {
            crate::db::library_directory()
                .ok()
                .filter(|path| path.is_dir())
        })
}

/// "Overlay images": remove the managed copies no library uses any more.
fn overlay_section(content: &gtk::Box) {
    let title = gtk::Label::new(Some("Overlay images"));
    title.set_xalign(0.0);
    title.add_css_class("settings-section-title");
    content.append(&title);

    let actions = super::settings_list();
    let clean_button = gtk::Button::with_label("Clean overlays");
    clean_button.set_valign(gtk::Align::Center);
    super::append_row(
        &actions,
        "Remove unused overlays",
        Some("PIC keeps a copy of every overlay image so a moved original still shows. Delete the copies no photo or collage in any known library uses. Your original images are never touched."),
        Some(clean_button.upcast_ref()),
    );
    content.append(&actions);

    let status = gtk::Label::new(None);
    status.set_xalign(0.0);
    status.set_hexpand(true);
    status.set_wrap(true);
    status.add_css_class("dim-label");
    content.append(&status);

    clean_button.connect_clicked(move |button| {
        maintenance_trace("action=clean_overlays phase=start");
        button.set_sensitive(false);
        status.set_text("Removing unused overlay copies…");
        let status = status.clone();
        let button = button.clone();
        crate::background_job::run(
            crate::edit::overlay_store::remove_unused_copies,
            move |result| {
                let text = match result {
                    Ok(cleanup) => {
                        maintenance_trace(&format!(
                            "action=clean_overlays phase=complete kept={} removed={} bytes_freed={}",
                            cleanup.kept, cleanup.removed, cleanup.bytes_freed
                        ));
                        overlay_cleanup_text(&cleanup)
                    }
                    Err(error) => {
                        maintenance_trace(&format!(
                            "action=clean_overlays phase=failed error={error}"
                        ));
                        eprintln!("Could not remove unused overlays: {error}");
                        format!("Could not remove unused overlays: {error}")
                    }
                };
                status.set_text(&text);
                button.set_sensitive(true);
            },
        );
    });
}

fn overlay_cleanup_text(cleanup: &crate::edit::overlay_store::OverlayCleanup) -> String {
    let mut text = if cleanup.removed == 0 {
        "No unused overlay copies".to_string()
    } else {
        format!(
            "Removed {} unused overlay cop{}",
            super::format_count(cleanup.removed as u64),
            if cleanup.removed == 1 { "y" } else { "ies" }
        )
    };
    if cleanup.bytes_freed > 0 {
        text.push_str(&format!(
            " · Freed {}",
            super::format_bytes(cleanup.bytes_freed)
        ));
    }
    if cleanup.kept > 0 {
        text.push_str(&format!(
            " · {} in use",
            super::format_count(cleanup.kept as u64)
        ));
    }
    text
}

fn maintenance_trace(event: &str) {
    if std::env::var_os("PIC_LIBRARY_MAINTENANCE_TRACE").is_some() {
        eprintln!("PIC_LIBRARY_MAINTENANCE {event}");
    }
}

fn clear_thumbnail_cache_async(
    button: gtk::Button,
    status: gtk::Label,
    action: &'static str,
    success_message: &'static str,
    failure_prefix: &'static str,
) {
    button.set_sensitive(false);
    status.set_text("Clearing thumbnail cache…");
    maintenance_trace(&format!("action={action} phase=cache_clear_start"));
    crate::background_job::run(crate::thumbnail::clear_cache, move |result| {
        match result {
            Ok(()) => {
                maintenance_trace(&format!("action={action} phase=cache_clear_complete"));
                status.set_text(success_message);
            }
            Err(error) => {
                maintenance_trace(&format!(
                    "action={action} phase=cache_clear_failed error={error}"
                ));
                eprintln!("{failure_prefix}{error}");
                status.set_text(&format!("{failure_prefix}{error}"));
            }
        }
        button.set_sensitive(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A finished backup is said in a window, not only on the message line;
    /// so is one that fails.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_backup_says_how_it_ended_in_a_window() {
        adw::init().unwrap();
        let folder = std::env::temp_dir().join(format!("pic-backup-said-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("library.db");
        drop(crate::db::open(&path).unwrap());
        let library = crate::db::LibraryEntry {
            id: "library".into(),
            name: "Library".into(),
            description: String::new(),
            path,
            last_automatic_backup: None,
            last_backup_signature: None,
            favorite: false,
            archived: false,
        };
        let window = adw::Window::new();
        window.present();
        let destination = folder.join("backup.db");
        // The second backup finds the first one's file in its way.
        for (heading, offers_folder) in [("Backup saved", true), ("Backup failed", false)] {
            let status = gtk::Label::new(None);
            back_up(
                &window,
                library.clone(),
                destination.clone(),
                &status,
                Rc::new(|_| {}),
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let dialog = loop {
                glib::MainContext::default().iteration(false);
                let dialog = window
                    .visible_dialog()
                    .and_downcast::<adw::AlertDialog>()
                    .filter(|dialog| dialog.heading().as_deref() == Some(heading));
                if let Some(dialog) = dialog {
                    break dialog;
                }
                assert!(std::time::Instant::now() < deadline, "no window: {heading}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            assert!(dialog.body().contains("backup.db"), "{}", dialog.body());
            assert_eq!(dialog.has_response("show"), offers_folder);
            dialog.force_close();
        }
        assert!(destination.is_file());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
