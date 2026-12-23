use std::sync::mpsc::TryRecvError;

static REFRESH_GENERATION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
static APPLIED_REFRESH_GENERATION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
static PENDING_REFRESH_GENERATION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

#[derive(Clone)]
struct FolderViewportAnchor {
    header: Option<(i64, f64)>,
    photos: Vec<(i64, f64)>,
    scroll_y: f64,
}

fn surviving_viewport_anchor(
    anchors: &[(i64, f64)],
    photo_ids: &[i64],
) -> Option<(i64, f64)> {
    anchors
        .iter()
        .find(|(id, _)| photo_ids.contains(id))
        .copied()
}

/// Invalidate any asynchronous grid result or delayed folder destination from
/// an older navigation. Folder-to-folder reuse does not start a new database
/// refresh, so it must still advance this generation to prevent an older
/// Albums/Photos -> Folder timer from pulling the view back later.
fn invalidate_pending_grid_navigation() {
    REFRESH_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    PENDING_REFRESH_GENERATION.store(0, std::sync::atomic::Ordering::Relaxed);
}

fn folder_navigation_target(
    filter: sidebar::SidebarFilter,
    cached_folders: &[db::Folder],
    connection: &Connection,
) -> Option<(i64, String)> {
    let sidebar::SidebarFilter::Folder(folder_id) = filter else {
        return None;
    };
    cached_folders
        .iter()
        .find(|folder| folder.id == folder_id)
        .map(|folder| (folder_id, folder.path.clone()))
        .or_else(|| {
            db::folders(connection)
                .ok()?
                .into_iter()
                .find(|folder| folder.id == folder_id)
                .map(|folder| (folder_id, folder.path))
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoTargetRefresh {
    Folder,
    Navigation,
}

fn no_target_refresh(filter: sidebar::SidebarFilter) -> NoTargetRefresh {
    if matches!(filter, sidebar::SidebarFilter::Folder(_)) {
        NoTargetRefresh::Folder
    } else {
        NoTargetRefresh::Navigation
    }
}

fn refresh_grid(
    connection: &Rc<RefCell<Connection>>,
    filter: sidebar::SidebarFilter,
    search: &str,
    sort: PhotoSort,
    gallery: &Rc<grid::Gallery>,
) {
    let prepare_started = std::time::Instant::now();
    let folder_target = if search.is_empty() {
        if let sidebar::SidebarFilter::Folder(folder_id) = filter {
            db::folders(&connection.borrow())
                .ok()
                .and_then(|folders| folders.into_iter().find(|folder| folder.id == folder_id))
                .map(|folder| (folder.id, folder.path, false))
        } else {
            None
        }
    } else {
        None
    };
    if std::env::var_os("PICASA_TRACE").is_some()
        && prepare_started.elapsed() >= std::time::Duration::from_millis(20)
    {
        eprintln!(
            "PIC_SCAN_UI refresh_prepare filter={filter:?} elapsed_ms={}",
            prepare_started.elapsed().as_millis()
        );
    }
    refresh_grid_inner(connection, filter, search, sort, gallery, folder_target, None, false);
}

/// Show History again after its switch chose another kind, scrolled to
/// `scroll_y` (where that kind was last left; 0 on its first visit).
fn refresh_history_kind(
    connection: &Rc<RefCell<Connection>>,
    sort: PhotoSort,
    gallery: &Rc<grid::Gallery>,
    scroll_y: f64,
) {
    let anchor = FolderViewportAnchor {
        header: None,
        photos: Vec::new(),
        scroll_y,
    };
    refresh_grid_inner(
        connection,
        sidebar::SidebarFilter::History,
        "",
        sort,
        gallery,
        None,
        Some(anchor),
        false,
    );
}

/// Navigating between already indexed views is not a data mutation. Keep the
/// last full Folder stream cached so "Open in Folder" can return to its exact
/// photo without rebuilding every PhotoObject. Data/scan/filter refreshes still
/// enter through refresh_grid() and invalidate stale folder membership.
fn refresh_grid_for_navigation(
    connection: &Rc<RefCell<Connection>>,
    filter: sidebar::SidebarFilter,
    sort: PhotoSort,
    gallery: &Rc<grid::Gallery>,
) {
    debug_assert!(!matches!(filter, sidebar::SidebarFilter::Folder(_)));
    refresh_grid_inner(connection, filter, "", sort, gallery, None, None, true);
}

fn refresh_grid_preserving_folder_viewport(
    connection: &Rc<RefCell<Connection>>,
    filter: sidebar::SidebarFilter,
    search: &str,
    sort: PhotoSort,
    gallery: &Rc<grid::Gallery>,
) {
    let anchor = (search.is_empty() && matches!(filter, sidebar::SidebarFilter::Folder(_)))
        .then(|| {
            let sectioned = gallery.using_sectioned_folder_view();
            FolderViewportAnchor {
                header: if sectioned {
                    gallery.capture_sectioned_folder_header_anchor()
                } else {
                    None
                },
                photos: if sectioned {
                    gallery.capture_sectioned_folder_anchors()
                } else {
                    Vec::new()
                },
                scroll_y: if sectioned {
                    gallery.sectioned_folder_scroll_position()
                } else {
                    gallery.scroll_position()
                },
            }
        });
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_NAV viewport_refresh filter={filter:?} visible_anchors={} scroll_y={:.1}",
            anchor.as_ref().map_or(0, |anchor| anchor.photos.len()),
            anchor.as_ref().map_or(0.0, |anchor| anchor.scroll_y),
        );
    }
    refresh_grid_inner(connection, filter, search, sort, gallery, None, anchor, false);
}

fn refresh_grid_to_folder(
    connection: &Rc<RefCell<Connection>>,
    filter: sidebar::SidebarFilter,
    search: &str,
    sort: PhotoSort,
    gallery: &Rc<grid::Gallery>,
    folder_id: i64,
    folder_path: String,
    center_folder: bool,
) {
    refresh_grid_inner(
        connection,
        filter,
        search,
        sort,
        gallery,
        Some((folder_id, folder_path, center_folder)),
        None,
        false,
    );
}

fn refresh_grid_inner(
    connection: &Rc<RefCell<Connection>>,
    filter: sidebar::SidebarFilter,
    search: &str,
    sort: PhotoSort,
    gallery: &Rc<grid::Gallery>,
    folder_target: Option<(i64, String, bool)>,
    viewport_anchor: Option<FolderViewportAnchor>,
    retain_folder_cache: bool,
) {
    // A navigation-only model change must not discard the cached continuous
    // Folder stream. Any real data/filter/search refresh still invalidates it.
    if !retain_folder_cache {
        gallery.invalidate_folder_cache();
    } else {
        crate::nav_transition_trace!(
            "stage=folder_cache_retained destination={filter:?} eligible={}",
            gallery.can_restore_folder_cache()
        );
    }
    // Leaving History (or searching) hides its switch at once; History's
    // own result shows it again with fresh counts.
    if filter != sidebar::SidebarFilter::History || !search.is_empty() {
        history_switch::show(None);
    }
    if filter == sidebar::SidebarFilter::Albums
        || (filter == sidebar::SidebarFilter::Library && search.is_empty())
    {
        gallery.cancel_folder_destination_hold();
        return;
    }

    let presentation_generation = if folder_target.is_some() {
        Some(gallery.hold_folder_destination())
    } else {
        gallery.cancel_folder_destination_hold();
        None
    };

    let generation = REFRESH_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    PENDING_REFRESH_GENERATION.store(generation, std::sync::atomic::Ordering::Relaxed);
    // An immutable snapshot for the worker; a later refresh (any scope or
    // library change) bumps the generation and this result is dropped.
    let request = PhotoListRequest::for_view(&connection.borrow(), filter, search, sort);
    result_heading::show(&if crate::similar::queried_photo(search).is_some() {
        ResultHeading::LookingForSimilar
    } else if request.scope.files_check() == Some(db::FilesChoice::Duplicates) {
        ResultHeading::LookingForDuplicates
    } else {
        ResultHeading::Off
    });
    let (sender, receiver) = std::sync::mpsc::channel();
    let database = db::connection_path(&connection.borrow()).ok();

    std::thread::spawn(move || {
        let Some(database) = database else {
            let _ = sender.send(None);
            return;
        };
        let Ok(connection) = db::open_existing(&database) else {
            let _ = sender.send(None);
            return;
        };

        // Prime folder-only availability before constructing PhotoObjects on
        // the GTK thread. This checks imported roots once and never checks an
        // individual original photo path.
        let _ = db::folders(&connection);

        let Some(list) = photo_list(&connection, &request) else {
            return;
        };
        let _ = sender.send(Some(list));
    });

    let gallery = gallery.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(25), move || {
        match receiver.try_recv() {
            Ok(Some(list)) => {
                let _ = PENDING_REFRESH_GENERATION.compare_exchange(generation, 0, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed);
                if REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed) == generation {
                    // Pairing state and photos together, only from a current result.
                    let photos = apply_photo_list_pairing(&gallery, list);
                    let replace_started = std::time::Instant::now();
                    let count = photos.len();
                    let visible_photo_ids = photos.iter().map(|photo| photo.id).collect::<Vec<_>>();
                    let restore_photo_anchor = viewport_anchor.as_ref().and_then(|anchor| {
                        surviving_viewport_anchor(&anchor.photos, &visible_photo_ids)
                    });
                    // Another destination's photos start at the first one. The
                    // same photos again (Help closed) keep their place.
                    let from_top = retain_folder_cache
                        && folder_target.is_none()
                        && viewport_anchor.is_none()
                        && !gallery.shows_photos(&visible_photo_ids);
                    gallery.replace_owned_while_current(photos, Rc::new(move || {
                        REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed) == generation
                    }));
                    if from_top {
                        gallery.show_from_top();
                    }
                    APPLIED_REFRESH_GENERATION.store(
                        generation,
                        std::sync::atomic::Ordering::Relaxed,
                    );
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!(
                            "PIC_SCAN_UI gallery_replace filter={filter:?} generation={generation} photos={count} elapsed_ms={}",
                            replace_started.elapsed().as_millis()
                        );
                    }
                    if let Some((folder_id, folder_path, center_folder)) = folder_target.clone() {
                        if std::env::var_os("PICASA_TRACE").is_some() {
                            eprintln!(
                                "PIC_NAV folder_target_schedule folder_id={} center={} generation={}",
                                folder_id, center_folder, generation
                            );
                        }
                        let gallery = gallery.clone();
                        // replace() may schedule a progressive model build.
                        // Start the scroll helper on the next main-loop turn so
                        // it never succeeds against the previous grid model.
                        glib::idle_add_local_once(move || {
                            scroll_gallery_to_folder_when_ready(
                                gallery,
                                folder_id,
                                folder_path,
                                generation,
                                center_folder,
                                presentation_generation.expect("folder destination has a hold"),
                            );
                        });
                    }
                    if let Some(anchor) = viewport_anchor.clone() {
                        if std::env::var_os("PICASA_TRACE").is_some() {
                            eprintln!(
                "PIC_NAV folder_viewport_restore header={:?} photo_id={} fallback_scroll_y={:.1}",
                anchor.header,
                                restore_photo_anchor.map_or(0, |(photo_id, _)| photo_id),
                                anchor.scroll_y
                            );
                        }
                        let gallery = gallery.clone();
                        let attempts = Rc::new(Cell::new(0_u32));
                        let attempts_for_timer = attempts.clone();
                        glib::timeout_add_local(std::time::Duration::from_millis(25), move || {
                            if REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed)
                                != generation
                            {
                                return glib::ControlFlow::Break;
                            }
                            let attempt = attempts_for_timer.get() + 1;
                            attempts_for_timer.set(attempt);
                            if gallery.stream_building() {
                                return if attempt < 1200 {
                                    glib::ControlFlow::Continue
                                } else {
                                    glib::ControlFlow::Break
                                };
                            }
                            let restored = if let Some(header_anchor) = anchor.header {
                                gallery.restore_sectioned_folder_header_anchor(header_anchor)
                            } else if let Some(photo_anchor) = restore_photo_anchor {
                                gallery.restore_sectioned_folder_anchor(Some(photo_anchor))
                            } else if gallery.using_sectioned_folder_view() {
                                gallery.set_sectioned_folder_scroll_position(anchor.scroll_y)
                            } else {
                                if let Some(adjustment) = gallery.folder_root.vadjustment() {
                                    let upper = (adjustment.upper() - adjustment.page_size())
                                        .max(adjustment.lower());
                                    adjustment.set_value(
                                        anchor.scroll_y.clamp(adjustment.lower(), upper),
                                    );
                                    true
                                } else {
                                    false
                                }
                            };
                            if restored || attempt >= 240 {
                                glib::ControlFlow::Break
                            } else {
                                glib::ControlFlow::Continue
                            }
                        });
                    }
                }
                glib::ControlFlow::Break
            }
            Ok(None) | Err(TryRecvError::Disconnected) => {
                let _ = PENDING_REFRESH_GENERATION.compare_exchange(generation, 0, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed);
                if let Some(presentation_generation) = presentation_generation {
                    gallery.reveal_folder_destination(presentation_generation);
                }
                glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => glib::ControlFlow::Continue,
        }
    });
}

