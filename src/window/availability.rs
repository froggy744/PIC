use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

static AVAILABILITY_GENERATION: AtomicU64 = AtomicU64::new(0);

fn changed_folder_availability(
    previous: &std::collections::HashMap<i64, bool>,
    folders: &[db::Folder],
) -> Vec<(i64, bool)> {
    folders
        .iter()
        .filter_map(|folder| {
            (previous.get(&folder.id).copied().unwrap_or(true) != folder.available)
                .then_some((folder.id, folder.available))
        })
        .collect()
}

fn folder_availability_states(folders: &[db::Folder]) -> Vec<(i64, bool)> {
    folders
        .iter()
        .map(|folder| (folder.id, folder.available))
        .collect()
}

fn invalidate_availability_refreshes() {
    AVAILABILITY_GENERATION.fetch_add(1, AtomicOrdering::Relaxed);
}

#[cfg(test)]
mod availability_tests {
    use super::*;

    #[test]
    fn availability_refresh_only_updates_folders_whose_state_changed() {
        let previous = std::collections::HashMap::from([(1, true), (2, true), (3, false)]);
        let folders = vec![
            folder(1, true),
            folder(2, false),
            folder(3, false),
            folder(4, true),
        ];

        assert_eq!(changed_folder_availability(&previous, &folders), vec![(2, false)]);
    }

    #[test]
    fn gallery_reconciles_every_folder_even_when_sidebar_cache_already_matches() {
        // A cancelled badge pass leaves the sidebar cache saying "online" while
        // photo objects still say "offline"; the next refresh must still carry
        // the folder's state to the gallery.
        let previous = std::collections::HashMap::from([(1, true), (2, false)]);
        let folders = vec![folder(1, true), folder(2, false)];
        assert!(changed_folder_availability(&previous, &folders).is_empty());
        assert_eq!(folder_availability_states(&folders), vec![(1, true), (2, false)]);
    }

    fn folder(id: i64, available: bool) -> db::Folder {
        db::Folder {
            id,
            path: format!("/photos/{id}"),
            name: id.to_string(),
            parent_id: None,
            imported_root: true,
            watched: false,
            photo_count: 0,
            subfolder_count: 0,
            available,
        }
    }
}

/// Which photos preview recovery works on.
enum RecoveryScope {
    /// Local photos without a thumbnail, at startup and after a reconnect.
    Missing,
    /// "Make all thumbnails": network photos and too small thumbnails as well.
    /// Holds the imported roots, whose known state says what is offline, and
    /// the library, which remembers a run that did not reach its end.
    All(Vec<String>, std::path::PathBuf),
}

/// Library setting: "Make all thumbnails" began and has not reached its end.
const THUMBNAILS_UNFINISHED: &str = "make-all-thumbnails-unfinished";

fn thumbnails_unfinished(connection: &Connection) -> bool {
    db::setting(connection, THUMBNAILS_UNFINISHED).ok().flatten().is_some()
}

fn remember_thumbnails_unfinished(connection: &Connection, unfinished: bool) {
    let saved = if unfinished {
        db::set_setting(connection, THUMBNAILS_UNFINISHED, "true")
    } else {
        db::delete_setting(connection, THUMBNAILS_UNFINISHED)
    };
    if let Err(error) = saved {
        eprintln!("Could not remember whether all thumbnails are made: {error}");
    }
}

/// Whether a local photo's file is gone while its folder is still there, so
/// that no drive needs to come back for it.
fn file_is_gone(path: &str) -> bool {
    let path = std::path::Path::new(path);
    path.is_absolute() && !path.exists() && path.parent().is_some_and(|folder| folder.is_dir())
}

/// Whether the imported root holding `path` is known to be offline.
fn root_is_offline(roots: &[String], path: &str) -> bool {
    roots
        .iter()
        .filter(|root| {
            path.strip_prefix(root.trim_end_matches('/'))
                .is_some_and(|rest| rest.starts_with('/'))
        })
        .max_by_key(|root| root.len())
        .is_some_and(|root| {
            crate::source::roots().state(root) == crate::source::root_availability::RootState::Offline
        })
}