/// Scroll a sidebar folder selection to its section once a potentially
/// progressive Folder-stream replacement has loaded far enough to contain it.
fn scroll_gallery_to_folder_when_ready(
    gallery: Rc<grid::Gallery>,
    folder_id: i64,
    folder_path: String,
    generation: u64,
    center_folder: bool,
    presentation_generation: u64,
) {
    let started = std::time::Instant::now();
    crate::nav_transition_trace!(
        "stage=folder_scroll_restore_request refresh_generation={generation} folder_id={folder_id} center={center_folder} path={folder_path:?} stream_building={}",
        gallery.stream_building(),
    );
    let model_wait_logged = Rc::new(Cell::new(false));
    let model_ready_logged = Rc::new(Cell::new(false));
    let total_attempts = Rc::new(Cell::new(0u32));
    let legacy_scroll_requested = Rc::new(Cell::new(false));
    // Counts only the attempts made after the progressive stream finished.
    // While rows are still being built, the target folder may legitimately not
    // exist yet, so those attempts must not count toward giving up.
    let settled_attempts = Rc::new(Cell::new(0u32));
    let unmapped_reveal_logged = Rc::new(Cell::new(false));
    let total_for_timer = total_attempts.clone();
    let settled_for_timer = settled_attempts.clone();
    let legacy_scroll_requested_for_timer = legacy_scroll_requested.clone();
    let model_wait_logged_for_timer = model_wait_logged.clone();
    let model_ready_logged_for_timer = model_ready_logged.clone();
    let unmapped_reveal_logged_for_timer = unmapped_reveal_logged.clone();
    glib::timeout_add_local(Duration::from_millis(25), move || {
        // A newer destination/refresh supersedes this timer. Without this
        // guard, an old Albums/Photos -> Folder transition can fire later and
        // pull the continuous Folder view back to the previous folder.
        if REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed) != generation {
            crate::nav_transition_trace!(
                "stage=folder_scroll_restore_cancel refresh_generation={generation} folder_id={folder_id} reason=superseded current_generation={}",
                REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed),
            );
            gallery.reveal_folder_destination(presentation_generation);
            return glib::ControlFlow::Break;
        }
        total_for_timer.set(total_for_timer.get() + 1);
        // scroll_to_folder scans the whole photo model. Calling it every 25 ms
        // while the progressive Folder stream is still being built starves that
        // very build, so wait for it to finish before scanning at all.
        if gallery.stream_building() {
            if !model_wait_logged_for_timer.replace(true) {
                crate::nav_transition_trace!(
                    "stage=folder_scroll_restore_wait_model refresh_generation={generation} folder_id={folder_id} attempt={}",
                    total_for_timer.get(),
                );
            }
            if total_for_timer.get() >= 1200 {
                crate::nav_transition_trace!(
                    "stage=folder_scroll_restore_exhausted refresh_generation={generation} folder_id={folder_id} reason=model_timeout attempts={}",
                    total_for_timer.get(),
                );
                gallery.reveal_folder_destination(presentation_generation);
                // Hard safety net (30 s) for a build that never completes.
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        } else {
            if !model_ready_logged_for_timer.replace(true) {
                crate::nav_transition_trace!(
                    "stage=folder_scroll_restore_model_ready refresh_generation={generation} folder_id={folder_id} attempts={}",
                    total_for_timer.get(),
                );
            }
            // The Folder stream contains only photos that passed active
            // filters. If none belong to this folder or its descendants, no
            // section/header can ever be produced for the destination. Stop
            // retrying instead of holding a dead scroll request for six
            // seconds.
            if !gallery.has_folder_navigation_target(folder_id) {
                gallery.reveal_folder_destination(presentation_generation);
                crate::nav_transition_trace!(
                    "stage=folder_scroll_restore_complete refresh_generation={generation} folder_id={folder_id} reason=no_filtered_photos attempts={} elapsed_ms={}",
                    total_for_timer.get(),
                    started.elapsed().as_millis(),
                );
                return glib::ControlFlow::Break;
            }
            // A folder view can be temporarily unmapped while GTK switches
            // presentation surfaces. Its scroll adjustment then has no
            // published extent, so waiting for the header to enter the
            // viewport cannot succeed. Show the completed filtered model
            // immediately and keep trying to restore the destination in the
            // background as the view becomes mapped.
            if !gallery.using_virtual_photo_surface()
                && !gallery.folder_root.is_mapped()
                && !unmapped_reveal_logged_for_timer.replace(true)
            {
                gallery.reveal_folder_destination(presentation_generation);
                crate::nav_transition_trace!(
                    "stage=folder_scroll_restore_early_reveal refresh_generation={generation} folder_id={folder_id} reason=legacy_view_unmapped attempts={}",
                    total_for_timer.get(),
                );
            }
            let revealed = if gallery.using_virtual_photo_surface() {
                if center_folder {
                    gallery.scroll_to_folder_centered(folder_id, &folder_path)
                } else {
                    gallery.scroll_to_folder(folder_id, &folder_path)
                }
            } else {
                // GtkListView::scroll_to queues its position change. Keep the
                // presentation held until the requested header reaches the
                // viewport; a successful call alone is too early.
                if legacy_scroll_requested_for_timer.get()
                    && gallery.legacy_folder_header_in_view(folder_id)
                {
                    true
                } else {
                    if !legacy_scroll_requested_for_timer.get() {
                        if center_folder {
                            gallery.scroll_to_folder_centered(folder_id, &folder_path);
                        } else {
                            gallery.scroll_to_folder(folder_id, &folder_path);
                        }
                        legacy_scroll_requested_for_timer.set(true);
                    } else {
                        gallery.align_legacy_folder_header(folder_id);
                    }
                    false
                }
            };
            if revealed {
                gallery.reveal_folder_destination(presentation_generation);
                crate::nav_transition_trace!(
                    "stage=folder_scroll_restore_complete refresh_generation={generation} folder_id={folder_id} attempts={} settled_attempts={} elapsed_ms={} value={:.1}",
                    total_for_timer.get(),
                    settled_for_timer.get(),
                    started.elapsed().as_millis(),
                    gallery.scroll_position(),
                );
                glib::ControlFlow::Break
            } else {
                if settled_for_timer.get() == 0 {
                    // A failed first scroll generally means GTK has not yet
                    // published usable section geometry/scroll bounds. Do not
                    // keep the completed destination invisible while waiting
                    // for those bounds; continue retrying the scroll below.
                    gallery.reveal_folder_destination(presentation_generation);
                    crate::nav_transition_trace!(
                        "stage=folder_scroll_restore_early_reveal refresh_generation={generation} folder_id={folder_id} reason=target_not_ready attempts={}",
                        total_for_timer.get(),
                    );
                }
                let settled = settled_for_timer.get() + 1;
                settled_for_timer.set(settled);
                if settled == 1 {
                    crate::nav_transition_trace!(
                        "stage=folder_scroll_restore_wait_target refresh_generation={generation} folder_id={folder_id} value={:.1} legacy_header_y={:?}",
                        gallery.scroll_position(),
                        (!gallery.using_virtual_photo_surface())
                            .then(|| gallery.legacy_folder_header_position(folder_id)),
                    );
                }
                if settled == 8 || settled == 16 {
                    let adjustment = gallery.folder_root.vadjustment();
                    crate::nav_transition_trace!(
                        "stage=folder_scroll_restore_legacy_wait refresh_generation={generation} folder_id={folder_id} attempt={settled} mapped={} header_y={:?} value={:?} upper={:?} page={:?}",
                        gallery.folder_root.is_mapped(),
                        gallery.legacy_folder_header_position(folder_id),
                        adjustment.as_ref().map(|adjustment| adjustment.value()),
                        adjustment.as_ref().map(|adjustment| adjustment.upper()),
                        adjustment.as_ref().map(|adjustment| adjustment.page_size()),
                    );
                }
                if settled >= 240 {
                    crate::nav_transition_trace!(
                        "stage=folder_scroll_restore_exhausted refresh_generation={generation} folder_id={folder_id} reason=target_not_revealed attempts={} settled_attempts={settled}",
                        total_for_timer.get(),
                    );
                    gallery.reveal_folder_destination(presentation_generation);
                    // Six seconds after the Folder stream is fully built is
                    // generous; a missing/empty folder leaves the position as-is.
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            }
        }
    });
}

/// The browse scope's destination for a sidebar destination and search:
/// - an active search is a library-wide view, whatever was selected before
///   typing began;
/// - Folder mode is one continuous stream of every folder (the selected
///   folder is a scroll destination, not a query boundary), so it and
///   Recently Added (limited later) browse all photos, as do Library and All;
/// - Ratings and Rating(n) carry their own rating, which replaces the
///   toolbar's (`BrowseScope::effective_rating`).
fn browse_destination(filter: sidebar::SidebarFilter, search: &str) -> db::Destination {
    use sidebar::SidebarFilter as F;
    if !search.is_empty() {
        return db::Destination::AllPhotos;
    }
    match filter {
        F::Library | F::All | F::RecentlyAdded | F::Folder(_) => db::Destination::AllPhotos,
        F::Favorites => db::Destination::Favorites,
        F::Ratings => db::Destination::Ratings,
        F::Rating(stars) => db::Destination::Rating(stars),
        F::History => db::Destination::History,
        F::Albums => db::Destination::Albums,
        F::Album(album_id) => db::Destination::Album(album_id),
    }
}

/// What the window browses now: `filter` and `search` under the saved
/// metadata filters and the session's toolbar rating. Take it on the GTK
/// thread and hand the value to workers.
fn browse_scope(
    connection: &Connection,
    filter: sidebar::SidebarFilter,
    search: &str,
) -> db::BrowseScope {
    db::BrowseScope::load(connection, browse_destination(filter, search), search)
}

/// The Albums home's scope: album counts narrowed by the metadata filters
/// and the toolbar rating (`db::browse_albums`).
fn albums_home_scope(connection: &Connection) -> db::BrowseScope {
    browse_scope(connection, sidebar::SidebarFilter::Albums, "")
}

/// Give the gallery a pipeline result's RAW+JPEG pairing state (GTK side)
/// and hand back its photos to show. Call it only for a current result.
fn apply_photo_list_pairing(gallery: &Rc<grid::Gallery>, list: PhotoList) -> Vec<db::Photo> {
    gallery.set_raw_jpeg_mode(list.pair_mode);
    gallery.set_raw_jpeg_pair_folders(list.pair_folders);
    history_switch::show(list.history);
    if matches!(list.heading, ResultHeading::Similar { .. }) && !gallery.shows_similar() {
        // With the photos, not before them: the old ones never jump. Only
        // Grid has room for the details under each photo.
        gallery.set_layout(grid::PhotoLayout::Grid);
        gallery.set_grouping(grid::GroupMode::Similar, grid::GroupDate::Taken);
    }
    result_heading::show(&list.heading);
    list.photos
}

/// Show a list built on the GTK thread (library switch, collection
/// navigation) at once: its pairing state, then its photos. Any refresh
/// still running is invalidated first, so it cannot replace them later.
fn show_photo_list_now(gallery: &Rc<grid::Gallery>, list: PhotoList) -> Vec<db::Photo> {
    invalidate_pending_grid_navigation();
    let photos = apply_photo_list_pairing(gallery, list);
    gallery.replace(&photos);
    photos
}

/// Whether a scan may append the photos it discovers to the grid as they
/// arrive: neither the metadata filters nor the toolbar rating narrow the
/// view (a new photo may not match them). Otherwise the scan's final grid
/// refresh shows the ones that do.
fn scan_may_append_new_photos(scope: &db::BrowseScope) -> bool {
    !scope.is_narrowed()
}

fn retain_enabled_formats(connection: &Connection, photos: &mut Vec<db::Photo>) {
    let enabled = crate::image_format::enabled_ids(connection).unwrap_or_else(|_| {
        crate::image_format::all()
            .iter()
            .map(|format| format.id)
            .collect()
    });
    photos.retain(|photo| crate::image_format::path_is_enabled_in(&enabled, &photo.path));
}

/// Whether the toolbar rating filter narrows this destination. The sidebar
/// rating destinations (Ratings, Rating(n)) choose their own ratings and
/// ignore it (`BrowseScope::toolbar_rating_applies`).
fn toolbar_rating_applies(collection: sidebar::SidebarFilter) -> bool {
    db::BrowseScope {
        destination: browse_destination(collection, ""),
        ..db::BrowseScope::default()
    }
    .toolbar_rating_applies()
}

/// The toolbar rating menu, in order: Clear, the star ratings, then the Files
/// choices from their table in the toolbar's order.
fn rating_menu() -> Vec<(RatingFilter, &'static str)> {
    [
        (RatingFilter::All, "Clear"),
        (RatingFilter::AllStars, "All Stars"),
        (RatingFilter::Unrated, "Unrated"),
        (RatingFilter::One, "★ 1"),
        (RatingFilter::Two, "★★ 2"),
        (RatingFilter::Three, "★★★ 3"),
        (RatingFilter::Four, "★★★★ 4"),
        (RatingFilter::Five, "★★★★★ 5"),
    ]
    .into_iter()
    .chain(
        db::FilesChoice::TOOLBAR_ORDER
            .into_iter()
            .map(|choice| (RatingFilter::Files(choice), choice.row().toolbar_label)),
    )
    .collect()
}