/// "Make all thumbnails" stops when the cache's disk has less free than this:
/// a large library at Extra quality can need tens of GB.
const THUMBNAIL_DISK_RESERVE: u64 = 5 * 1024 * 1024 * 1024;

/// The thumbnail cache folder, when its disk is nearly full.
fn nearly_full_thumbnail_disk(reserve: u64) -> Option<std::path::PathBuf> {
    let folder = crate::thumbnail::cache_dir().ok()?;
    let free = gio::File::for_path(&folder)
        .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
        .ok()?
        .attribute_uint64("filesystem::free");
    (free < reserve).then_some(folder)
}

fn spawn_thumbnail_recovery(
    photos: Vec<db::Photo>,
    scope: RecoveryScope,
    startup_paths: std::sync::Arc<std::collections::HashSet<String>>,
    generation: u64,
    sender: std::sync::mpsc::Sender<ScanUiEvent>,
    control: scanner::ScanControl,
) {
    std::thread::spawn(move || {
        let recovery_started = std::time::Instant::now();
        let send = |event| {
            let _ = sender.send(ScanUiEvent {
                generation,
                event,
                queued_at: std::time::Instant::now(),
            });
        };
        let item_count = photos.len();
        let mut gone = 0usize;
        let (mut ready, mut offline) = match &scope {
            RecoveryScope::Missing => crate::thumbnail::recovery_items_cancellable(
                photos
                    .into_iter()
                    .map(|photo| (photo.path, photo.mtime, photo.size_bytes))
                    .collect(),
                || control.is_cancelled(),
                |path| {
                    let available = crate::source::file_available(path);
                    gone += usize::from(!available && file_is_gone(path));
                    available
                },
            ),
            RecoveryScope::All(roots, _) => crate::thumbnail::all_missing_items(
                photos
                    .into_iter()
                    .map(|photo| crate::thumbnail::CataloguedPhoto {
                        long_edge: photo.width.max(photo.height),
                        path: photo.path,
                        mtime: photo.mtime,
                        size_bytes: photo.size_bytes,
                    })
                    .collect(),
                || control.is_cancelled(),
                |path| root_is_offline(roots, path),
            ),
        };
        // Counted as unavailable too, up to here.
        offline -= gone;
        crate::startup_trace::mark("thumbnail_recovery_index_complete", Some(recovery_started));
        if std::env::var_os("PIC_STARTUP_TRACE").is_some() {
            eprintln!(
                "PIC_STARTUP thumbnail_recovery_index total={item_count} ready={} offline={offline}",
                ready.len(),
            );
        }
        ready.sort_by_key(|(path, _, _)| !startup_paths.contains(path));
        
        if !ready.is_empty() && !control.is_cancelled() {
            send(scanner::ScanEvent::ThumbnailsStarted { total: ready.len() });
        }
        let mut failed = 0;
        let mut created = 0usize;
        let mut disk_full = false;
        let create_started = std::time::Instant::now();
        for chunk in ready.chunks(64) {
            if control.is_cancelled() {
                break;
            }
            if let (RecoveryScope::All(..), Some(folder)) =
                (&scope, nearly_full_thumbnail_disk(THUMBNAIL_DISK_RESERVE))
            {
                failed += 1;
                disk_full = true;
                send(scanner::ScanEvent::Failed {
                    path: folder,
                    error: "Stopped making thumbnails: less than 5 GB is free on this disk".into(),
                });
                break;
            }
            let finished = |path: &str| {
                send(scanner::ScanEvent::ThumbnailCreated { path: path.into() });
            };
            let online: Vec<_>;
            let (chunk, results) = match &scope {
                RecoveryScope::Missing => (
                    chunk,
                    crate::thumbnail::create_many_cancellable(
                        chunk,
                        || control.is_cancelled(),
                        finished,
                    ),
                ),
                RecoveryScope::All(roots, _) => {
                    // A share that went offline meanwhile is passed over.
                    online = chunk
                        .iter()
                        .filter(|(path, _, _)| !root_is_offline(roots, path))
                        .cloned()
                        .collect();
                    offline += chunk.len() - online.len();
                    let results = crate::thumbnail::replace_many_cancellable(
                        &online,
                        || control.is_cancelled(),
                        finished,
                    );
                    // All failed: ask again which shares are there.
                    if !results.is_empty() && results.iter().all(|result| matches!(result, Some(Err(_)))) {
                        crate::source::roots().refresh();
                    }
                    (online.as_slice(), results)
                }
            };
            created += results.iter().filter(|result| result.is_some()).count();
            for ((path, _, _), result) in chunk.iter().zip(results) {
                if let Some(Err(error)) = result {
                    // The drive can disappear during an active thumbnail pass.
                    let known_offline =
                        matches!(&scope, RecoveryScope::All(roots, _) if root_is_offline(roots, path));
                    if !known_offline && file_is_gone(path) {
                        gone += 1;
                        continue;
                    }
                    if known_offline || !crate::source::file_available(path) {
                        offline += 1;
                        continue;
                    }
                    failed += 1;
                    send(scanner::ScanEvent::Failed {
                        path: path.into(),
                        error: format!("thumbnail: {error}"),
                    });
                }
            }
        }
        crate::startup_trace::mark("thumbnail_recovery_create_complete", Some(create_started));
        if std::env::var_os("PIC_STARTUP_TRACE").is_some() {
            eprintln!(
                "PIC_STARTUP thumbnail_recovery_create total={} created={created} failed={failed} offline={offline} cancelled={}",
                ready.len(),
                control.is_cancelled(),
            );
        }
        send(scanner::ScanEvent::ThumbnailsDeferred { offline, gone });
        if let (RecoveryScope::All(_, library), false) = (&scope, disk_full || control.is_cancelled()) {
            if let Ok(connection) = db::open_existing(library) {
                remember_thumbnails_unfinished(&connection, false);
            }
            send(scanner::ScanEvent::AllThumbnailsMade);
        }
        send(if control.is_cancelled() {
            scanner::ScanEvent::Cancelled { imported: 0 }
        } else {
            scanner::ScanEvent::Finished {
                imported: 0,
                failed,
            }
        });
    });
}