/// The toolbar rating button's tooltip: the active filter, or why it has no
/// effect on this destination.
fn rating_filter_tooltip(collection: sidebar::SidebarFilter, value: RatingFilter) -> &'static str {
    if toolbar_rating_applies(collection) {
        value.tooltip()
    } else {
        "Filter unavailable in Ratings"
    }
}

/// Order the Folder view as one stream of direct-folder sections. Photos are
/// sorted normally inside each section, while folder sections follow the same
/// hierarchy users see in the sidebar. Imported-only mode keeps imported roots
/// together and in the same alphabetical root order as that sidebar mode.
fn sort_folder_stream(
    photos: &mut [db::Photo],
    folders: &[db::Folder],
    sort: PhotoSort,
    display_mode: sidebar::FolderDisplayMode,
) {
    let order = folder_stream_order(folders, display_mode);
    let rank = order
        .iter()
        .enumerate()
        .map(|(index, folder_id)| (*folder_id, index))
        .collect::<std::collections::HashMap<_, _>>();
    sort_photos_within(photos, sort, |photo| {
        rank.get(&photo.folder_id.unwrap_or_default())
            .copied()
            .unwrap_or(usize::MAX)
    });
}

/// Folder ids in the canonical order used by the continuous Folder gallery.
///
/// Sidebar Flat/Tree is presentation-only. The gallery must keep one stable
/// section order across that toggle; otherwise GtkListView has to splice and
/// recycle the visible row set just because the sidebar changed shape.
pub(super) fn folder_stream_order(
    folders: &[db::Folder],
    _display_mode: sidebar::FolderDisplayMode,
) -> Vec<i64> {
    folder_tree_order(folders)
}

fn folder_tree_order(folders: &[db::Folder]) -> Vec<i64> {
    let by_id = folders
        .iter()
        .map(|folder| (folder.id, folder))
        .collect::<std::collections::HashMap<_, _>>();
    let mut children = std::collections::HashMap::<Option<i64>, Vec<i64>>::new();
    for folder in folders {
        children.entry(folder.parent_id).or_default().push(folder.id);
    }
    for ids in children.values_mut() {
        ids.sort_by(|left, right| {
            let left = by_id.get(left).expect("folder id exists");
            let right = by_id.get(right).expect("folder id exists");
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.path.to_lowercase().cmp(&right.path.to_lowercase()))
        });
    }

    fn visit(
        folder_id: i64,
        children: &std::collections::HashMap<Option<i64>, Vec<i64>>,
        seen: &mut std::collections::HashSet<i64>,
        order: &mut Vec<i64>,
    ) {
        if !seen.insert(folder_id) {
            return;
        }
        order.push(folder_id);
        if let Some(ids) = children.get(&Some(folder_id)) {
            for child_id in ids {
                visit(*child_id, children, seen, order);
            }
        }
    }

    let mut order = Vec::with_capacity(folders.len());
    let mut seen = std::collections::HashSet::new();
    if let Some(roots) = children.get(&None) {
        for root_id in roots {
            visit(*root_id, &children, &mut seen, &mut order);
        }
    }
    // Corrupt/legacy parent links must not make a folder disappear from the
    // stream. Append any orphaned rows deterministically at the end.
    let mut remaining = folders
        .iter()
        .filter(|folder| !seen.contains(&folder.id))
        .collect::<Vec<_>>();
    remaining.sort_by(|left, right| left.path.to_lowercase().cmp(&right.path.to_lowercase()));
    for folder in remaining {
        visit(folder.id, &children, &mut seen, &mut order);
    }
    order
}

#[cfg(test)]
mod photo_action_tests {
    use super::{
        browse_destination, browse_scope, folder_navigation_target,
        folder_stream_order, no_target_refresh, sort_folder_stream, sort_photos, valid_file_name,
        wallpaper_layout, NoTargetRefresh, PhotoSort, RatingFilter, SortDirection, SortField,
        WallpaperLayout,
    };
    use crate::db::{self, Folder, Photo};
    use crate::grid;
    use crate::sidebar;
    use rusqlite::Connection;

    #[test]
    fn missing_folder_destination_uses_folder_refresh() {
        use crate::sidebar::SidebarFilter;
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();

        // The clicked row can outlive both the sidebar cache and the DB row.
        // This was the exact path that sent Folder into the navigation-only
        // refresh and tripped its debug assertion.
        assert!(folder_navigation_target(SidebarFilter::Folder(42), &[], &connection).is_none());
        assert_eq!(no_target_refresh(SidebarFilter::Folder(42)), NoTargetRefresh::Folder);
        assert_eq!(no_target_refresh(SidebarFilter::All), NoTargetRefresh::Navigation);

        // A cache miss with a live DB row still resolves to a scroll target.
        connection.execute("INSERT INTO folders(id,path,name,imported_root) VALUES (42,'/photos/trip','trip',1)", []).unwrap();
        assert_eq!(
            folder_navigation_target(SidebarFilter::Folder(42), &[], &connection),
            Some((42, "/photos/trip".into()))
        );
    }

    #[test]
    fn viewport_restore_prefers_the_photo_nearest_the_viewport_center() {
        let anchors = [(42, 236.0), (43, 116.0), (44, -4.0)];
        assert_eq!(
            super::surviving_viewport_anchor(&anchors, &[10, 43, 44]),
            Some((43, 116.0))
        );
        assert_eq!(super::surviving_viewport_anchor(&anchors, &[10, 90]), None);
    }