fn run_ui_guarded(label: &str, action: impl FnOnce()) {
    if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action)) {
        eprintln!("UI CALLBACK PANIC RECOVERED: {label}: {panic:?}");
    }
    
}

fn show_unavailable_dialog(
    parent: &gtk::Widget,
    photo: crate::photo_object::PhotoObject,
    context: PhotoActionContext,
    availability_refresh: Rc<dyn Fn()>,
) {
    let dialog = adw::AlertDialog::builder()
        .heading("Original photo unavailable")
        .body(format!(
            "{}\n\nThe drive may be unmounted, or the file may have been moved or deleted.",
            photo.path()
        ))
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("retry", "Retry");
    dialog.add_response("remove", "Remove from Library");
    dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);

    let photo_for_response = photo.clone();
    let availability_refresh_for_response = availability_refresh.clone();
    let parent_for_counts = parent.clone();
    dialog.connect_response(None, move |_, response| {
        if response == "retry" {
            availability_refresh_for_response();
        } else if response == "remove" {
            let id = photo_for_response.id();
            match db::hide_photo(&context.connection.borrow(), id, db::Hidden::Removed) {
                // The gallery, viewer, InfoBar and counts follow, as for Trash.
                Ok(()) => photo_changed(&context, PhotoChange::Trashed(&[id])),
                Err(error) => {
                    eprintln!("Could not remove unavailable photo from library: {error}")
                }
            }
            availability_refresh_for_response();
            let _ = parent_for_counts.activate_action(REFRESH_SMART_ALBUM_COUNTS_ACTION, None);
        } else {
            return;
        }
    });
    dialog.present(Some(parent));
}

/// How long startup and a library switch wait for local roots (a directory
/// check each) so the first view shows their real state. Only a hung drive
/// ever makes them wait this long; network roots are never waited for.
const LOCAL_ROOT_WAIT: Duration = Duration::from_millis(150);

/// Open `connection`'s library in root availability: its roots replace the
/// previous library's, and answers for that library are dropped from here on.
fn open_library_roots(connection: &Connection) {
    let roots = db::imported_root_folder_paths(connection).unwrap_or_default();
    crate::source::roots().open_library(roots, LOCAL_ROOT_WAIT);
}

/// The folder view read off the GTK thread for one availability update.
struct AvailabilityView {
    generation: u64,
    roots_version: u64,
    force: bool,
    folders: Vec<db::Folder>,
    order: Vec<i64>,
    counts: db::SidebarCounts,
}

/// The GTK side of root availability: what the window shows of it. Root
/// availability says when something changed; this reads the folder list off
/// the GTK thread and applies it, rebuilding the sidebar and badges only
/// when a folder's availability changed (or a caller forces it, after the
/// folder list itself changed).
struct AvailabilityUi {
    connection: Rc<RefCell<Connection>>,
    folder_cache: Rc<RefCell<Vec<db::Folder>>>,
    gallery: Rc<RefCell<Weak<grid::Gallery>>>,
    sidebar: Rc<RefCell<Option<gtk::ScrolledWindow>>>,
    on_unavailable: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    refresh_filtered_gallery: Rc<dyn Fn()>,
    rebuild_folder_watches: Rc<dyn Fn()>,
    /// The root availability version the window last showed.
    shown_version: Cell<u64>,
    /// A folder read is running; at most one more is queued behind it.
    reading: Cell<bool>,
    queued: Cell<Option<bool>>,
}

thread_local! {
    static AVAILABILITY_UI: RefCell<Option<Rc<AvailabilityUi>>> = const { RefCell::new(None) };
}

/// Attach the window's availability view (GTK thread, once per window) and
/// listen to root availability. Changes that happened since `shown_version`
/// (a drive mounted while the window was being built) are applied at once.
fn attach_availability_ui(ui: AvailabilityUi) {
    let ui = Rc::new(ui);
    AVAILABILITY_UI.with(|slot| slot.replace(Some(ui.clone())));
    crate::source::roots().set_listener(std::sync::Arc::new(|_version| {
        // Any thread: hop to the GTK thread, never synchronously.
        glib::idle_add_once(|| request_availability_view(false));
    }));
    if crate::source::roots().version() != ui.shown_version.get() {
        request_availability_view(false);
    }
}

/// The window now shows root availability `version` (a library switch read
/// its folders itself).
fn availability_view_shown(version: u64) {
    AVAILABILITY_UI.with(|slot| {
        if let Some(ui) = slot.borrow().as_ref() {
            ui.shown_version.set(version);
        }
    });
}

/// Explicit refresh (the `!` badge, Retry, an import or removal finished):
/// probe every root again and re-read the folder list now, applying it even
/// when no availability changed (folders or counts may have).
fn refresh_availability_now() {
    crate::source::forget_cached_file_availability();
    crate::source::roots().refresh();
    request_availability_view(true);
}

/// A drive or share may have come or gone: probe again. The window follows
/// only if some root's answer changed.
fn mounts_changed() {
    crate::source::forget_cached_file_availability();
    crate::source::roots().refresh();
}

/// Read the folder view off the GTK thread, then apply it. One read at a
/// time; requests during a read collapse into one more.
fn request_availability_view(force: bool) {
    let Some(ui) = AVAILABILITY_UI.with(|slot| slot.borrow().clone()) else {
        return;
    };
    if ui.reading.get() {
        ui.queued.set(Some(force || ui.queued.get().unwrap_or(false)));
        return;
    }
    let Ok(database) = db::connection_path(&ui.connection.borrow()) else {
        return;
    };
    ui.reading.set(true);
    let generation = AVAILABILITY_GENERATION.load(AtomicOrdering::Relaxed);
    std::thread::spawn(move || {
        let view = (|| {
            let connection = db::open_existing(&database)?;
            // An import or removal changed the roots: probe new ones, and
            // give new local roots the startup wait (this is a worker).
            if crate::source::roots().set_roots(&db::imported_root_folder_paths(&connection)?) {
                crate::source::roots().wait_for_local_roots(LOCAL_ROOT_WAIT);
            }
            let roots_version = crate::source::roots().version();
            let folders = db::folders(&connection)?;
            let display_mode = sidebar::FolderDisplayMode::from_setting(
                db::setting(&connection, sidebar::FOLDER_DISPLAY_MODE_SETTING_KEY)
                    .ok()
                    .flatten()
                    .as_deref(),
            );
            let order = folder_stream_order(&folders, display_mode);
            let counts = db::sidebar_counts(&connection)?;
            Ok::<_, anyhow::Error>(AvailabilityView {
                generation,
                roots_version,
                force,
                folders,
                order,
                counts,
            })
        })();
        glib::idle_add_once(move || apply_availability_view(view));
    });
}