    /// An album opens at its first photo in every layout, however far down the
    /// previous one was scrolled.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn an_opened_album_starts_at_the_top_in_every_layout() {
        use super::*;
        gtk::init().unwrap();
        let test_dir = std::env::temp_dir().join(format!("pic-album-top-{}", std::process::id()));
        std::fs::create_dir_all(&test_dir).unwrap();
        let connection = db::open(&test_dir.join("test.db")).unwrap();
        connection
            .execute_batch(
                "INSERT INTO folders(id,path,name,parent_id,imported_root) VALUES (1,'/albums','albums',NULL,1);
                 WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<2300)
                 INSERT INTO photos(id,path,folder_id) SELECT x,printf('/albums/%04d.jpg',x),1 FROM n;
                 INSERT INTO albums(id,name) VALUES (71,'First'),(72,'Second'),(73,'Large');
                 INSERT INTO album_photos SELECT 71,id FROM photos WHERE id<=400;
                 INSERT INTO album_photos SELECT 72,id FROM photos WHERE id BETWEEN 401 AND 900;
                 INSERT INTO album_photos SELECT 73,id FROM photos WHERE id>900;",
            )
            .unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let gallery = Rc::new(grid::Gallery::new(
            &[], 180, |_| {}, |_, _, _| {}, |_, _, _, _| {}, |_, _| {}, |_| {},
        ));
        gallery.set_grouping(grid::GroupMode::None, grid::GroupDate::Taken);
        let grid_scroll = gtk::ScrolledWindow::builder().child(&gallery.root).build();
        let wall_scroll = gtk::ScrolledWindow::builder()
            .child(&gallery.folder_sectioned_root)
            .build();
        gallery.attach_sectioned_folder_scroll(&wall_scroll);
        let stack = gtk::Stack::new();
        stack.add_child(&grid_scroll);
        stack.add_child(&wall_scroll);
        let window = gtk::Window::builder()
            .default_width(900)
            .default_height(600)
            .child(&stack)
            .build();
        window.present();
        let settle = |milliseconds: u64| {
            let until = Instant::now() + Duration::from_millis(milliseconds);
            let context = glib::MainContext::default();
            while Instant::now() < until || gallery.stream_building() {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let sort = PhotoSort {
            field: SortField::Name,
            direction: SortDirection::Ascending,
        };
        let mut failures = Vec::new();
        for layout in [
            grid::PhotoLayout::Grid,
            grid::PhotoLayout::PhotoWall,
            grid::PhotoLayout::Masonry,
            grid::PhotoLayout::Honeycomb,
        ] {
            gallery.set_layout(layout);
            let scroll = if layout == grid::PhotoLayout::Grid {
                &grid_scroll
            } else {
                &wall_scroll
            };
            stack.set_visible_child(scroll);
            for album in [72, 73, 71] {
                refresh_grid_for_navigation(
                    &connection,
                    sidebar::SidebarFilter::Album(album),
                    sort,
                    &gallery,
                );
                settle(500);
                let value = gallery.scroll_position();
                if value != 0.0 {
                    failures.push(format!("{layout:?} album {album}: {value:.0}"));
                }
                let adjustment = scroll.vadjustment();
                adjustment.set_value(2_000.0);
                settle(150);
                let place = gallery.scroll_position();
                assert!(place > 1_500.0, "{layout:?}: scrolled down");
                // Coming back to the same photos keeps the place.
                refresh_grid_for_navigation(
                    &connection,
                    sidebar::SidebarFilter::Album(album),
                    sort,
                    &gallery,
                );
                settle(250);
                assert!((gallery.scroll_position() - place).abs() < 1.0, "{layout:?}: place kept");
            }
        }
        assert!(failures.is_empty(), "opened part way down: {failures:#?}");
        window.close();
        drop(connection);
        std::fs::remove_dir_all(test_dir).unwrap();
    }

    fn check_folder_navigation_presentation(legacy: bool, layout: grid::PhotoLayout, rapid: bool) {
        use super::*;

        struct LegacyFolderListGuard(Option<std::ffi::OsString>);
        impl Drop for LegacyFolderListGuard {
            fn drop(&mut self) {
                if let Some(value) = self.0.take() {
                    std::env::set_var("PICASA_LEGACY_FOLDER_LIST", value);
                } else {
                    std::env::remove_var("PICASA_LEGACY_FOLDER_LIST");
                }
            }
        }

        gtk::init().unwrap();
        let _legacy_guard = LegacyFolderListGuard(std::env::var_os("PICASA_LEGACY_FOLDER_LIST"));
        if legacy {
            std::env::set_var("PICASA_LEGACY_FOLDER_LIST", "1");
        } else {
            std::env::remove_var("PICASA_LEGACY_FOLDER_LIST");
        }
        let test_dir = std::env::temp_dir().join(format!(
            "pic-folder-presentation-{}-{legacy}-{layout:?}-{rapid}",
            std::process::id(),
        ));
        std::fs::create_dir_all(&test_dir).unwrap();
        let connection = db::open(&test_dir.join("test.db")).unwrap();
        connection
            .execute_batch(
                "INSERT INTO folders(id,path,name,parent_id,imported_root) VALUES
                 (1,'/presentation/Before','Before',NULL,1),
                 (2,'/presentation/Target','Target',NULL,1);
                 WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<900)
                 INSERT INTO photos(path,folder_id) SELECT printf('/presentation/Before/%04d.jpg',x),1 FROM n;
                 WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<100)
                 INSERT INTO photos(path,folder_id) SELECT printf('/presentation/Target/%04d.jpg',x),2 FROM n;",
            )
            .unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let gallery = Rc::new(grid::Gallery::new(
            &[], 180, |_| {}, |_, _, _| {}, |_, _, _, _| {}, |_, _| {}, |_| {},
        ));
        gallery.set_layout(layout);
        let folders = db::folders(&connection.borrow()).unwrap();
        gallery.set_folder_catalog(&folders, &[1, 2]);
        gallery.set_grouping(grid::GroupMode::Folder, grid::GroupDate::Taken);
        let root: gtk::Widget = if legacy {
            gallery.folder_root.clone().upcast()
        } else {
            gallery.folder_sectioned_root.clone().upcast()
        };
        let scroll = gtk::ScrolledWindow::builder()
            .child(&root)
            .build();
        gallery.attach_sectioned_folder_scroll(&scroll);
        let window = gtk::Window::builder()
            .default_width(900)
            .default_height(600)
            .child(&scroll)
            .build();
        window.present();
        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !scroll.is_mapped() && Instant::now() < deadline {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(scroll.is_mapped());

        let started = Instant::now();
        let first_paint = Rc::new(Cell::new(None::<(u128, f64, f64)>));
        let first_visible_paint = Rc::new(Cell::new(None::<(u128, f64)>));
        let first_paint_for_signal = first_paint.clone();
        let first_visible_for_signal = first_visible_paint.clone();
        let scroll_for_signal = scroll.clone();
        let root_for_signal = gallery.visible_root();
        window
            .surface()
            .unwrap()
            .frame_clock()
            .connect_after_paint(move |_| {
                let adjustment = scroll_for_signal.vadjustment();
                if first_paint_for_signal.get().is_none() && adjustment.upper() > 5_000.0 {
                    first_paint_for_signal.set(Some((
                        started.elapsed().as_millis(),
                        adjustment.value(),
                        root_for_signal.opacity(),
                    )));
                }
                if first_visible_for_signal.get().is_none()
                    && adjustment.upper() > 5_000.0
                    && root_for_signal.opacity() >= 0.99
                {
                    first_visible_for_signal.set(Some((
                        started.elapsed().as_millis(),
                        adjustment.value(),
                    )));
                }
            });
        let sort = PhotoSort {
            field: SortField::Name,
            direction: SortDirection::Ascending,
        };
        if rapid {
            refresh_grid_to_folder(
                &connection,
                sidebar::SidebarFilter::Folder(1),
                "",
                sort,
                &gallery,
                1,
                "/presentation/Before".into(),
                false,
            );
            assert_eq!(gallery.visible_root().opacity(), 0.0);
        }
        refresh_grid_to_folder(
            &connection,
            sidebar::SidebarFilter::Folder(2),
            "",
            sort,
            &gallery,
            2,
            "/presentation/Target".into(),
            false,
        );
        let deadline = Instant::now() + Duration::from_secs(8);
        while (first_paint.get().is_none()
            || first_visible_paint.get().is_none()
            || gallery.scroll_position() < 5_000.0)
            && Instant::now() < deadline
        {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let (first_ms, first_value, first_opacity) =
            first_paint.get().expect("destination model was never painted");
        let (first_visible_ms, first_visible_value) = first_visible_paint
            .get()
            .expect("restored destination was never painted visibly");
        let final_value = gallery.scroll_position();
        eprintln!(
            "folder presentation legacy={legacy} layout={layout:?} rapid={rapid}: first_after_paint_ms={first_ms} first_scroll={first_value:.1} first_opacity={first_opacity:.1} first_visible_after_paint_ms={first_visible_ms} first_visible_scroll={first_visible_value:.1} restored_ms={} restored_scroll={final_value:.1}",
            started.elapsed().as_millis(),
        );
        assert!(first_visible_value - first_value > 1_000.0, "test did not catch the premature paint");
        assert!(first_opacity < 0.01, "premature destination was visible");
        assert!((first_visible_value - final_value).abs() < 1.0, "first visible viewport was not restored");
        assert!(final_value > 5_000.0, "destination scroll was not restored");
        assert_eq!(gallery.visible_root().opacity(), 1.0);
        window.close();
        drop(connection);
        std::fs::remove_dir_all(test_dir).unwrap();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn folder_navigation_hides_unrestored_destination_paint() {
        check_folder_navigation_presentation(false, grid::PhotoLayout::Grid, false);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn legacy_folder_navigation_hides_unrestored_destination_paint() {
        check_folder_navigation_presentation(true, grid::PhotoLayout::Grid, false);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn photo_wall_folder_navigation_hides_unrestored_destination_paint() {
        check_folder_navigation_presentation(false, grid::PhotoLayout::PhotoWall, false);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn masonry_folder_navigation_hides_unrestored_destination_paint() {
        check_folder_navigation_presentation(false, grid::PhotoLayout::Masonry, false);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn rapid_folder_navigation_keeps_superseded_destination_hidden() {
        check_folder_navigation_presentation(false, grid::PhotoLayout::Grid, true);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn raw_jpeg_header_stays_in_place_after_search_reveal() {
        use super::*;
        fn settle(milliseconds: u64) {
            let context = glib::MainContext::default();
            let until = Instant::now() + Duration::from_millis(milliseconds);
            while Instant::now() < until {
                while context.pending() { context.iteration(false); }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fn header(gallery: &grid::Gallery) -> Option<gtk::Label> {
            let mut child = gallery.folder_sectioned_root.first_child();
            while let Some(widget) = child {
                if let Ok(label) = widget.clone().downcast::<gtk::Label>() {
                    if label.text().contains("DCIM") { return Some(label); }
                }
                child = widget.next_sibling();
            }
            None
        }
        gtk::init().unwrap();
        let test_dir = std::env::temp_dir().join(format!("pic-pair-viewport-{}", std::process::id()));
        std::fs::create_dir_all(&test_dir).unwrap();
        let connection = db::open(&test_dir.join("test.db")).unwrap();
        connection.execute_batch(
            "INSERT INTO folders(id,path,name,parent_id,imported_root,raw_jpeg_pair_count) VALUES
             (1,'/pair-test/Before','Before',NULL,1,0),
             (2,'/pair-test/Wickus','Wickus',NULL,1,0),
             (3,'/pair-test/Wickus/DCIM','DCIM',2,0,53),
             (4,'/pair-test/ZAfter','ZAfter',NULL,1,0);
             WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000)
             INSERT INTO photos(path,folder_id) SELECT printf('/pair-test/Before/%04d.jpg',x),1 FROM n;
             WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<53)
             INSERT INTO photos(path,folder_id) SELECT printf('/pair-test/Wickus/DCIM/%04d.jpg',x),3 FROM n;
             WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<53)
             INSERT INTO photos(path,folder_id) SELECT printf('/pair-test/Wickus/DCIM/%04d.nef',x),3 FROM n;
             WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000)
             INSERT INTO photos(path,folder_id) SELECT printf('/pair-test/ZAfter/%04d.jpg',x),4 FROM n;"
        ).unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let gallery = Rc::new(grid::Gallery::new(&[], 180, |_| {}, |_, _, _| {},
            |_, _, _, _| {}, |_, _| {}, |_| {}));
        let folders = db::folders(&connection.borrow()).unwrap();
        gallery.set_folder_catalog(&folders, &[1,2,3,4]);
        gallery.set_grouping(grid::GroupMode::Folder, grid::GroupDate::Taken);
        let scroll = gtk::ScrolledWindow::builder().child(&gallery.folder_sectioned_root).build();
        gallery.attach_sectioned_folder_scroll(&scroll);
        let window = gtk::Window::builder().default_width(900).default_height(650).child(&scroll).build();
        window.present();
        let sort = PhotoSort { field: SortField::Name, direction: SortDirection::Ascending };
        crate::image_format::set_raw_jpeg_pair_mode(&connection.borrow(), crate::image_format::RawJpegPairMode::Both).unwrap();
        refresh_grid_to_folder(&connection, sidebar::SidebarFilter::Folder(2), "", sort,
            &gallery, 2, "/pair-test/Wickus".into(), true);
        let ready_deadline = Instant::now() + Duration::from_secs(5);
        while (gallery.stream_building() || header(&gallery).is_none()
            || scroll.vadjustment().value() == 0.0) && Instant::now() < ready_deadline {
            settle(25);
        }
        settle(100);
        let before = gallery.folder_sectioned_root.child_position(&header(&gallery).expect("search destination header")).1 - scroll.vadjustment().value();
        let observed = Rc::new(RefCell::new(Vec::new()));
        let observed_for_tick = observed.clone();
        let gallery_for_tick = gallery.clone();
        scroll.add_tick_callback(move |scrolled, _| {
            if let Some(label) = header(&gallery_for_tick) {
                observed_for_tick.borrow_mut().push(
                    gallery_for_tick.folder_sectioned_root.child_position(&label).1
                        - scrolled.vadjustment().value());
            }
            glib::ControlFlow::Continue
        });
        let connection_for_click = connection.clone();
        let gallery_for_click = gallery.clone();
        gallery.set_raw_jpeg_mode_changed_handler(move |mode| {
            crate::image_format::set_raw_jpeg_pair_mode(&connection_for_click.borrow(), mode).unwrap();
            refresh_grid_preserving_folder_viewport(&connection_for_click,
                sidebar::SidebarFilter::Folder(2), "", sort, &gallery_for_click);
        });
        for expected in ["JPG", "RAW", "BOTH"] {
            observed.borrow_mut().clear();
            let mut child = gallery.folder_sectioned_root.first_child();
            let mut clicked = false;
            while let Some(widget) = child {
                if let Ok(button) = widget.clone().downcast::<gtk::Button>() {
                    if button.is_visible() {
                        button.grab_focus();
                        button.emit_clicked();
                        clicked = true;
                        break;
                    }
                }
                child = widget.next_sibling();
            }
            assert!(clicked);
            settle(500);
            let after = gallery.folder_sectioned_root.child_position(&header(&gallery).expect("header after toggle")).1 - scroll.vadjustment().value();
            assert!((after-before).abs() <= 1.0, "{expected} moved the header: {before} -> {after}");
            assert!(observed.borrow().iter().all(|position| (position-before).abs() <= 1.0),
                "{expected} visibly jumped during refresh: {:?}", observed.borrow());
        }
        window.close();
        drop(connection);
        std::fs::remove_dir_all(test_dir).unwrap();
    }

    #[test]
    fn rename_rejects_paths_and_accepts_a_file_name() {
        assert!(valid_file_name("holiday photo.jpg"));
        assert!(!valid_file_name(""));
        assert!(!valid_file_name(".."));
        assert!(!valid_file_name("folder/photo.jpg"));
    }

    #[test]
    fn wallpaper_layout_preserves_portraits_and_panorama_width() {
        assert_eq!(
            wallpaper_layout(3000, 4500, 1920, 1080),
            WallpaperLayout::PortraitBlur
        );
        assert_eq!(
            wallpaper_layout(6000, 4000, 1920, 1080),
            WallpaperLayout::Cover
        );
        assert_eq!(
            wallpaper_layout(8000, 2000, 1920, 1080),
            WallpaperLayout::PanoramaBlur
        );
    }

    fn photo(
        path: &str,
        taken_at: Option<&str>,
        size_bytes: Option<i64>,
        dimensions: Option<(i64, i64)>,
        mtime: Option<i64>,
    ) -> Photo {
        Photo {
            id: 0,
            path: path.to_string(),
            folder_id: None,
            folder_path: None,
            taken_at: taken_at.map(str::to_string),
            camera: None,
            aperture: None,
            lens: None,
            shutter_speed: None,
            iso: None,
            focal_length: None,
            exposure_bias: None,
            width: dimensions.map(|value| value.0),
            height: dimensions.map(|value| value.1),
            size_bytes,
            mtime,
            added_at: mtime.unwrap_or_default(),
            rotation: 0,
            edit_recipe: String::new(),
            favorite: false,
            rating: 0,
            trashed: false,
            history_caption: None,
            section: None,
            edited_at: 0,
        }
    }

    fn folder(
        id: i64,
        path: &str,
        name: &str,
        parent_id: Option<i64>,
        imported_root: bool,
    ) -> Folder {
        Folder {
            id,
            path: path.to_string(),
            name: name.to_string(),
            parent_id,
            imported_root,
            watched: false,
            photo_count: 1,
            subfolder_count: 0,
            available: true,
        }
    }

    fn photo_in_folder(path: &str, folder_id: i64, folder_path: &str) -> Photo {
        let mut value = photo(path, Some("2024-01-01 12:00:00"), None, None, None);
        value.folder_id = Some(folder_id);
        value.folder_path = Some(folder_path.to_string());
        value
    }

    #[test]
    fn folder_stream_uses_tree_section_order_not_global_photo_sort() {
        let folders = vec![
            folder(1, "/root", "root", None, true),
            folder(2, "/root/B", "B", Some(1), false),
            folder(3, "/root/A", "A", Some(1), false),
        ];
        let mut photos = vec![
            photo_in_folder("/root/B/b.jpg", 2, "/root/B"),
            photo_in_folder("/root/A/z.jpg", 3, "/root/A"),
            photo_in_folder("/root/A/a.jpg", 3, "/root/A"),
        ];

        sort_folder_stream(
            &mut photos,
            &folders,
            PhotoSort {
                field: SortField::Name,
                direction: SortDirection::Ascending,
            },
            crate::sidebar::FolderDisplayMode::Tree,
        );

        assert_eq!(
            photos
                .iter()
                .map(|photo| (photo.folder_id, crate::source::filename(&photo.path)))
                .collect::<Vec<_>>(),
            vec![
                (Some(3), "a.jpg".to_string()),
                (Some(3), "z.jpg".to_string()),
                (Some(2), "b.jpg".to_string()),
            ]
        );
    }

    #[test]
    fn sidebar_display_mode_does_not_reorder_folder_gallery() {
        let folders = vec![
            folder(10, "/Pictures", "Pictures", None, true),
            folder(11, "/Pictures/Drone", "Drone", Some(10), false),
            folder(20, "/Data", "Data", None, true),
            folder(21, "/Data/Trips", "Trips", Some(20), false),
        ];
        let mut photos = vec![
            photo_in_folder("/Pictures/Drone/p.jpg", 11, "/Pictures/Drone"),
            photo_in_folder("/Data/Trips/d.jpg", 21, "/Data/Trips"),
        ];

        let tree_order = folder_stream_order(&folders, crate::sidebar::FolderDisplayMode::Tree);
        let flat_order =
            folder_stream_order(&folders, crate::sidebar::FolderDisplayMode::ImportedOnly);
        assert_eq!(tree_order, flat_order);

        sort_folder_stream(
            &mut photos,
            &folders,
            PhotoSort {
                field: SortField::Name,
                direction: SortDirection::Ascending,
            },
            crate::sidebar::FolderDisplayMode::ImportedOnly,
        );

        assert_eq!(
            photos.iter().map(|photo| photo.folder_id).collect::<Vec<_>>(),
            vec![Some(21), Some(11)]
        );
    }

    #[test]
    fn photo_sort_supports_names_dates_sizes_dimensions_and_ratings() {
        let mut source = vec![
            photo("/photos/z.jpg", Some("2022"), Some(20), None, Some(2)),
            photo(
                "/photos/A.jpg",
                Some("2024"),
                Some(10),
                Some((6000, 4000)),
                Some(3),
            ),
            photo("/photos/m.jpg", None, Some(30), Some((3000, 2000)), Some(1)),
        ];
        source[0].rating = 1;
        source[1].rating = 5;
        source[2].rating = 3;

        let sorted_paths = |field, direction| {
            let mut photos = source.clone();
            sort_photos(&mut photos, PhotoSort { field, direction });
            photos
                .into_iter()
                .map(|photo| photo.path)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            sorted_paths(SortField::Name, SortDirection::Ascending),
            ["/photos/A.jpg", "/photos/m.jpg", "/photos/z.jpg"]
        );
        assert_eq!(
            sorted_paths(SortField::DateTaken, SortDirection::Descending),
            ["/photos/A.jpg", "/photos/z.jpg", "/photos/m.jpg"]
        );
        assert_eq!(
            sorted_paths(SortField::FileSize, SortDirection::Descending),
            ["/photos/m.jpg", "/photos/z.jpg", "/photos/A.jpg"]
        );
        assert_eq!(
            sorted_paths(SortField::Dimensions, SortDirection::Descending),
            ["/photos/A.jpg", "/photos/m.jpg", "/photos/z.jpg"]
        );
        assert_eq!(
            sorted_paths(SortField::DateAdded, SortDirection::Ascending),
            ["/photos/m.jpg", "/photos/z.jpg", "/photos/A.jpg"]
        );
        assert_eq!(
            sorted_paths(SortField::Rating, SortDirection::Descending),
            ["/photos/A.jpg", "/photos/m.jpg", "/photos/z.jpg"]
        );
        assert_eq!(
            sorted_paths(SortField::Rating, SortDirection::Ascending),
            ["/photos/z.jpg", "/photos/m.jpg", "/photos/A.jpg"]
        );
    }

    #[test]
    fn rating_filter_supports_all_stars_and_clear() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        connection.execute_batch(
            "INSERT INTO photos(id,path,rating) VALUES
                (1,'/photos/a.jpg',0),(2,'/photos/b.jpg',0),(3,'/photos/c.jpg',1),
                (4,'/photos/d.jpg',2),(5,'/photos/e.jpg',5);",
        ).unwrap();
        for (filter, expected) in [
            (RatingFilter::Unrated, vec![0, 0]),
            (RatingFilter::One, vec![1]),
            (RatingFilter::Two, vec![2]),
            (RatingFilter::Three, vec![]),
            (RatingFilter::Four, vec![]),
            (RatingFilter::Five, vec![5]),
            (RatingFilter::AllStars, vec![1, 2, 5]),
            (RatingFilter::All, vec![0, 0, 1, 2, 5]),
        ] {
            // The rating is part of the query, applied once.
            let scope = db::BrowseScope { rating: filter, ..db::BrowseScope::default() };
            let mut ratings = db::browse_photos(&connection, &scope)
                .unwrap()
                .iter()
                .map(|p| p.rating)
                .collect::<Vec<_>>();
            ratings.sort_unstable();
            assert_eq!(ratings, expected, "{filter:?}");
            assert_eq!(RatingFilter::from_key(filter.key()), filter);
        }
        assert_eq!(RatingFilter::from_key("0"), RatingFilter::Unrated);
    }

    #[test]
    fn toolbar_rating_menu_offers_every_choice_once_in_menu_order() {
        use db::FilesChoice::*;
        let menu = crate::window::rating_menu();
        assert_eq!(
            menu.iter().map(|(_, label)| *label).collect::<Vec<_>>(),
            [
                "Clear", "All Stars", "Unrated", "★ 1", "★★ 2", "★★★ 3", "★★★★ 4", "★★★★★ 5",
                "Corrupt", "Offline", "Missing", "Online", "Duplicates",
            ]
        );
        assert_eq!(menu[0].0, RatingFilter::All);
        assert_eq!(menu[8].0, RatingFilter::Files(Corrupt));
        assert_eq!(menu[11].0, RatingFilter::Files(Online));
        // Every saved key reads back as the entry it came from, so the
        // panel's typed choice always finds its toolbar check.
        for (index, (choice, _)) in menu.iter().enumerate() {
            assert_eq!(RatingFilter::from_key(choice.key()), *choice);
            assert!(menu[..index].iter().all(|(earlier, _)| earlier != choice));
        }
    }

    #[test]
    fn scan_appends_new_photos_only_to_an_unfiltered_view() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        let all = sidebar::SidebarFilter::All;
        assert!(crate::window::scan_may_append_new_photos(&browse_scope(&connection, all, "")));
        for (rating, narrowed) in
            [("", false), ("all", false), ("unrated", true), ("3", true), ("stars", true), ("online", true)]
        {
            db::set_setting(&connection, crate::window::RATING_FILTER_SETTING_KEY, rating)
                .unwrap();
            assert_eq!(
                crate::window::scan_may_append_new_photos(&browse_scope(&connection, all, "")),
                !narrowed,
                "toolbar rating {rating:?}"
            );
        }
        db::set_setting(&connection, crate::window::RATING_FILTER_SETTING_KEY, "all").unwrap();
        let mut filters = db::filters::Filters::default();
        filters.toggle(db::filters::Field::Favorite, "1".into(), true);
        filters.save(&connection).unwrap();
        assert!(!crate::window::scan_may_append_new_photos(&browse_scope(&connection, all, "")));
    }

    #[test]
    fn startup_restores_history_in_history_order() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        connection.execute_batch(
            "INSERT INTO folders(id,path,name) VALUES (1,'/photos','photos');
             INSERT INTO photos(id,path,folder_id) VALUES
                (1,'/photos/a.jpg',1),(2,'/photos/b.jpg',1),
                (3,'/photos/c.jpg',1),(4,'/photos/d.jpg',1);",
        ).unwrap();
        // Edit a, then c: History lists the most recent edit first.
        for id in [1, 3] {
            db::commit_edit_recipes(&connection, &[(id, format!("edit-{id}"))], "Edit", None)
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let history = db::browse_photos(
            &connection,
            &browse_scope(&connection, sidebar::SidebarFilter::History, ""),
        )
            .unwrap()
            .iter()
            .map(|photo| photo.id)
            .collect::<Vec<_>>();
        assert_eq!(history, [3, 1]);

        // History's own saved sort, by default Date edited, newest first.
        let by_edit = crate::window::saved_sort(&connection, sidebar::SidebarFilter::History);
        // What startup lists (build.rs): the grid refresh's pipeline.
        let restored = crate::window::photo_list(
            &connection,
            &crate::window::PhotoListRequest::for_view(
                &connection,
                sidebar::SidebarFilter::History,
                "",
                by_edit,
            ),
        )
        .unwrap();
        assert_eq!(restored.photos.iter().map(|photo| photo.id).collect::<Vec<_>>(), history);
    }

    #[test]
    fn sidebar_rating_destinations_are_independent_of_toolbar_and_favourites() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        connection.execute_batch(
            "INSERT INTO folders(id,path,name) VALUES (1,'/photos','photos');
             INSERT INTO photos(id,path,folder_id,favorite,rating,trashed) VALUES
                (1,'/photos/favourite-unrated.jpg',1,1,0,0),
                (2,'/photos/favourite-rated.jpg',1,1,2,0),
                (3,'/photos/other-three.jpg',1,0,3,0),
                (4,'/photos/other-five.jpg',1,0,5,0),
                (5,'/photos/trashed.jpg',1,0,4,1);",
        ).unwrap();

        // The toolbar rating is saved, as the toolbar does, so the SQL query
        // sees it too; the sidebar rating destinations must still ignore it.
        for (toolbar_key, toolbar) in [
            ("unrated", RatingFilter::Unrated),
            ("3", RatingFilter::Three),
            ("all", RatingFilter::All),
        ] {
            db::set_setting(&connection, crate::window::RATING_FILTER_SETTING_KEY, toolbar_key)
                .unwrap();

            let ratings_scope = browse_scope(&connection, sidebar::SidebarFilter::Ratings, "");
            assert_eq!(ratings_scope.rating, toolbar);
            assert_eq!(ratings_scope.effective_rating(), RatingFilter::AllStars);
            assert_eq!(
                grid_ids(&connection, sidebar::SidebarFilter::Ratings),
                [2, 3, 4],
                "Ratings with toolbar {toolbar_key}"
            );
            assert_eq!(
                grid_ids(&connection, sidebar::SidebarFilter::Rating(5)),
                [4],
                "Rating(5) with toolbar {toolbar_key}"
            );
        }
        db::set_setting(&connection, crate::window::RATING_FILTER_SETTING_KEY, "all").unwrap();

        // The toolbar button says so where its filter does not apply.
        for collection in [sidebar::SidebarFilter::Ratings, sidebar::SidebarFilter::Rating(3)] {
            assert!(!crate::window::toolbar_rating_applies(collection));
            assert_eq!(
                crate::window::rating_filter_tooltip(collection, RatingFilter::Unrated),
                "Filter unavailable in Ratings"
            );
        }
        for collection in [
            sidebar::SidebarFilter::All,
            sidebar::SidebarFilter::Favorites,
            sidebar::SidebarFilter::RecentlyAdded,
            sidebar::SidebarFilter::History,
            sidebar::SidebarFilter::Album(1),
            sidebar::SidebarFilter::Folder(1),
        ] {
            assert!(crate::window::toolbar_rating_applies(collection));
            assert_eq!(
                crate::window::rating_filter_tooltip(collection, RatingFilter::Unrated),
                RatingFilter::Unrated.tooltip()
            );
        }

        assert_eq!(grid_ids(&connection, sidebar::SidebarFilter::Favorites), [1, 2]);
        assert_eq!(grid_ids(&connection, sidebar::SidebarFilter::All), [1, 2, 3, 4]);
    }

    /// The photo ids a grid refresh lists for `filter` (no search), sorted.
    fn grid_ids(connection: &Connection, filter: sidebar::SidebarFilter) -> Vec<i64> {
        let by_name = PhotoSort { field: SortField::Name, direction: SortDirection::Ascending };
        let request = crate::window::PhotoListRequest::for_view(connection, filter, "", by_name);
        let photos = crate::window::photo_list(connection, &request).unwrap().photos;
        let mut ids = photos.iter().map(|photo| photo.id).collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn browse_scope_maps_every_sidebar_destination() {
        use db::Destination as D;
        use sidebar::SidebarFilter as F;
        for (filter, destination) in [
            (F::Library, D::AllPhotos),
            (F::All, D::AllPhotos),
            (F::RecentlyAdded, D::AllPhotos),
            // The Folder stream holds every folder; the folder is a scroll target.
            (F::Folder(7), D::AllPhotos),
            (F::Favorites, D::Favorites),
            (F::Ratings, D::Ratings),
            (F::Rating(4), D::Rating(4)),
            (F::History, D::History),
            (F::Albums, D::Albums),
            (F::Album(3), D::Album(3)),
        ] {
            assert_eq!(browse_destination(filter, ""), destination, "{filter:?}");
            // A search is library-wide, whatever was selected.
            assert_eq!(browse_destination(filter, "beach"), D::AllPhotos, "{filter:?} + search");
        }
        // The toolbar rating, the saved metadata filters and the search are loaded with it.
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        db::set_setting(&connection, crate::window::RATING_FILTER_SETTING_KEY, "2").unwrap();
        let mut filters = db::filters::Filters::default();
        filters.toggle(db::filters::Field::Camera, "Canon".into(), true);
        filters.save(&connection).unwrap();
        let scope = browse_scope(&connection, F::Album(3), "");
        assert_eq!(
            scope,
            db::BrowseScope {
                destination: D::Album(3),
                search: String::new(),
                rating: RatingFilter::Two,
                filters,
                history_kind: db::HistoryKind::All,
            }
        );
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn rating_filter_refresh_invalidates_previous_folder_membership() {
        use super::*;
        gtk::init().unwrap();
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let mut photos = vec![photo("/photos/unrated.jpg", None, None, None, None),
                              photo("/photos/rated.jpg", None, None, None, None)];
        photos[0].id = 1;
        photos[1].id = 2;
        photos[1].rating = 2;
        let gallery = Rc::new(grid::Gallery::new(&[], 180, |_| {}, |_, _, _| {},
            |_, _, _, _| {}, |_, _| {}, |_| {}));
        gallery.set_grouping(grid::GroupMode::Folder, grid::GroupDate::Taken);
        gallery.replace(&photos);
        gallery.set_grouping(grid::GroupMode::None, grid::GroupDate::Taken);
        assert!(gallery.can_restore_folder_cache());
        // A plain view switch must retain the previous Folder stream for
        // Open in Folder, even though the newly displayed view uses another
        // photo model. This is the previously unconditional invalidation.
        refresh_grid_for_navigation(
            &connection,
            sidebar::SidebarFilter::RecentlyAdded,
            PhotoSort { field: SortField::Name, direction: SortDirection::Ascending },
            &gallery,
        );
        assert!(gallery.can_restore_folder_cache());
        db::set_setting(&connection.borrow(), RATING_FILTER_SETTING_KEY, "unrated").unwrap();
        // Changing the filter on a non-photo page must invalidate the hidden cache too.
        refresh_grid(&connection, sidebar::SidebarFilter::Albums, "",
            PhotoSort { field: SortField::Name, direction: SortDirection::Ascending }, &gallery);
        assert!(!gallery.can_restore_folder_cache());
        photos.retain(|photo| photo.rating == 0);
        gallery.set_grouping(grid::GroupMode::Folder, grid::GroupDate::Taken);
        gallery.replace(&photos);
        assert_eq!(gallery.photo_objects().iter().map(|p| p.id()).collect::<Vec<_>>(), [1]);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_gallery_shown_now_drops_an_older_refresh() {
        use super::*;
        gtk::init().unwrap();
        let directory = std::env::temp_dir().join(format!("pic-stale-refresh-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("library.db");
        let _ = std::fs::remove_file(&path);
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        connection.execute_batch(
            "INSERT INTO photos(id,path) VALUES (1,'/old/a.jpg'),(2,'/old/b.jpg'),(3,'/old/c.jpg');",
        ).unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let gallery = Rc::new(grid::Gallery::new(&[], 180, |_| {}, |_, _, _| {},
            |_, _, _, _| {}, |_, _| {}, |_| {}));
        // A refresh still running when a library switch or collection
        // navigation shows its own list must not land on top of it.
        refresh_grid(&connection, sidebar::SidebarFilter::All, "",
            PhotoSort { field: SortField::Name, direction: SortDirection::Ascending }, &gallery);
        let mut newer = photo("/new/z.jpg", None, None, None, None);
        newer.id = 9;
        show_photo_list_now(&gallery, PhotoList { photos: vec![newer], ..PhotoList::default() });
        let context = glib::MainContext::default();
        let end = std::time::Instant::now() + std::time::Duration::from_millis(1500);
        while std::time::Instant::now() < end {
            context.iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(gallery.photo_objects().iter().map(|p| p.id()).collect::<Vec<_>>(), [9]);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn rating_filter_refresh_uses_persisted_edits_and_preserves_query_scope() {
        use crate::db;
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        connection.execute_batch(
            "INSERT INTO folders(id,path,name) VALUES (1,'/photos','photos');
             INSERT INTO photos(id,path,folder_id,favorite,rating) VALUES
                (1,'/photos/keep.jpg',1,1,0),
                (2,'/photos/keep-rated.jpg',1,1,2),
                (3,'/photos/keep-other-folder.jpg',2,1,0),
                (4,'/photos/keep-not-favorite.jpg',1,0,0),
                (5,'/photos/different.jpg',1,1,0);
             INSERT INTO albums(id,name) VALUES (1,'album');
             INSERT INTO album_photos(album_id,photo_id) VALUES (1,1),(1,2);"
        ).unwrap();
        let refresh = || {
            let scope = db::BrowseScope {
                destination: db::Destination::Folder(1),
                search: "keep".into(),
                rating: RatingFilter::Unrated,
                ..db::BrowseScope::default()
            };
            let mut photos = db::browse_photos(&connection, &scope).unwrap();
            photos.retain(|photo| photo.favorite);
            photos.iter().map(|p| p.id).collect::<Vec<_>>()
        };
        assert_eq!(refresh(), [1]);
        for rating in 1..=5 {
            db::set_rating_for_photos(&connection, &[1], rating).unwrap();
            assert!(refresh().is_empty());
            db::set_rating_for_photos(&connection, &[1], 0).unwrap();
            assert_eq!(refresh(), [1]);
        }
        db::set_rating_for_photos(&connection, &[2], 0).unwrap();
        let mut ids = refresh();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2]);
        db::set_rating_for_photos(&connection, &[1], 3).unwrap();
        let album = db::browse_photos(
            &connection,
            &db::BrowseScope {
                destination: db::Destination::Album(1),
                rating: RatingFilter::Unrated,
                ..db::BrowseScope::default()
            },
        )
        .unwrap();
        assert_eq!(album.iter().map(|p| p.id).collect::<Vec<_>>(), [2]);
    }

}