fn apply_availability_view(view: anyhow::Result<AvailabilityView>) {
    let Some(ui) = AVAILABILITY_UI.with(|slot| slot.borrow().clone()) else {
        return;
    };
    ui.reading.set(false);
    match view {
        Ok(view) if view.generation == AVAILABILITY_GENERATION.load(AtomicOrdering::Relaxed) => {
            let previous = ui
                .folder_cache
                .borrow()
                .iter()
                .map(|folder| (folder.id, folder.available))
                .collect::<std::collections::HashMap<_, _>>();
            let changed = changed_folder_availability(&previous, &view.folders);
            let folders_changed = previous.len() != view.folders.len()
                || view.folders.iter().any(|folder| !previous.contains_key(&folder.id));
            ui.shown_version.set(view.roots_version);
            crate::source::replace_folder_availability(db::folder_reachability(&view.folders));
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PICASA_TRACE availability_refresh version={} forced={} changed={} folders_changed={folders_changed} offline_folders={}",
                    view.roots_version,
                    view.force,
                    changed.len(),
                    view.folders.iter().filter(|folder| !folder.available).count(),
                );
            }
            ui.folder_cache.replace(view.folders.clone());
            if view.force || !changed.is_empty() || folders_changed {
                apply_folder_view(&ui, &view, !changed.is_empty());
            }
        }
        Ok(_) => {}
        Err(error) => eprintln!("Could not refresh availability UI: {error}"),
    }
    if let Some(force) = ui.queued.take() {
        request_availability_view(force);
    } else if crate::source::roots().version() != ui.shown_version.get() {
        request_availability_view(false);
    }
}

fn apply_folder_view(ui: &AvailabilityUi, view: &AvailabilityView, availability_changed: bool) {
    if availability_changed {
        (ui.refresh_filtered_gallery)();
        // A watched folder on a drive that just appeared needs a monitor and
        // one catch-up refresh; one that vanished loses its monitor.
        (ui.rebuild_folder_watches)();
    }
    if let Some(gallery) = ui.gallery.borrow().upgrade() {
        gallery.set_folder_catalog(&view.folders, &view.order);
        // Reconcile against the photo objects, not against the sidebar
        // cache: the badge pass is chunked and can be cancelled by a newer
        // refresh, so diffing only the cache could leave stale offline
        // badges after a remount. Photos whose state matches cost nothing.
        let generation = view.generation;
        gallery.apply_folder_availability(&folder_availability_states(&view.folders), move || {
            AVAILABILITY_GENERATION.load(AtomicOrdering::Relaxed) == generation
        });
    }
    if let Some(sidebar) = ui.sidebar.borrow().as_ref() {
        if let Some(on_unavailable) = ui.on_unavailable.borrow().as_ref().cloned() {
            sidebar::refresh(sidebar, &view.folders, view.counts, on_unavailable);
        }
    }
}

/// Watch for drives and shares coming and going, from the start of window
/// building: a mount during startup is never missed. Bursts (one mount can
/// change several mount tables) collapse into one probe 250 ms later.
fn install_mount_watch(window: &adw::ApplicationWindow) {
    let pending = Rc::new(Cell::new(false));
    let schedule: Rc<dyn Fn()> = Rc::new(move || {
        if pending.replace(true) {
            return;
        }
        let pending = pending.clone();
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            pending.set(false);
            // Only folder availability is re-evaluated: cached thumbnails
            // stay usable; no thumbnail recovery, scan or per-photo checks.
            mounts_changed();
        });
    });
    let volume_monitor = gio::VolumeMonitor::get();
    let added = schedule.clone();
    volume_monitor.connect_mount_added(move |_, _| added());
    let removed = schedule.clone();
    volume_monitor.connect_mount_removed(move |_, _| removed());
    let changed = schedule.clone();
    volume_monitor.connect_mount_changed(move |_, _| changed());
    unsafe {
        window.set_data("picasa-volume-monitor", volume_monitor);
    }
    crate::platform::install_native_mount_monitor(window, schedule);
}
