include!("dialogs.rs");
include!("navigation.rs");

pub fn build(app: &adw::Application, connection: Connection) -> adw::ApplicationWindow {
    let build_started = Instant::now();
    crate::startup_trace::mark("window_build_start", None);
    let window = adw::ApplicationWindow::new(app);
    {
        let first_tick = Rc::new(Cell::new(false));
        let first_tick_for_map = first_tick.clone();
        window.connect_map(move |window| {
            let mapped_at = Instant::now();
            crate::startup_trace::mark("window_map", crate::startup_trace::present_started());
            if let Some(surface) = window.surface() {
                let clock = surface.frame_clock();
                let updated = Rc::new(Cell::new(false));
                let updated_once = updated.clone();
                clock.connect_update(move |_| {
                    if !updated_once.replace(true) {
                        crate::startup_trace::mark("first_frame_update", Some(mapped_at));
                    }
                });
                let laid_out = Rc::new(Cell::new(false));
                let laid_out_once = laid_out.clone();
                clock.connect_layout(move |_| {
                    if !laid_out_once.replace(true) {
                        crate::startup_trace::mark("first_frame_layout", Some(mapped_at));
                    }
                });
                let painted_frame = Rc::new(Cell::new(false));
                let painted_frame_once = painted_frame.clone();
                clock.connect_paint(move |_| {
                    if !painted_frame_once.replace(true) {
                        crate::startup_trace::mark("first_frame_paint", Some(mapped_at));
                    }
                });
                let painted = Rc::new(Cell::new(false));
                let painted_once = painted.clone();
                let weak_window = window.downgrade();
                clock.connect_after_paint(move |_| {
                    if !painted_once.replace(true) {
                        crate::startup_trace::mark("first_after_paint", Some(mapped_at));
                        if std::env::var_os("PIC_STARTUP_TRACE").is_some() {
                            let renderer = weak_window
                                .upgrade()
                                .and_then(|window| window.renderer());
                            match renderer {
                                Some(renderer) => eprintln!(
                                    "PIC_STARTUP renderer={} realized={}",
                                    renderer.type_().name(),
                                    renderer.is_realized(),
                                ),
                                None => eprintln!("PIC_STARTUP renderer=unavailable realized=false"),
                            }
                        }
                    }
                });
            }
            if !first_tick_for_map.replace(true) {
                window.add_tick_callback(move |_, _| {
                    crate::startup_trace::mark("first_frame_tick", Some(mapped_at));
                    glib::ControlFlow::Break
                });
            }
        });
    }
    window.set_title(Some("PIC"));
    let connection = Rc::new(RefCell::new(connection));
    let session = SessionState::load(&*connection.borrow());
    window.set_default_size(session.window.width, session.window.height);
    if session.window.maximized {
        window.maximize();
    }

    // Opening clears the session-only filters (rating, metadata) before any
    // query, exactly as a library switch does.
    let library_settings = library_settings::LibrarySettings::open(&connection.borrow())
        .unwrap_or_else(|error| {
            eprintln!("Could not clear the metadata filters at startup: {error}");
            library_settings::LibrarySettings::read(&connection.borrow())
        });
    let startup_catalog_started = Instant::now();
    // Watch mounts before the first folder read, then open the library's
    // roots (local ones answered within a short wait, shares probed in the
    // background): a drive mounted at any point of startup is seen.
    install_mount_watch(&window);
    open_library_roots(&connection.borrow());
    let folders = db::folders(&connection.borrow()).unwrap_or_default();
    crate::source::replace_folder_availability(db::folder_reachability(&folders));
    let startup_roots_version = crate::source::roots().version();
    let folder_cache = Rc::new(RefCell::new(folders.clone()));
    // The sidebar counts whole albums (never under a rating left saved by
    // the last session; it is reset below).
    let albums = AlbumList::sidebar_albums(&connection.borrow());
    let sidebar_counts = db::sidebar_counts(&connection.borrow()).unwrap_or_default();
    let initial_filter = if sidebar_counts.photos == 0 {
        sidebar::SidebarFilter::Library
    } else {
        session.view(SessionEntry::Startup, &folders, &albums)
    };
    let saved_view_photo_id = session.view_anchor;
    // "Activated" means the photo most recently opened in the viewer. Keep
    // that identity separate from ordinary selection and viewport scrolling.
    let last_activated_photo_id = Rc::new(Cell::new(session.activated_photo));
    let saved_view_scroll = session.gallery_scroll;
    let saved_albums_scroll = session.albums_scroll;
    crate::startup_trace::mark("startup_catalog_metadata", Some(startup_catalog_started));
    // History keeps its own sort; every other view shares the Library one.
    let sort = Rc::new(Cell::new(saved_sort(&connection.borrow(), initial_filter)));
    // Rating filtering is session-only (LibrarySettings::open cleared the
    // saved one). Starting PIC with a stale saved star filter is surprising
    // and can make rating shortcuts appear to throw the gallery around or
    // hide the photo immediately.
    let rating_filter = Rc::new(Cell::new(RatingFilter::All));
    let group_mode = Rc::new(Cell::new(library_settings.group_mode));
    let startup_photos_started = Instant::now();
    // The same pipeline as a grid refresh (History in its own order).
    let startup_list = photo_list(
        &connection.borrow(),
        &PhotoListRequest::for_view(&connection.borrow(), initial_filter, "", sort.get()),
    )
    .unwrap_or_default();
    crate::startup_trace::mark("startup_photo_query", Some(startup_photos_started));
    let startup_pairing = (startup_list.pair_mode, startup_list.pair_folders);
    let startup_photos = Rc::new(startup_list.photos);
    crate::startup_trace::mark("database_photos_sorted", Some(build_started));
    if std::env::var_os("PIC_STARTUP_TRACE").is_some() {
        eprintln!(
            "PIC_STARTUP stage=library_counts elapsed_ms={} duration_ms=0 photos={} displayed={} folders={} albums={} scan=disabled rss_mb={}",
            crate::startup_trace::elapsed_ms(),
            sidebar_counts.photos,
            startup_photos.len(),
            folders.len(),
            albums.len(),
            crate::diagnostics::rss_mb()
        );
    }

    let info = Rc::new(InfoBar::new_with_settings(Some(connection.clone())));
    info.clear_photo();
    // The one owner of the Properties inspector's presentation.
    let properties = PropertiesWidgets::new(info.clone());

    let lightbox = Rc::new(Lightbox::new());
    // The front surface is read live from these three; see front_surface.rs.
    let main_stack = gtk::Stack::new();
    let date_browser_slot: Rc<RefCell<Option<date_browser::DateBrowser>>> = Rc::new(RefCell::new(None));
    let date_browser_active = Rc::new(Cell::new(false));
    let front = FrontSurface::new(
        &main_stack,
        &lightbox,
        date_browser_active.clone(),
        date_browser_slot.clone(),
    );
    // Compare Mode (candidate 38): a cover over the gallery like the viewer.
    // Wired to the gallery, InfoBar and slider below, once they exist.
    let compare = CompareWidgets::new(&lightbox);
    front.attach_compare(compare.root());
    let properties_for_lightbox = properties.clone();
    let info_for_lightbox = info.clone();
    let last_activated_for_lightbox = last_activated_photo_id.clone();
    let connection_for_lightbox = connection.clone();

    // Appearance themes are discovered from the themes folder at runtime; the
    // engine applies them, persists the choice, and is shared with the
    // Settings → Themes picker (the single theme list in the app).
    let display = gtk::gdk::Display::default().expect("a display is required");
    let theme_engine = crate::window::theme::ThemeEngine::new(
        display.clone(),
        connection.clone(),
        lightbox.clone(),
    );
    let photostrip_picks = viewer_photostrip::Picks::new(&lightbox, &info);
    let edit_photostrip = edit_photostrip::EditPhotostrip::new(&connection);
    let photostrip = viewer_photostrip::build(&lightbox, &connection, &photostrip_picks);
    let show_in_photostrip = {
        let edit_strip = Some(&edit_photostrip);
        viewer_photostrip::follow(&lightbox, &photostrip, edit_strip)
    };
    let picks_for_lightbox = photostrip_picks.clone();
    lightbox.set_photo_changed_handler(move |photo| {
        show_in_photostrip();
        // Before the InfoBar moves on to the new photo.
        picks_for_lightbox.photo_changed(&photo);
        // A photo opened from outside the library is not a gallery position
        // to return to, so it never becomes the session's activated photo.
        if !photo.is_outside_library() {
            last_activated_for_lightbox.set(Some(photo.id()));
            if let Err(error) = record_session(
                &*connection_for_lightbox.borrow(),
                SessionChange::ActivatedPhoto(photo.id()),
            ) {
                eprintln!("Could not save last activated photo: {error}");
            }
        }
        info_for_lightbox.show_lightbox_photo(&photo);
        properties_for_lightbox.show_photo(PropertiesSurface::Lightbox, Some(&photo));
        // Navigating to another photo restores the viewer's normal fit state.
        info_for_lightbox.one_to_one.set_active(false);
    });

    // Space opens the fullscreen viewer from the gallery. While the viewer
    // is open, it toggles between fit and 1:1 viewing.
    // The actual open action is installed after Gallery exists.
    let space_open_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let edit_space_slot: Rc<RefCell<Option<Rc<dyn Fn() -> bool>>>> = Rc::new(RefCell::new(None));
    let edit_escape_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    // The sidebar click's destination bookkeeping, filled by layout.rs and
    // shared with collection navigation.
    let enter_destination_slot: Rc<RefCell<Option<Rc<dyn Fn(sidebar::SidebarFilter)>>>> =
        Rc::new(RefCell::new(None));
    let date_browser_exit_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let date_browser_discard_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let date_browser_back_slot: Rc<RefCell<Option<Rc<dyn Fn() -> bool>>>> = Rc::new(RefCell::new(None));
    let date_browser_forward_slot: Rc<RefCell<Option<Rc<dyn Fn() -> bool>>>> = Rc::new(RefCell::new(None));
    let date_browser_resume_slot: Rc<RefCell<Option<Rc<dyn Fn(Option<(i32, u32)>, Option<i64>)>>>> = Rc::new(RefCell::new(None));
    let search_popup_slot: Rc<RefCell<Option<gtk::Popover>>> = Rc::new(RefCell::new(None));
    let space_toggle_in_progress = Rc::new(Cell::new(false));
    // Initialized before window shortcuts; wired after the layout is assembled.
    let immersive_active = Rc::new(Cell::new(false));
    // `immersive_sidebar_shown` is the single authority for the temporary
    // navigation overlay of an immersive session. The responsive breakpoint,
    // the compact rail and the persistent pin flag all defer to it while an
    // immersive session is active: the sidebar is either hidden or a
    // temporary overlay that hides again when the pointer leaves it.
    let immersive_sidebar_shown = Rc::new(Cell::new(false));
    let immersive_toggle_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let immersive_reveal_search_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let immersive_hide_search_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let gallery_keys_slot: Rc<RefCell<Option<key_dispatch::GalleryKeys>>> =
        Rc::new(RefCell::new(None));
    // Compare Mode's key commands, filled once its adapter exists.
    let compare_keys_slot: Rc<RefCell<Option<Rc<dyn Fn(key_dispatch::KeyCommand) -> bool>>>> =
        Rc::new(RefCell::new(None));
    // The collage's Undo and Redo, filled once the collage page exists.
    let collage_keys_slot: Rc<RefCell<Option<Rc<dyn Fn(key_dispatch::KeyCommand) -> bool>>>> =
        Rc::new(RefCell::new(None));
    // The photo editor's Undo, Redo and Export, filled with the edit page.
    let editor_keys_slot: Rc<RefCell<Option<Rc<dyn Fn(key_dispatch::KeyCommand) -> bool>>>> =
        Rc::new(RefCell::new(None));
    // Opens Settings, filled once the Settings window's inputs exist.
    #[allow(clippy::type_complexity)]
    let settings_slot: Rc<RefCell<Option<Rc<dyn Fn(Option<&'static str>)>>>> =
        Rc::new(RefCell::new(None));
    // The open destination, and the sidebar click that changes it (filled by
    // layout.rs): mouse Back goes from an album to the Albums page.
    let filter = NavigationFilter::new(initial_filter);
    let library_navigation_slot: Rc<RefCell<Option<Rc<dyn Fn(sidebar::SidebarFilter)>>>> =
        Rc::new(RefCell::new(None));
    // Help's Escape: whether it is open, and how to close it. Filled once the
    // Library home exists.
    #[allow(clippy::type_complexity)]
    let help_keys_slot: Rc<RefCell<Option<(Rc<dyn Fn() -> bool>, Rc<dyn Fn()>)>>> =
        Rc::new(RefCell::new(None));

    let search_entry_slot: Rc<RefCell<Option<gtk::SearchEntry>>> = Rc::new(RefCell::new(None));
    include!("shortcuts.rs");

    let info_for_grid = info.clone();
    let lightbox_for_grid = lightbox.clone();
    let front_for_grid_selection = front.clone();
    let properties_for_grid_selection = properties.clone();
    let search_text = Rc::new(RefCell::new(String::new()));
    let search_suppressed = Rc::new(Cell::new(false));
    let cleared_search_query = Rc::new(RefCell::new(None::<String>));
    let search_debounce: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    // Where the gallery lands when the viewer closes (candidate 86).
    let viewer_return = Rc::new(RefCell::new(ViewerReturn::new()));
    let gallery_for_actions: Rc<RefCell<Weak<grid::Gallery>>> = Rc::new(RefCell::new(Weak::new()));
    let sidebar_for_unavailable: Rc<RefCell<Option<gtk::ScrolledWindow>>> =
        Rc::new(RefCell::new(None));
    let sidebar_selection_slot: Rc<RefCell<Option<gtk::ScrolledWindow>>> =
        Rc::new(RefCell::new(None));
    let create_album_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let create_album: Rc<dyn Fn()> = {
        let slot = create_album_slot.clone();
        Rc::new(move || {
            if let Some(callback) = slot.borrow().as_ref() {
                callback();
            }
        })
    };
    let import_folder_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let sd_import_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let edit_open_slot: Rc<RefCell<Option<Rc<dyn Fn(i64)>>>> = Rc::new(RefCell::new(None));
    let scrapbook_export_slot: Rc<RefCell<Option<Rc<dyn Fn(i64)>>>> =
        Rc::new(RefCell::new(None));
    let scrapbook_export_photo: Rc<dyn Fn(i64)> = {
        let slot = scrapbook_export_slot.clone();
        Rc::new(move |id| {
            if let Some(export) = slot.borrow().as_ref() {
                export(id);
            }
        })
    };
    let edit_clipboard: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let open_edit: Rc<dyn Fn(i64)> = {
        let slot = edit_open_slot.clone();
        Rc::new(move |id| {
            if let Some(callback) = slot.borrow().as_ref() {
                callback(id);
            }
        })
    };
    // Filled with the shared export (anchored on a photo) once it is
    // built; the InfoBar button and the context-menu Export item use it.
    type ExportAnchored = Rc<dyn Fn(&crate::photo_object::PhotoObject)>;
    let export_slot: Rc<RefCell<Option<ExportAnchored>>> = Rc::new(RefCell::new(None));
    let export_photos: ExportAnchored = {
        let slot = export_slot.clone();
        Rc::new(move |photo| {
            if let Some(callback) = slot.borrow().as_ref() {
                callback(photo);
            }
        })
    };
    let collage_open_slot: Rc<RefCell<Option<Rc<dyn Fn(Vec<i64>)>>>> =
        Rc::new(RefCell::new(None));
    let collage_add_mode_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let collage_prepare_add_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let collage_close_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let open_collage: Rc<dyn Fn(Vec<i64>)> = {
        let slot = collage_open_slot.clone();
        Rc::new(move |ids| {
            if let Some(callback) = slot.borrow().as_ref() {
                callback(ids);
            }
        })
    };
    let refresh_folder_slot: Rc<
        RefCell<Option<Rc<dyn Fn(PhotoScanRequestReason, String)>>>,
    > =
        Rc::new(RefCell::new(None));

    // Folder watching (candidate 87): `FolderWatcher` keeps the monitors in
    // line with the watched folders; rebuilding is incremental, so it is safe
    // to call after every scan, mount change or watch toggle.
    let watch_trace = std::env::var_os("PIC_WATCH_TRACE").is_some();
    let folder_watcher = folder_watch_gio::FolderWatcher::new();
    let rebuild_folder_watches: Rc<dyn Fn()> = {
        let connection = connection.clone();
        let folder_watcher = folder_watcher.clone();
        Rc::new(move || folder_watcher.rebuild(&connection))
    };
    let import_folder: Rc<dyn Fn()> = {
        let slot = import_folder_slot.clone();
        Rc::new(move || {
            if let Some(callback) = slot.borrow().as_ref() {
                callback();
            }
        })
    };
    let add_network_share_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let add_network_share: Rc<dyn Fn()> = {
        let slot = add_network_share_slot.clone();
        Rc::new(move || {
            if let Some(callback) = slot.borrow().as_ref() {
                callback();
            }
        })
    };
    let delete_album_slot: Rc<RefCell<Option<Rc<dyn Fn(i64)>>>> = Rc::new(RefCell::new(None));
    let delete_album: Rc<dyn Fn(i64)> = {
        let slot = delete_album_slot.clone();
        Rc::new(move |album_id| {
            if let Some(callback) = slot.borrow().as_ref() {
                callback(album_id);
            }
        })
    };
    let availability_refresh_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let availability_refresh: Rc<dyn Fn()> = {
        let refresh_filtered_gallery: Rc<dyn Fn()> = {
            let connection = connection.clone();
            let gallery = gallery_for_actions.clone();
            let filter = filter.clone();
            let search = search_text.clone();
            let sort = sort.clone();
            let rating_filter = rating_filter.clone();
            Rc::new(move || {
                if rating_filter
                    .get()
                    .files_choice()
                    .is_some_and(|choice| choice.row().follows_availability)
                {
                    if let Some(gallery) = gallery.borrow().upgrade() {
                        refresh_grid(&connection, filter.get(), &search.borrow(), sort.get(), &gallery);
                    }
                }
            })
        };
        debug_assert!(PhotoScanRequestReason::AvailabilityUpdate
            .scan_kind()
            .is_none());
        attach_availability_ui(AvailabilityUi {
            connection: connection.clone(),
            folder_cache: folder_cache.clone(),
            gallery: gallery_for_actions.clone(),
            sidebar: sidebar_for_unavailable.clone(),
            on_unavailable: availability_refresh_slot.clone(),
            refresh_filtered_gallery,
            rebuild_folder_watches: rebuild_folder_watches.clone(),
            shown_version: Cell::new(startup_roots_version),
            reading: Cell::new(false),
            queued: Cell::new(None),
        });
        Rc::new(refresh_availability_now)
    };
    availability_refresh_slot.replace(Some(availability_refresh.clone()));
    // The one owner of the album surfaces; the sidebar and the Albums home
    // are attached once they are built.
    let album_list = AlbumList::new(connection.clone(), filter.clone());
    album_list.attach_sidebar(sidebar_for_unavailable.clone(), delete_album.clone());
    let album_home_click_slot: Rc<RefCell<Option<Rc<dyn Fn(i64)>>>> =
        Rc::new(RefCell::new(None));
    // Set by the toolbar: shows the current destination's rating filter
    // scope and saved sort. Called wherever the destination changes.
    let toolbar_destination_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let folder_navigation_slot: Rc<RefCell<Option<Rc<dyn Fn(i64, i64)>>>> =
        Rc::new(RefCell::new(None));
    // Open in Folder keeps this exact target alive briefly so a sidebar
    // Tree-mode reorder cannot replace it with a generic folder-header scroll.
    let open_in_folder_exact_target: Rc<Cell<Option<i64>>> = Rc::new(Cell::new(None));
    // Exact-photo navigation has its own readiness requirement: the new
    // folder model alone is NOT ready until the chosen image is visible.
    let open_in_folder_revealed: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let navigate_to_folder: Rc<dyn Fn(i64, i64)> = {
        let slot = folder_navigation_slot.clone();
        Rc::new(move |folder_id, photo_id| {
            if let Some(callback) = slot.borrow().as_ref() {
                callback(folder_id, photo_id);
            }
        })
    };
    let context_menu_host: Rc<RefCell<Option<glib::WeakRef<gtk::Overlay>>>> =
        Rc::new(RefCell::new(None));
    let operation_progress = OperationProgressUi::new();
    operation_progress.show_library(&connection.borrow());
    {
        let (located_sender, located_receiver) = std::sync::mpsc::channel::<(i64, i64)>();
        let sender = located_sender.clone();
        let connection_for_lookup = connection.clone();
        operation_progress.set_locate_handler(Rc::new(move |path| {
            let sender = sender.clone();
            let database = db::connection_path(&connection_for_lookup.borrow()).unwrap_or_default();
            std::thread::spawn(move || {
                let Ok(connection) = db::open_existing(&database) else { return };
                let Ok(Some(photo)) = db::photo_by_path(&connection, &path.to_string_lossy()) else { return };
                if let Some(folder_id) = photo.folder_id { let _ = sender.send((folder_id, photo.id)); }
            });
        }));
        let navigate = navigate_to_folder.clone();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            while let Ok((folder_id, photo_id)) = located_receiver.try_recv() {
                navigate(folder_id, photo_id);
            }
            glib::ControlFlow::Continue
        });
    }
    // Similar photos are shown as a search: the entry's own handler runs it,
    // and clearing it goes back to the view it was asked from.
    let find_similar: Rc<dyn Fn(&crate::photo_object::PhotoObject)> = {
        let search_entry = search_entry_slot.clone();
        let reveal_search = immersive_reveal_search_slot.clone();
        let viewer_return = viewer_return.clone();
        let lightbox = Rc::downgrade(&lightbox);
        let compare = Rc::downgrade(&compare);
        Rc::new(move |photo| {
            if let Some(compare) = compare.upgrade().filter(|compare| compare.is_open()) {
                compare.close();
            }
            if let Some(lightbox) = lightbox.upgrade() {
                // The gallery goes to the results, not to the viewed photo.
                viewer_return.borrow_mut().navigation_started();
                lightbox.close();
            }
            if let Some(reveal) = reveal_search.borrow().as_ref() {
                reveal();
            }
            if let Some(entry) = search_entry.borrow().as_ref() {
                entry.set_text(&crate::similar::query(photo.id(), &photo.filename()));
            }
        })
    };
    let action_context = PhotoActionContext {
        connection: connection.clone(),
        gallery: gallery_for_actions.clone(),
        filter: filter.clone(),
        search: search_text.clone(),
        sort: sort.clone(),
        rating_filter: rating_filter.clone(),
        info: info.clone(),
        lightbox: Rc::downgrade(&lightbox),
        compare: Rc::downgrade(&compare),
        front: Rc::downgrade(&front),
        sidebar: sidebar_for_unavailable.clone(),
        on_unavailable: availability_refresh.clone(),
        navigate_to_folder: navigate_to_folder.clone(),
        open_collage: open_collage.clone(),
        open_edit: open_edit.clone(),
        find_similar,
        edit_clipboard: edit_clipboard.clone(),
        raw_auto: Rc::default(),
        export: export_photos.clone(),
        albums: album_list.clone(),
        window: window.clone().upcast::<gtk::Window>().downgrade(),
        context_menu_host: context_menu_host.clone(),
        operation_progress: operation_progress.clone(),
        properties: Rc::downgrade(&properties),
    };
    properties.set_context(action_context.clone());
    let saved_grid_thumbnail_size = library_settings.thumbnails.grid_size;
    let grid_zoom_syncing = Rc::new(Cell::new(false));
    // The one writer of what the shared zoom slider shows (zoom_slider.rs).
    let zoom_slider = ZoomSliderWidgets::new(
        &info.grid_zoom,
        grid_zoom_syncing.clone(),
        saved_grid_thumbnail_size.unwrap_or(DEFAULT_GRID_THUMBNAIL_SIZE),
    );

    // Clear the entry without rebuilding the previous sidebar view behind
    // the viewer. Its close preparation will load the result's folder there.
    let clear_search_after_result: Rc<dyn Fn()> = {
        let search_entry = search_entry_slot.clone();
        let search_text = search_text.clone();
        let suppressed = search_suppressed.clone();
        let debounce = search_debounce.clone();
        let gallery = gallery_for_actions.clone();
        let viewer_return = viewer_return.clone();
        let cleared_query = cleared_search_query.clone();
        let hide_search = immersive_hide_search_slot.clone();
        Rc::new(move || {
            // Versions are looked at one after the other: opening one keeps
            // the set, and closing the viewer comes back to it.
            if crate::similar::queried_photo(&search_text.borrow()).is_some() {
                return;
            }
            if let Some(source) = debounce.borrow_mut().take() {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| source.remove()));
            }
            if let Some(gallery) = gallery.borrow().upgrade() {
                gallery.set_search_result_activation(false);
            }
            if let Some(entry) = search_entry.borrow().as_ref() {
                if !entry.text().is_empty() {
                    if let Some(hide) = hide_search.borrow().as_ref() {
                        hide();
                    }
                    viewer_return.borrow_mut().search_cleared_for_viewer();
                    cleared_query.replace(None);
                    suppressed.set(true);
                    entry.set_text("");
                    suppressed.set(false);
                }
                leave_search_field(entry, None);
            }
            search_text.replace(String::new());
        })
    };

    let gallery_started = Instant::now();
    let gallery = Rc::new(grid::Gallery::new(
        &[],
        saved_grid_thumbnail_size.unwrap_or(DEFAULT_GRID_THUMBNAIL_SIZE),
        move |photo| {
            // A hidden gallery refresh must not replace the photo currently
            // displayed by the lightbox or its info bar.
            if front_for_grid_selection.gallery_covered() {
                return;
            }
            info_for_grid.show_gallery_focus(photo.as_ref());
            properties_for_grid_selection.show_photo(PropertiesSurface::Gallery, photo.as_ref());
        },
        {
            let availability_refresh = availability_refresh.clone();
            let clear_search_after_result = clear_search_after_result.clone();
            let filter = filter.clone();
            let search_text = search_text.clone();
            let connection = connection.clone();
            let open_edit = open_edit.clone();
            let open_collage = open_collage.clone();
            move |photos, selected_index, source| {
                if filter.get() == sidebar::SidebarFilter::History
                    && search_text.borrow().is_empty()
                {
                    if let Some(photo) = photos.get(selected_index) {
                        let is_collage = db::collage_project(&connection.borrow(), photo.id())
                            .ok()
                            .flatten()
                            .is_some();
                        if is_collage {
                            open_collage(vec![photo.id()]);
                        } else {
                            open_edit(photo.id());
                        }
                    }
                    return;
                }
                if photos
                    .get(selected_index)
                    .is_some_and(|photo| !photo.original_available())
                {
                    availability_refresh();
                }
                lightbox_for_grid.open_from_source(photos, selected_index, source);
                clear_search_after_result();
            }
        },
        {
            let action_context = action_context.clone();
            move |photo, anchor, x, y| {
                show_photo_context_menu(photo, anchor, action_context.clone(), x, y);
            }
        },
        {
            let action_context = action_context.clone();
            let availability_refresh = availability_refresh.clone();
            move |photo, anchor| {
                show_unavailable_dialog(
                    &anchor,
                    photo,
                    action_context.clone(),
                    availability_refresh.clone(),
                );
            }
        },
        {
            let connection = connection.clone();
            let zoom_slider = zoom_slider.clone();
            move |width| {
                if let Err(error) = db::set_setting(
                    &connection.borrow(),
                    GRID_THUMBNAIL_SIZE_SETTING_KEY,
                    &width.to_string(),
                ) {
                    eprintln!("Could not save grid thumbnail size: {error}");
                }

                // A gallery zoom may finish just after the viewer or the
                // editor opens; the slider then shows their zoom, not this.
                zoom_slider.show_thumbnail_width(width);
            }
        },
    ));
    // The startup list's pairing state, before the first photos are shown.
    gallery.set_raw_jpeg_mode(startup_pairing.0);
    gallery.set_raw_jpeg_pair_folders(startup_pairing.1);
    crate::startup_trace::mark("gallery_widgets_done", Some(gallery_started));
    // Multi-photo selection replaces metadata in the existing InfoBar instead
    // of drawing a second, floating count on top of the gallery. This observes
    // the same model for Grid, Folder and Photo Wall.
    const SELECTION_INFOBAR_PREVIEW_LIMIT: usize = 48;
    photostrip_picks.attach(&gallery, &photostrip);
    gallery.connect_selection_preview_changed(SELECTION_INFOBAR_PREVIEW_LIMIT, {
        let info = Rc::downgrade(&info);
        let picks = photostrip_picks.clone();
        move |count, photos| {
            if let Some(info) = info.upgrade() {
                info.show_gallery_selection(count, &photos);
            }
            picks.show();
        }
    });
    info.connect_selected_thumbnail_unselect({
        let gallery = Rc::downgrade(&gallery);
        let picks = photostrip_picks.clone();
        move |photo_id| {
            // The viewer's open photo is always one of the picked photos.
            if picks.is_open_photo(photo_id) {
                return;
            }
            if let Some(gallery) = gallery.upgrade() {
                gallery.unselect_photo_by_id(photo_id);
            }
        }
    });
    {
        let gallery = Rc::downgrade(&gallery);
        info.selection_clear.connect_clicked(move |_| {
            if let Some(gallery) = gallery.upgrade() {
                gallery.clear_keyboard_selection();
            }
        });
    }
    // No stored size (or only the untouched legacy default): adopt the
    // ~4-thumbnails-per-row view level on the first real layout.
    if saved_grid_thumbnail_size.is_none() {
        gallery.enable_auto_default_zoom();
    }

    // Called after a new sort or filter refreshed the gallery: an open
    // viewer and its photostrip take over the gallery's new list.
    let viewer_follows_gallery = {
        let front = front.clone();
        let photos = gallery.clone();
        let building = gallery.clone();
        viewer_photostrip::follow_gallery(
            &lightbox,
            move || front.current() == Front::Lightbox,
            move || photos.photo_objects(),
            move || {
                PENDING_REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed) != 0
                    || building.stream_building()
            },
        )
    };

    {
        let connection = connection.clone();
        let filter = filter.clone();
        let search_text = search_text.clone();
        let sort = sort.clone();
        let gallery_for_pairs = gallery.clone();
        let viewer_follows = viewer_follows_gallery.clone();
        gallery.set_raw_jpeg_mode_changed_handler(move |mode| {
            if let Err(error) =
                crate::image_format::set_raw_jpeg_pair_mode(&connection.borrow(), mode)
            {
                eprintln!("Could not save RAW + JPEG pair view: {error}");
                return;
            }
            let search = search_text.borrow().clone();
            refresh_grid_preserving_folder_viewport(
                &connection,
                filter.get(),
                &search,
                sort.get(),
                &gallery_for_pairs,
            );
            viewer_follows();
        });
    }

    // Resolved size for views that only need a number (album covers).
    let grid_thumbnail_size = saved_grid_thumbnail_size.unwrap_or(DEFAULT_GRID_THUMBNAIL_SIZE);

    // Corner style belongs to the whole application, not just thumbnails.
    // Balanced is the default; prior square-thumbnail settings migrate.
    crate::settings::CornerStyle::saved(&connection.borrow()).apply(&window);
    library_settings::apply_to_gallery(&gallery, &library_settings);
    gallery_for_actions.replace(Rc::downgrade(&gallery));
    apply_gallery_grouping(&gallery, filter.get(), sort.get(), group_mode.get(), true);
    crate::startup_trace::mark("gallery_configured", Some(build_started));

    // Reuse the gallery model for the Space shortcut. Re-querying the database
    // and rebuilding the complete library model here blocked the GTK thread.
    {
        let gallery = gallery.clone();
        let info = Rc::downgrade(&info);
        let lightbox = lightbox.clone();
        let availability_refresh = availability_refresh.clone();
        let filter = filter.clone();
        let search_text = search_text.clone();

        space_open_slot.replace(Some(Rc::new(move || {
            if filter.get() == sidebar::SidebarFilter::Library && search_text.borrow().is_empty() {
                return;
            }
            let photos = gallery.photo_objects();
            let selected_id = info
                .upgrade()
                .and_then(|info| info.current_photo())
                .map(|photo| photo.id())
                .filter(|id| photos.iter().any(|photo| photo.id() == *id))
                .or_else(|| gallery.selected_photo_ids(None).into_iter().next());
            let Some(selected_id) = selected_id else {
                return;
            };
            let Some(index) = photos.iter().position(|photo| photo.id() == selected_id) else {
                return;
            };
            if !photos[index].original_available() {
                availability_refresh();
            }
            let source = gallery.transition_source_for_photo(selected_id);
            lightbox.open_from_source(photos, index, source);
        })));
    }

    let create_context = action_context.clone();
    let create_parent = window.clone();
    create_album_slot.replace(Some(Rc::new(move || {
        show_create_album_dialog(
            create_parent.clone().upcast(),
            Vec::new(),
            create_context.clone(),
        );
    })));
    let rules_context = action_context.clone();
    let rules_parent = window.downgrade();
    let edit_rules = gio::SimpleAction::new(
        sidebar::EDIT_ALBUM_RULES_ACTION.trim_start_matches("win."),
        Some(glib::VariantTy::INT64),
    );
    edit_rules.connect_activate(move |_, target| {
        let (Some(album_id), Some(parent)) =
            (target.and_then(|value| value.get::<i64>()), rules_parent.upgrade())
        else {
            return;
        };
        show_edit_album_rules(parent.upcast_ref(), album_id, rules_context.clone());
    });
    window.add_action(&edit_rules);
    let rename_context = action_context.clone();
    let rename_parent = window.downgrade();
    let rename_album = gio::SimpleAction::new(
        sidebar::RENAME_ALBUM_ACTION.trim_start_matches("win."),
        Some(glib::VariantTy::INT64),
    );
    rename_album.connect_activate(move |_, target| {
        let (Some(album_id), Some(parent)) =
            (target.and_then(|value| value.get::<i64>()), rename_parent.upgrade())
        else {
            return;
        };
        show_rename_album(parent.upcast_ref(), album_id, rename_context.clone());
    });
    window.add_action(&rename_album);
    let save_context = action_context.clone();
    let save_parent = window.downgrade();
    let save_smart_album = gio::SimpleAction::new(
        metadata_panel::SAVE_FILTERS_AS_SMART_ALBUM_ACTION.trim_start_matches("win."),
        None,
    );
    save_smart_album.connect_activate(move |_, _| {
        if let Some(parent) = save_parent.upgrade() {
            show_save_filters_as_smart_album(parent.upcast_ref(), save_context.clone());
        }
    });
    window.add_action(&save_smart_album);
    let recount_context = action_context.clone();
    let recount = gio::SimpleAction::new(
        REFRESH_SMART_ALBUM_COUNTS_ACTION.trim_start_matches("win."),
        None,
    );
    recount.connect_activate(move |_, _| refresh_smart_album_counts(&recount_context));
    window.add_action(&recount);
    // Open an album as its sidebar row does (the photo menu's In Albums).
    let open_album_slot = album_home_click_slot.clone();
    let open_album_context = action_context.clone();
    let open_album = gio::SimpleAction::new(
        OPEN_ALBUM_ACTION.trim_start_matches("win."),
        Some(glib::VariantTy::INT64),
    );
    open_album.connect_activate(move |_, target| {
        let Some(album_id) = target.and_then(|value| value.get::<i64>()) else {
            return;
        };
        let viewer_in_front = open_album_context
            .front
            .upgrade()
            .is_some_and(|front| front.current() == Front::Lightbox);
        if viewer_in_front {
            if let Some(lightbox) = open_album_context.lightbox.upgrade() {
                lightbox.close();
            }
        }
        if let Some(open) = open_album_slot.borrow().as_ref() {
            open(album_id);
        }
    });
    window.add_action(&open_album);
    let delete_context = action_context.clone();
    let delete_parent = window.clone();
    delete_album_slot.replace(Some(Rc::new(move |album_id| {
        show_delete_album_confirmation(
            delete_parent.clone().upcast(),
            album_id,
            delete_context.clone(),
        );
    })));

    {
        let unavailable_context = action_context.clone();
        let availability_refresh = availability_refresh.clone();
        let lightbox_for_retry = Rc::downgrade(&lightbox);
        lightbox.set_unavailable_handler(move |photo, anchor| {
            let availability_refresh = availability_refresh.clone();
            let lightbox_for_retry = lightbox_for_retry.clone();
            let retry: Rc<dyn Fn()> = Rc::new(move || {
                availability_refresh();
                if let Some(lightbox) = lightbox_for_retry.upgrade() {
                    lightbox.retry_current_original();
                }
            });
            show_unavailable_dialog(&anchor, photo, unavailable_context.clone(), retry);
        });
    }
    configure_infobar_album_menu(&info.add_to_album, action_context.clone());
    // Right-click on InfoBar metadata opens Properties; right-click again
    // closes it, without opening the photo context menu.
    {
        let current = Rc::downgrade(&info);
        let properties = properties.clone();
        info.connect_metadata_right_click(move || {
            if let Some(photo) = current.upgrade().and_then(|info| info.current_photo()) {
                properties.toggle(&photo);
            }
        });
    }

    // Destructive maintenance actions for the Settings → Library page. The
    // settings window owns the buttons and confirmation dialogs; the actual
    // behaviour stays here where the gallery and refresh context live.
    let maintenance_cancel_scans: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let settings_maintenance = crate::settings::LibraryMaintenance {
        clear_database: {
            let connection = connection.clone();
            let gallery = gallery.clone();
            let filter = filter.clone();
            let search = search_text.clone();
            let sort = sort.clone();
            let availability_refresh = availability_refresh.clone();
            let cancel_scans = maintenance_cancel_scans.clone();
            Rc::new(move || {
                let traced = std::env::var_os("PIC_LIBRARY_MAINTENANCE_TRACE").is_some();
                if let Some(cancel) = cancel_scans.borrow().as_ref() {
                    cancel();
                }
                if traced {
                    eprintln!("PIC_LIBRARY_MAINTENANCE action=clear_database phase=delete_start");
                }
                let result = db::clear_photos(&connection.borrow())
                    .map_err(|error| format!("{error:#}"));
                if traced {
                    match &result {
                        Ok(()) => eprintln!("PIC_LIBRARY_MAINTENANCE action=clear_database phase=delete_complete"),
                        Err(error) => eprintln!("PIC_LIBRARY_MAINTENANCE action=clear_database phase=delete_failed error={error}"),
                    }
                }
                result?;
                refresh_grid(
                    &connection,
                    filter.get(),
                    &search.borrow(),
                    sort.get(),
                    &gallery,
                );
                availability_refresh();
                Ok(())
            })
        },
        clear_all: {
            let connection = connection.clone();
            let gallery = gallery.clone();
            let filter = filter.clone();
            let search = search_text.clone();
            let sort = sort.clone();
            let availability_refresh = availability_refresh.clone();
            let rebuild_folder_watches = rebuild_folder_watches.clone();
            let cancel_scans = maintenance_cancel_scans.clone();
            Rc::new(move || {
                let traced = std::env::var_os("PIC_LIBRARY_MAINTENANCE_TRACE").is_some();
                if let Some(cancel) = cancel_scans.borrow().as_ref() {
                    cancel();
                }
                if traced {
                    eprintln!("PIC_LIBRARY_MAINTENANCE action=clear_all phase=database_delete_start");
                }
                db::clear_all(&connection.borrow()).map_err(|error| format!("{error:#}"))?;
                if traced {
                    eprintln!("PIC_LIBRARY_MAINTENANCE action=clear_all phase=database_delete_complete");
                }
                refresh_grid(
                    &connection,
                    filter.get(),
                    &search.borrow(),
                    sort.get(),
                    &gallery,
                );
                availability_refresh();
                rebuild_folder_watches();
                Ok(())
            })
        },
    };

    let clear_saved_views: Rc<dyn Fn()> = {
        let connection = connection.clone();
        let gallery = gallery.clone();
        let weak_info = Rc::downgrade(&info);
        Rc::new(move || {
            if let Err(error) = clear_saved_layouts(&connection.borrow()) {
                eprintln!("Could not clear saved views: {error}");
                return;
            }
            if let Some(info) = weak_info.upgrade() {
                info.set_photo_layout(grid::PhotoLayout::Grid);
            }
            gallery.set_layout(grid::PhotoLayout::Grid);
        })
    };
    {
        let clear = clear_saved_views.clone();
        info.connect_clear_saved_views(move || clear());
    }

    let switch_library_slot: Rc<RefCell<Option<Rc<dyn Fn(&str) -> Result<(), String>>>>> =
        Rc::new(RefCell::new(None));
    // Installed by layout.rs after the widgets have been constructed.
    let sidebar_mode_changed_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let compact_visibility_changed_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let settings_sidebar_mode_changed = sidebar_mode_changed_slot.clone();
    let settings_compact_visibility_changed = compact_visibility_changed_slot.clone();
    let settings_window = crate::settings::SettingsWindow::default();
    let menu_controls = settings_window.menu_controls.clone();
    let settings_window_for_switch = settings_window.clone();
    let settings_parent = window.clone();
    let settings_surface = window.clone();
    let settings_gallery_for_thumbs = gallery.clone();
    let settings_connection = connection.clone();
    let settings_gallery = gallery.clone();
    let settings_filter = filter.clone();
    let settings_search = search_text.clone();
    let settings_sort = sort.clone();
    let settings_lightbox = lightbox.clone();
    let settings_sidebar = sidebar_for_unavailable.clone();
    let settings_on_unavailable = availability_refresh.clone();
    let settings_album_list = album_list.clone();
    let settings_rebuild_folder_watches = rebuild_folder_watches.clone();
    let settings_theme_engine = theme_engine.clone();
    let settings_switch_library_slot = switch_library_slot.clone();
    let settings_clear_saved_views = clear_saved_views.clone();
    let present_settings: Rc<dyn Fn(Option<&'static str>)> = Rc::new(move |initial_page| {
        let connection = settings_connection.clone();
        let gallery = settings_gallery.clone();
        let filter = settings_filter.clone();
        let search = settings_search.clone();
        let sort = settings_sort.clone();
        let lightbox = settings_lightbox.clone();
        let sidebar = settings_sidebar.clone();
        let on_unavailable = settings_on_unavailable.clone();
        let theme_album_list = settings_album_list.clone();
        let watch_connection = settings_connection.clone();
        let watch_sidebar = settings_sidebar.clone();
        let watch_on_unavailable = settings_on_unavailable.clone();
        let maintenance = settings_maintenance.clone();
        let thumbs_window = settings_surface.clone();
        let thumbs_gallery = settings_gallery_for_thumbs.clone();
        let thumbs_connection = settings_connection.clone();
        let thumbs_theme_engine = settings_theme_engine.clone();
        let visibility_connection = settings_connection.clone();
        let visibility_sidebar = settings_sidebar.clone();
        let switch_library_slot = settings_switch_library_slot.clone();
        let settings_sidebar_mode_changed = settings_sidebar_mode_changed.clone();
        let settings_compact_visibility_changed = settings_compact_visibility_changed.clone();
        settings_window.present(
            &settings_parent,
            settings_connection.clone(),
            Rc::new(move || {
                lightbox.close();
                refresh_grid(
                    &connection,
                    filter.get(),
                    &search.borrow(),
                    sort.get(),
                    &gallery,
                );
                if let Some(sidebar) = sidebar.borrow().as_ref().cloned() {
                    if let Ok(folders) = db::folders(&connection.borrow()) {
                        sidebar::refresh_folder_rows(&sidebar, &folders, &on_unavailable);
                    }
                    if let Ok(counts) = db::sidebar_counts(&connection.borrow()) {
                        sidebar::refresh_library_counts(&sidebar, counts, &on_unavailable);
                    }
                }
            }),
            Rc::new(move || theme_album_list.changed(AlbumChange::Appearance)),
            Rc::new(move || {
                crate::window::debug_log("THUMB SETTINGS: apply callback entered");
                thumbs_gallery.set_honeycomb_border_width(crate::settings::honeycomb_border_width(&thumbs_connection.borrow()));
                let corner_style = thumbs_theme_engine.effective_corner_style();
                let fit = crate::settings::saved_bool(
                    &thumbs_connection.borrow(),
                    crate::db::THUMBNAIL_FIT_WHOLE_PHOTO_SETTING_KEY,
                )
                .unwrap_or(false);
                let show_file_names = crate::settings::saved_bool(
                    &thumbs_connection.borrow(),
                    crate::db::THUMBNAIL_FILE_NAMES_SETTING_KEY,
                )
                .unwrap_or(false);
                let high_quality =
                    crate::db::high_quality_thumbnails_enabled(&thumbs_connection.borrow());
                let quality_changed =
                    crate::thumbnail::high_quality_thumbnails_enabled() != high_quality;
                crate::thumbnail::set_high_quality_thumbnails_enabled(high_quality);
                if quality_changed {
                    // 320 and 640 deliberately share one canonical cache path.
                    // Rebuild in place instead of keeping a second Photo Wall cache.
                    if let Err(error) = crate::thumbnail::clear_cache() {
                        eprintln!("Could not rebuild thumbnail cache for quality change: {error}");
                    }
                    crate::grid::clear_folder_thumbnail_cache();
                    thumbs_gallery.refresh_thumbnails();
                }
                corner_style.apply(&thumbs_window);
                crate::window::debug_log(&format!(
                    "THUMB SETTINGS: corner style applied ({corner_style:?}), deferring fit={fit} to idle, high_quality={high_quality}"
                ));
                // Defer the tile walk out of the switch notification so the
                // settings UI settles before the gallery relayouts.
                let gallery_for_fit = thumbs_gallery.clone();
                glib::idle_add_local_once(move || {
                    crate::window::debug_log("THUMB SETTINGS: set_fit_whole_photo begin");
                    gallery_for_fit.set_fit_whole_photo(fit);
                    crate::window::debug_log("THUMB SETTINGS: set_fit_whole_photo end");
                });
                let gallery_for_names = thumbs_gallery.clone();
                glib::idle_add_local_once(move || {
                    gallery_for_names.set_show_file_names(show_file_names);
                });
                crate::window::debug_log("THUMB SETTINGS: apply callback exit");
            }),
            {
                let gallery = settings_gallery.clone();
                let connection = settings_connection.clone();
                Rc::new(move || {
                    gallery.set_zoom_animations_enabled(db::zoom_animations_enabled(
                        &connection.borrow(),
                    ));
                })
            },
            settings_clear_saved_views.clone(),
            Rc::new(move || {
                if let Some(sidebar) = visibility_sidebar.borrow().as_ref().cloned() {
                    let visibility = sidebar::SidebarVisibility::from_connection(
                        &visibility_connection.borrow(),
                    );
                    sidebar::apply_visibility(&sidebar, visibility);
                }
                if let Some(refresh) = settings_sidebar_mode_changed.borrow().as_ref() {
                    refresh();
                }
                if let Some(refresh) = settings_compact_visibility_changed.borrow().as_ref() {
                    refresh();
                }
            }),
            {
                let rebuild_folder_watches = settings_rebuild_folder_watches.clone();
                Rc::new(move || {
                    rebuild_folder_watches();
                    if let Some(sidebar) = watch_sidebar.borrow().as_ref().cloned() {
                        if let Ok(folders) = db::folders(&watch_connection.borrow()) {
                            sidebar::refresh_folder_rows(
                                &sidebar,
                                &folders,
                                &watch_on_unavailable,
                            );
                        }
                    }
                })
            },
            maintenance,
            crate::settings::DatabaseManagement {
                switch_library: Rc::new(move |id| {
                    switch_library_slot
                        .borrow()
                        .as_ref()
                        .ok_or_else(|| "library switcher is not ready".to_owned())?(id)
                }),
            },
            settings_theme_engine.clone(),
            initial_page,
        );
    });
    let sd_import_slot_for_button = sd_import_slot.clone();
    info.import_photos.connect_clicked(move |_| {
        if let Some(callback) = sd_import_slot_for_button.borrow().as_ref() {
            callback();
        }
    });

    settings_slot.replace(Some(present_settings.clone()));
    let present_settings_from_more = present_settings.clone();
    info.mark_updates();
    crate::update_check::notice::start();
    info.more.connect_clicked(move |_| {
        // The mark on the button is about an update: show it.
        let update = crate::update_check::notice::shared().unseen();
        present_settings_from_more(update.then_some("about"));
    });

    let action_context_for_lightbox = action_context.clone();
    lightbox.set_context_menu_handler(move |photo, anchor, x, y| {
        show_photo_context_menu(photo, anchor, action_context_for_lightbox.clone(), x, y);
    });


    gallery.root.add_css_class("photo-grid");

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);

    crate::startup_trace::mark("actions_configured", Some(build_started));
    let refresh_status_spinner = operation_progress.clone();

    let grid_scroll = gtk::ScrolledWindow::new();
    grid_scroll.set_vexpand(true);
    grid_scroll.add_css_class("pic-gallery-scroller");
    grid_scroll.set_hexpand(true);
    // GtkGridView remains the direct scrollable child for every non-Folder
    // view, preserving its existing virtualization and selection behavior.
    grid_scroll.set_child(Some(&gallery.root));
    crate::startup_trace::mark("grid_scroll_attached", Some(build_started));

    let folder_scroll = gtk::ScrolledWindow::new();
    folder_scroll.set_vexpand(true);
    folder_scroll.add_css_class("pic-gallery-scroller");
    folder_scroll.set_hexpand(true);
    // Folder mode now uses the section-aware flat-photo surface by default.
    // The legacy ListView remains available behind PICASA_LEGACY_FOLDER_LIST=1.
    if crate::grid::sectioned_folder_view_enabled() {
        folder_scroll.set_child(Some(&gallery.folder_sectioned_root));
    } else {
        // Keep the virtual surface available for Photo Wall even in legacy Grid mode.
        folder_scroll.set_child(Some(&gallery.folder_root));
    }
    gallery.attach_sectioned_folder_scroll(&folder_scroll);
    let folder_scroll_overlay = gtk::Overlay::new();
    folder_scroll_overlay.set_hexpand(true);
    folder_scroll_overlay.set_vexpand(true);
    folder_scroll_overlay.set_child(Some(&folder_scroll));
    if !crate::grid::sectioned_folder_view_enabled() {
        // Legacy Folder ListView owns the external rubber-band overlay.
        // SectionedFolderView draws and positions its own band inside GtkFixed.
        folder_scroll_overlay.add_overlay(&gallery.folder_rubberband);
    }

    // A temporary date bubble makes a long chronological All Photos scrollbar
    // usable like a timeline. It is deliberately attached only to the GridView
    // scrollbar: Folder mode is not globally date-sorted.
    let scrub_date_label = gtk::Label::new(None);
    scrub_date_label.set_halign(gtk::Align::End);
    scrub_date_label.set_valign(gtk::Align::Center);
    scrub_date_label.set_margin_end(34);
    scrub_date_label.set_can_target(false);
    scrub_date_label.set_visible(false);
    scrub_date_label.add_css_class("scroll-scrub-date");
    let scrub_dragging = Rc::new(Cell::new(false));
    let scrub_hide_generation = Rc::new(Cell::new(0_u64));
    let update_scrub_date: Rc<dyn Fn(f64)> = Rc::new({
        let gallery = gallery.clone();
        let filter = filter.clone();
        let sort = sort.clone();
        let label = scrub_date_label.clone();
        move |scroll_y: f64| {
            let Some(date) = group_date_for_sort(sort.get()) else {
                label.set_visible(false);
                return;
            };
            // All Photos in Grid layout only (not the walls).
            if filter.get() != sidebar::SidebarFilter::All
                || gallery.layout() != grid::PhotoLayout::Grid
            {
                label.set_visible(false);
                return;
            }
            label.set_text(&gallery.month_label_for_scroll_position(scroll_y, date));
            label.set_visible(true);
        }
    });
    // The flat GridView and the sectioned surface (grouped Grid) both show
    // the bubble while their scrollbar is dragged.
    for scroller in [&grid_scroll, &folder_scroll] {
        let scrollbar = scroller.vscrollbar();
        let scrub_press = gtk::GestureClick::new();
        scrub_press.set_button(0);
        {
            let dragging = scrub_dragging.clone();
            let hide_generation = scrub_hide_generation.clone();
            let adjustment = scroller.vadjustment();
            let update = update_scrub_date.clone();
            scrub_press.connect_pressed(move |_, _, _, _| {
                hide_generation.set(hide_generation.get().wrapping_add(1));
                dragging.set(true);
                update(adjustment.value());
            });
        }
        {
            let dragging = scrub_dragging.clone();
            let hide_generation = scrub_hide_generation.clone();
            let label = scrub_date_label.clone();
            scrub_press.connect_released(move |_, _, _, _| {
                if !dragging.replace(false) {
                    return;
                }
                let generation = hide_generation.get().wrapping_add(1);
                hide_generation.set(generation);
                let label = label.clone();
                let hide_generation = hide_generation.clone();
                glib::timeout_add_local_once(Duration::from_millis(550), move || {
                    if hide_generation.get() == generation {
                        label.set_visible(false);
                    }
                });
            });
        }
        scrollbar.add_controller(scrub_press);
        {
            let dragging = scrub_dragging.clone();
            let update = update_scrub_date.clone();
            scroller.vadjustment().connect_value_changed(move |adjustment| {
                if dragging.get() {
                    update(adjustment.value());
                }
            });
        }
    }

    let gallery_scroll_stack = gtk::Stack::new();
    gallery_scroll_stack.set_hexpand(true);
    gallery_scroll_stack.set_vexpand(true);
    gallery_scroll_stack.add_named(&grid_scroll, Some("grid"));
    gallery_scroll_stack.add_named(&folder_scroll_overlay, Some("folders"));
    {
        let gallery_scroll_stack = gallery_scroll_stack.clone();
        let gallery_for_folder_view = gallery.clone();
        let folder_scroll_for_layout = folder_scroll.clone();
        let zoom_slider_for_layout = zoom_slider.clone();
        gallery.set_folder_view_changed_handler(move |folder_mode, layout_changed| {
            if layout_changed {
                // Grid and the wall layouts offer different zoom ranges.
                zoom_slider_for_layout.show_thumbnail_width(gallery_for_folder_view.current_zoom_width());
            }
            crate::nav_transition_trace!(
                "stage=folder_view_present folder_mode={folder_mode} layout_changed={layout_changed} layout={:?} visible_before={:?}",
                gallery_for_folder_view.layout(),
                gallery_scroll_stack.visible_child_name()
            );
            // Capture before switching children: GTK may move focus when a
            // focused renderer is hidden. Search and sidebar focus stay put.
            let had_gallery_focus = gallery_owns_focus(&gallery_scroll_stack);
            let wall = gallery_for_folder_view.layout() != grid::PhotoLayout::Grid;
            let folder_sectioned =
                wall || (crate::grid::sectioned_folder_view_enabled() && folder_mode);
            if folder_sectioned {
                if folder_scroll_for_layout.child().as_ref()
                    != Some(gallery_for_folder_view.folder_sectioned_root.upcast_ref())
                    && (gallery_for_folder_view.layout()!=grid::PhotoLayout::Honeycomb
                        || !gallery_for_folder_view.folder_sectioned_root.is_ancestor(&folder_scroll_for_layout))
                {
                    folder_scroll_for_layout
                        .set_child(Some(&gallery_for_folder_view.folder_sectioned_root));
                }
            } else if !crate::grid::sectioned_folder_view_enabled() {
                folder_scroll_for_layout.set_child(Some(&gallery_for_folder_view.folder_root));
            }
            let folder_grid_experiment = crate::grid::sectioned_folder_view_enabled()
                && folder_mode
                && !folder_sectioned;
            gallery_scroll_stack.set_visible_child_name(
                if wall || (folder_mode && !folder_grid_experiment) {
                    "folders"
                } else {
                    "grid"
                },
            );
            crate::nav_transition_trace!(
                "stage=folder_view_presented folder_mode={folder_mode} layout_changed={layout_changed} layout={:?} wall={wall} sectioned={folder_sectioned} visible={:?}",
                gallery_for_folder_view.layout(),
                gallery_scroll_stack.visible_child_name()
            );
            if folder_mode || wall {
                if folder_sectioned {
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!("PIC_FOLDER_SECTIONED enabled mode=flat_photo_virtualized");
                    }
                    transfer_gallery_focus(
                        had_gallery_focus,
                        &gallery_for_folder_view.folder_sectioned_root,
                    );
                    // In Folder Grid, set_layout() already rebuilt this
                    // model. Rebuilding it again here invalidates the pending
                    // Grid anchor restore, so the layout transition never
                    // reports ready. Other presentation changes still need
                    // the deferred refresh here.
                    let folder_grid_layout_switch = layout_changed
                        && folder_mode
                        && gallery_for_folder_view.layout() == grid::PhotoLayout::Grid;
                    if !folder_grid_layout_switch {
                        let gallery = gallery_for_folder_view.clone();
                        glib::idle_add_local_once(move || {
                            gallery.refresh_sectioned_folder();
                        });
                    }
                    return;
                }
                if folder_grid_experiment {
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!("PIC_FOLDER_GRIDVIEW enabled mode=photo_grid folder_indicator=sticky");
                    }
                    transfer_gallery_focus(had_gallery_focus, &gallery_for_folder_view.root);
                    gallery_for_folder_view
                        .update_group_header_for_scroll(gallery_for_folder_view.scroll_position());
                    let gallery = gallery_for_folder_view.clone();
                    glib::timeout_add_local_once(Duration::from_millis(90), move || {
                        gallery.refresh_visible_grid_tiles();
                    });
                    return;
                }
                // Keep keyboard focus on the widget that is actually shown.
                // Tab/search helpers used to target the hidden GridView.
                transfer_gallery_focus(had_gallery_focus, &gallery_for_folder_view.folder_root);
                // The Folder model rebuild is synchronous. This timeout runs
                // after that work returns to GTK and paints only the final
                // visible viewport instead of every intermediate bound row.
                let gallery = gallery_for_folder_view.clone();
                glib::timeout_add_local_once(Duration::from_millis(90), move || {
                    gallery.refresh_visible_folder_tiles();
                });
            }
        });
    }

    // Non-Folder GridView (Library, Favourites, Recently Added, Albums,
    // Search) needs the same current-viewport protection as Folder mode. Fast
    // scrollbar motion can otherwise leave hundreds of stale bind requests in
    // front of the final viewport and make thumbnails appear blank until idle.
    // What All Photos does while it moves: scrub, target sampling, settle
    // and the per-frame thumbnail pump (see `window/scroll_motion.rs`).
    let grid_motion = Rc::new(RefCell::new(scroll_motion::ScrollMotion::new(
        scroll_motion::ALL_PHOTOS,
    )));
    let grid_scroll_direction = Rc::new(Cell::new(0.0_f64));
    let last_grid_scroll_y = Rc::new(Cell::new(0.0_f64));
    // The latest scrub position and page, for the settle's final target.
    let grid_scrub_latest = Rc::new(Cell::new((0.0_f64, 0.0_f64)));

    // Optional native frame-clock trace for real-gallery scroll profiling.
    // The adjustment is driven by GTK; this records presentation intervals
    // without involving screenshot or accessibility polling in the samples.
    if std::env::var_os("PIC_SCROLL_FRAME_TRACE").is_some() {
        for (source, scroller) in [("grid", &grid_scroll), ("folder", &folder_scroll)] {
            let trace_installed = Rc::new(Cell::new(false));
            let trace_installed_for_event = trace_installed.clone();
            let trace_until = Rc::new(Cell::new(None::<Instant>));
            let trace_until_for_event = trace_until.clone();
            let last_frame = Rc::new(Cell::new(None::<Instant>));
            let window_for_scroll_trace = window.clone();
            let gallery_for_scroll_trace = gallery.clone();
            let adjustment_for_scroll_trace = scroller.vadjustment();
            scroller
                .vadjustment()
                .connect_value_changed(move |_| {
                    trace_until_for_event.set(Some(Instant::now() + Duration::from_millis(250)));
                    if trace_installed_for_event.get() {
                        return;
                    }
                    let Some(clock) = window_for_scroll_trace
                        .surface()
                        .map(|surface| surface.frame_clock())
                    else {
                        return;
                    };
                    trace_installed_for_event.set(true);
                    let trace_until = trace_until_for_event.clone();
                    let last_frame = last_frame.clone();
                    let gallery_for_paint = gallery_for_scroll_trace.clone();
                    let window_for_paint = window_for_scroll_trace.clone();
                    let adjustment_for_paint = adjustment_for_scroll_trace.clone();
                    clock.connect_after_paint(move |_| {
                        let now = Instant::now();
                        let Some(until) = trace_until.get() else {
                            return;
                        };
                        if now > until {
                            last_frame.set(None);
                            return;
                        }
                        if let Some(previous) = last_frame.replace(Some(now)) {
                            // Window size and scroll position let frame pacing be
                            // compared per simulated screen size, and motion
                            // smoothness measured as pixels moved per frame.
                            eprintln!(
                                "PIC_SCROLL_FRAME source={source} layout={:?} window={}x{} value={:.1} elapsed_ms={:.3} interval_ms={:.3}",
                                gallery_for_paint.layout(),
                                window_for_paint.width(),
                                window_for_paint.height(),
                                adjustment_for_paint.value(),
                                now.duration_since(until - Duration::from_millis(250)).as_secs_f64()
                                    * 1000.0,
                                now.duration_since(previous).as_secs_f64() * 1000.0,
                            );
                        } else {
                            last_frame.set(Some(now));
                        }
                    });
                });
        }
    }

    let gallery_for_group_scroll = gallery.clone();
    let grid_motion_for_event = grid_motion.clone();
    let grid_scroll_direction_for_event = grid_scroll_direction.clone();
    grid_scroll
        .vadjustment()
        .connect_value_changed(move |adjustment| {
            let value = adjustment.value();
            let previous = last_grid_scroll_y.replace(value);
            let delta = value - previous;
            grid_scroll_direction_for_event.set(delta.signum());
            crate::grid::set_gallery_scrolling(true);

            // A scrollbar scrub can teleport farther than GTK can realize
            // GridView children in the same frame, so a scrub queues its
            // destination from the photo model instead of waiting for widget
            // binds. Once started, every following move belongs to the same
            // drag until it settles: the final thumb movement can be much
            // smaller than the first jump.
            let page = adjustment.page_size();
            let moved = grid_motion_for_event
                .borrow_mut()
                .moved(delta, page, Instant::now());
            let spec = scroll_motion::ALL_PHOTOS;
            if moved.scrub_started {
                crate::grid::set_grid_scrub_active(true);
            }
            if moved.scrubbing {
                grid_scrub_latest.set((value, page));
            }
            if moved.sample {
                gallery_for_group_scroll.queue_grid_scroll_target_cached_tiles_async(
                    value,
                    page,
                    spec.target_tiles,
                );
            }
            if let Some(ticket) = moved.settle {
                let motion = grid_motion_for_event.clone();
                let latest = grid_scrub_latest.clone();
                let gallery = gallery_for_group_scroll.clone();
                glib::timeout_add_local_once(spec.settle_after, move || {
                    let settled = motion.borrow_mut().settle(ticket);
                    if !settled {
                        return;
                    }
                    crate::grid::set_gallery_scrolling(false);
                    // Force the final destination once more: the thumb may
                    // have been released between two samples.
                    let (value, page) = latest.get();
                    gallery.queue_grid_scroll_target_cached_tiles_async(
                        value,
                        page,
                        spec.target_tiles,
                    );
                    crate::grid::set_grid_scrub_active(false);
                    gallery.refresh_visible_grid_tiles();
                });
            }

            gallery_for_group_scroll.update_group_header_for_scroll(value);
        });

    let gallery_for_grid_motion_tick = gallery.clone();
    let grid_motion_for_tick = grid_motion.clone();
    grid_scroll.add_tick_callback(move |_, _| {
        let frame = grid_motion_for_tick.borrow_mut().frame(Instant::now());
        let Some(frame) = frame else {
            return glib::ControlFlow::Continue;
        };
        let spec = scroll_motion::ALL_PHOTOS;

        // During a scrub the model-derived target queued by the adjustment
        // callback is authoritative. Do NOT replace it with widget-derived
        // visibility here: GtkGridView may still expose recycled cells from
        // the previous viewport for several frames. Applying the paintables
        // the workers already finished is still required, though: during
        // fast movement a tile binds once, usually before its decode
        // completes, and the completion drain misses tiles that were recycled
        // again before the decode arrived. Re-checking visible tiles against
        // the RAM cache every frame heals exactly those tiles.
        if frame.scrubbing {
            gallery_for_grid_motion_tick
                .apply_visible_cached_paintables(crate::grid::GalleryScroller::Photos);
        } else {
            gallery_for_grid_motion_tick.queue_visible_cached_tiles_async(
                crate::grid::GalleryScroller::Photos,
                spec.visible_tiles,
            );
        }

        // During a scrollbar teleport all decode capacity belongs to the
        // target viewport; warming ahead resumes once GTK has had several
        // frames to rebind the destination cells.
        if frame.warm_ahead {
            gallery_for_grid_motion_tick.prefetch_cached_tiles(
                crate::grid::GalleryScroller::Photos,
                spec.warm_tiles,
                grid_scroll_direction.get(),
            );
        }

        glib::ControlFlow::Continue
    });

    let gallery_for_folder_scroll = gallery.clone();
    let latest_folder_scroll_y = Rc::new(Cell::new(0.0_f64));
    // Last scroll direction, used to warm thumbnails ahead of the user rather
    // than both sides equally.
    let folder_scroll_direction = Rc::new(Cell::new(0.0_f64));
    let folder_scroll_direction_for_event = folder_scroll_direction.clone();
    // Thumbnail loading is intentionally debounced until Folder motion stops.
    // GtkListView may rebind thousands of intermediate rows during a scrollbar
    // jump; loading thumbnails from each bind is pure wasted main-thread work.
    let folder_thumbnail_debounce: Rc<RefCell<Option<glib::SourceId>>> =
        Rc::new(RefCell::new(None));
    let folder_thumbnail_debounce_for_event = folder_thumbnail_debounce.clone();
    let folder_thumbnail_prefetch: Rc<RefCell<Option<glib::SourceId>>> =
        Rc::new(RefCell::new(None));
    let folder_thumbnail_prefetch_for_event = folder_thumbnail_prefetch.clone();
    // What Folders does while it moves: scrub, target sampling, settle and
    // the per-frame thumbnail pump (see `window/scroll_motion.rs`). Only a
    // real multi-page scrollbar scrub counts; Page Up/Down does not, because
    // Folder row bind submits its own async visible request.
    let folder_motion = Rc::new(RefCell::new(scroll_motion::ScrollMotion::new(
        scroll_motion::FOLDERS,
    )));
    let folder_motion_for_event = folder_motion.clone();
    let latest_folder_scroll_y_for_tick = latest_folder_scroll_y.clone();
    let folder_vadjustment = folder_scroll.vadjustment();
    // The settled loader paints the final viewport after motion stops. During
    // active motion, drive thumbnail work from GTK frame ticks instead of a
    // 16 ms timeout. A timeout can run before GtkListView has rebound/allocated
    // the rows for a large scrollbar jump, which warms the old viewport and
    // leaves the new one blank. The pump keeps retrying long enough for
    // recycled rows and async cache decodes to catch up.
    let gallery_for_thumbnail_motion_tick = gallery.clone();
    let folder_scroll_direction_for_tick = folder_scroll_direction.clone();
    folder_scroll.add_tick_callback(move |_, _| {
        let frame = folder_motion.borrow_mut().frame(Instant::now());
        let Some(frame) = frame else {
            return glib::ControlFlow::Continue;
        };
        let spec = scroll_motion::FOLDERS;

        // Always prioritise the tiles actually visible in the frame GTK is
        // about to paint. queue_visible... uses reserved async capacity, so
        // stale prefetch requests cannot starve a scrollbar jump.
        if frame.scrubbing {
            // The model-derived scrub target is authoritative while the thumb is
            // teleporting. GtkListView may still expose rows from the previous
            // viewport, so never let those recycled widgets replace the target
            // queue during an active direct scrub. Thumbnails the workers have
            // already finished must still be displayed: rows bind once, usually
            // before their decode completes, and the completion drain misses
            // rows recycled again mid-scrub. Applying RAM hits every frame
            // heals those rows without touching the decode queue.
            gallery_for_thumbnail_motion_tick
                .apply_visible_cached_paintables(crate::grid::GalleryScroller::Folder);
        } else {
            gallery_for_thumbnail_motion_tick.queue_visible_cached_tiles_async(
                crate::grid::GalleryScroller::Folder,
                spec.visible_tiles,
            );
        }

        // Scrub decode targets are frame-driven: the first sample fires in the
        // jump frame itself, then at most every `sample_every` while the drag
        // continues.
        if frame.sample {
            let page = folder_vadjustment.page_size().max(1.0);
            gallery_for_thumbnail_motion_tick.queue_folder_scroll_target_cached_tiles_async(
                latest_folder_scroll_y_for_tick.get(),
                page,
                spec.target_tiles,
            );
        }

        // Warming ahead is useful, but doing the larger offscreen scan on every
        // frame is unnecessary, so it runs on every third pump frame.
        if frame.warm_ahead {
            gallery_for_thumbnail_motion_tick.prefetch_cached_tiles(
                crate::grid::GalleryScroller::Folder,
                spec.warm_tiles,
                folder_scroll_direction_for_tick.get(),
            );
        }

        glib::ControlFlow::Continue
    });

    folder_scroll
        .vadjustment()
        .connect_value_changed(move |adjustment| {
            let raw_scroll_y = adjustment.value();
            // GtkListView keeps its scroll anchor on device-pixel boundaries
            // (same reason the wheel path quantizes in
            // install_smooth_gallery_scroll). Fractional scrollbar-drag values
            // make GTK immediately write a rounded value back, which reads as
            // a tiny bounce at drag end. Snap to whole pixels instead; the
            // re-entrant value_changed sees an integral value and no-ops.
            let scroll_y = raw_scroll_y.round();
            if scroll_y != raw_scroll_y {
                adjustment.set_value(scroll_y);
            }
            let previous_y = latest_folder_scroll_y.replace(scroll_y);
            let direction = scroll_y - previous_y;
            if direction != 0.0 {
                folder_scroll_direction_for_event.set(direction);
            }
            crate::grid::set_gallery_scrolling(true);

            // Folder bind submits its own visible-priority async request on
            // every RAM miss. That is sufficient for wheel motion and Page
            // Up/Down; only a multi-page scrollbar scrub uses model-derived
            // target preloading, sampled by the pump.
            let page_size = adjustment.page_size().max(1.0);
            let moved = folder_motion_for_event
                .borrow_mut()
                .moved(direction, page_size, Instant::now());
            if moved.scrub_started {
                // Folder and grid views are never visible at the same time,
                // so reuse the shared scrub thread-local: it keeps recycled
                // folder tiles from being blanked at unbind while rows are
                // rebound faster than thumbnail decodes can land. The folder
                // settle callback clears it again.
                crate::grid::set_grid_scrub_active(true);
            }

            // Keep only the cheap position bookkeeping in the raw adjustment
            // callback. Widget picking and sidebar work are throttled below so
            // wheel/touchpad/scrollbar motion cannot spend a frame walking GTK
            // widgets merely to update a visual location marker.
            gallery_for_folder_scroll.update_group_header_for_scroll(scroll_y);

            // Cancel the previous settle callback and arm a new one. Only the
            // final viewport after the settle delay gets a full visible
            // refresh; the frame pump (re-armed by every move) covers
            // wheel/touchpad motion, kinetic scrolling and scrollbar jumps
            // in between.
            if let Some(source) = folder_thumbnail_debounce_for_event.borrow_mut().take() {
                source.remove();
            }
            if let Some(source) = folder_thumbnail_prefetch_for_event.borrow_mut().take() {
                source.remove();
            }
            let Some(ticket) = moved.settle else {
                return;
            };
            let gallery_for_visible = gallery_for_folder_scroll.clone();
            let debounce_slot = folder_thumbnail_debounce_for_event.clone();
            let prefetch_slot = folder_thumbnail_prefetch_for_event.clone();
            let direction_for_settle = folder_scroll_direction_for_event.get();
            let final_scroll_y = latest_folder_scroll_y.clone();
            let final_page_size = page_size;
            let motion_for_settle = folder_motion_for_event.clone();
            let spec = scroll_motion::FOLDERS;
            let source = glib::timeout_add_local(spec.settle_after, move || {
                debounce_slot.borrow_mut().take();
                let settled = motion_for_settle.borrow_mut().settle(ticket);
                if !settled {
                    return glib::ControlFlow::Break;
                }
                crate::grid::set_gallery_scrolling(false);
                // End the shared scrub window before the visible refresh so
                // tiles that never received their thumbnail drop the stale
                // backstop image and return to the normal placeholder state.
                crate::grid::set_grid_scrub_active(false);
                gallery_for_visible.queue_folder_scroll_target_cached_tiles_async(
                    final_scroll_y.get(),
                    final_page_size,
                    spec.target_tiles,
                );
                // Defer the visible refresh to the next main-loop pass so GTK
                // can finish this frame's post-jump anchor/allocation work
                // before tiles drop their stale backstop paintables. Unloading
                // in the same callback interleaves with the ListView's row
                // re-positioning and reads as a small bounce at drag end.
                // Queueing decodes stays inline; it does not touch widgets.
                let gallery_for_settle_refresh = gallery_for_visible.clone();
                glib::timeout_add_local_once(Duration::ZERO, move || {
                    gallery_for_settle_refresh.refresh_visible_folder_tiles();
                });

                // GtkListView can realize the last destination row a few frames
                // *after* the settle callback above. Give those newly-created
                // tiles a short visible-only catch-up window before spending
                // worker capacity on speculative ahead/behind prefetch. This is
                // deliberately additive: it never replaces queued visible work.
                let gallery_for_prefetch = gallery_for_visible.clone();
                let prefetch_slot_for_tick = prefetch_slot.clone();
                let catchup_frames = Rc::new(Cell::new(6u8));
                let catchup_frames_for_tick = catchup_frames.clone();
                let prefetch_allowance = gallery_for_prefetch.thumbnail_prefetch_allowance();
                let prefetched_total = Cell::new(0usize);
                let prefetch_source = glib::timeout_add_local(
                    Duration::from_millis(16),
                    move || {
                        let frames_left = catchup_frames_for_tick.get();
                        if frames_left > 0 {
                            gallery_for_prefetch.refresh_visible_folder_tiles();
                            catchup_frames_for_tick.set(frames_left - 1);
                            return glib::ControlFlow::Continue;
                        }

                        let remaining =
                            prefetch_allowance.saturating_sub(prefetched_total.get());
                        let loaded = gallery_for_prefetch
                            .prefetch_cached_tiles(
                                crate::grid::GalleryScroller::Folder,
                                remaining.min(24),
                                direction_for_settle,
                            );
                        prefetched_total.set(prefetched_total.get() + loaded);
                        // Stop once everything is loaded, or once this settle
                        // has prefetched what the RAM cache can hold; more
                        // would only evict its own earlier work, forever.
                        if (loaded == 0 || prefetched_total.get() >= prefetch_allowance)
                            && !gallery_for_prefetch.thumbnail_display_work_pending()
                        {
                            prefetch_slot_for_tick.borrow_mut().take();
                            glib::ControlFlow::Break
                        } else {
                            glib::ControlFlow::Continue
                        }
                    },
                );
                prefetch_slot.replace(Some(prefetch_source));
                glib::ControlFlow::Break
            });
            folder_thumbnail_debounce_for_event.replace(Some(source));

        });

    

    install_smooth_gallery_scroll(&grid_scroll, gallery.clone(), true);
    // Folder mode uses a variable-height GtkListView. Use relative wheel
    // easing rather than an absolute spring target so GTK anchor corrections
    // cannot pull the viewport backwards. Precision touchpads remain native.
    install_folder_smooth_gallery_scroll(&folder_scroll, gallery.clone());

    // Divider dragging publishes live allocations in every gallery mode.
    let sidebar_resize_active = Rc::new(Cell::new(false));
    let inspector_resize_active = Rc::new(Cell::new(false));
    let inspector_transition_active = Rc::new(Cell::new(false));
    let inspector_trace_last_width = Rc::new(Cell::new(-1_i32));
    let inspector_trace_frames = Rc::new(Cell::new(0_u16));
    // Temporary hover-autohide is presentation only. While that overlay is
    // sliding in or out, keep the gallery's logical width/column model frozen
    // so Folder mode does not rebuild rows just because the pointer touched
    // the left edge. Pin/unpin remains a real layout change and uses the settle
    // gate below to perform one final responsive update after the animation.
    let sidebar_hover_layout_freeze = Rc::new(Cell::new(false));
    // Generation protects against a delayed hide callback unfreezing a newer
    // hover reveal when the pointer returns to the edge very quickly.
    let sidebar_hover_freeze_generation = Rc::new(Cell::new(0u64));
    let sidebar_layout_settle = Rc::new(RefCell::new(WidthSettleGate::new(3)));
    let gallery_for_resize = gallery.clone();
    let sidebar_resize_active_for_tick = sidebar_resize_active.clone();
    let inspector_resize_active_for_tick = inspector_resize_active.clone();
    let inspector_transition_active_for_tick = inspector_transition_active.clone();
    let inspector_trace_last_width_for_tick = inspector_trace_last_width.clone();
    let inspector_trace_frames_for_tick = inspector_trace_frames.clone();
    let sidebar_hover_layout_freeze_for_tick = sidebar_hover_layout_freeze.clone();
    let sidebar_layout_settle_for_tick = sidebar_layout_settle.clone();
    let inspector_trace_enabled = std::env::var_os("PIC_INSPECTOR_TRACE").is_some();
    gallery_scroll_stack.add_tick_callback(move |surface, _clock| {
        gallery_for_resize.present_frame();
        let live_resize =
            (sidebar_resize_active_for_tick.get() || inspector_resize_active_for_tick.get())
                && !sidebar_hover_layout_freeze_for_tick.get();
        if inspector_trace_enabled
            && (inspector_resize_active_for_tick.get() || inspector_transition_active_for_tick.get())
        {
            let width = surface.width();
            if inspector_trace_last_width_for_tick.replace(width) != width {
                let samples = inspector_trace_frames_for_tick.get();
                if samples < 90 {
                    eprintln!(
                        "PIC_INSPECTOR_TRACE stage=frame phase={} sample={} viewport_width={} gallery_root_width={} layout={:?} virtual={} scroll_y={:.1}",
                        if inspector_resize_active_for_tick.get() { "drag" } else { "slide" },
                        samples,
                        width,
                        gallery_for_resize.root.width(),
                        gallery_for_resize.layout(),
                        gallery_for_resize.using_sectioned_folder_view(),
                        gallery_for_resize.scroll_position()
                    );
                } else if samples == 90 {
                    eprintln!("PIC_INSPECTOR_TRACE stage=frame_limit reached=90");
                }
                inspector_trace_frames_for_tick.set(samples.saturating_add(1));
            }
        }
        // Folder Grid has a sectioned, virtualized row model. Rebuilding it
        // at each intermediary inspector width re-anchors the same photo
        // multiple times (e.g. 5->4->3 columns), causing large visible jumps.
        // Keep that grid's column geometry fixed during the native split slide;
        // the show-sidebar settle handler commits the final width once.
        // Photo Wall/Masonry and ordinary resize gestures are unchanged.
        if should_defer_inspector_folder_grid_reflow(
            inspector_transition_active_for_tick.get(),
            gallery_for_resize.layout() == grid::PhotoLayout::Grid,
            gallery_for_resize.using_sectioned_folder_view(),
        ) && !inspector_resize_active_for_tick.get()
        {
            return glib::ControlFlow::Continue;
        }
        if live_resize
            || should_observe_width(
                sidebar_resize_active_for_tick.get() || inspector_resize_active_for_tick.get(),
                sidebar_hover_layout_freeze_for_tick.get(),
            )
        {
            let width = surface.width();
            if width > 100 {
                if live_resize || gallery_for_resize.using_sectioned_folder_view() {
                    // Publish the current columns during divider dragging too,
                    // so Photos Grid keeps fitting its newly allocated width.
                    gallery_for_resize.update_width(width);
                } else if crate::grid::sectioned_folder_view_enabled() {
                    // Gallery v2 has no column-sized Folder row model to
                    // rebuild, so react immediately when the window crosses a
                    // column boundary. Delaying until the width settles leaves
                    // GridView's previous min-column request active while the
                    // window is dragged smaller, causing repeated
                    // GtkOverlay/Adwaita minimum-width negotiation.
                    gallery_for_resize.update_width_with_flip(width);
                } else if sidebar_layout_settle_for_tick
                    .borrow_mut()
                    .observe(width)
                {
                    // Legacy Folder ListView still benefits from coalescing
                    // because a column change rebuilds its row model.
                    gallery_for_resize.update_width(width);
                }
            }
        }
        glib::ControlFlow::Continue
    });
    crate::startup_trace::mark("scroll_callbacks_connected", Some(build_started));

    // Restore the startup layout without a transition. The interactive
    // Grid/Wall/Masonry selector is connected after page_overlay exists so
    // layout changes can reuse the same retained-frame crossfade (the
    // Honeycomb border came with the library settings above).
    restore_section_layout(&connection.borrow(), &gallery, &info, initial_filter);
    crate::startup_trace::mark("initial_layout_restored", Some(build_started));

    let grid_surface = gtk::Box::new(gtk::Orientation::Vertical, 0);
    grid_surface.set_hexpand(true);
    grid_surface.set_vexpand(true);
    grid_surface.add_css_class("photo-grid");
    // Date grouping keeps its existing heading. Folder grouping hides this
    // widget and renders its headers inside the folder scroller instead.
    grid_surface.append(&gallery.group_header);
    grid_surface.append(&gallery_scroll_stack);

    let date_browser_button = crate::toolbar_action::toggle(
        crate::toolbar_action::icons::CALENDAR,
        "Date browser",
        "Browse by date",
    );
    date_browser_button.set_visible(filter.get() == sidebar::SidebarFilter::All);
    let date_browser_snapshot: Rc<RefCell<Option<grid::DateBrowserSnapshot>>> = Rc::new(RefCell::new(None));
    let date_browser_resume = Rc::new(RefCell::new(None::<(Option<(i32, u32)>, Option<i64>)>));
    let sync_date_browser_photo_info: Rc<dyn Fn()> = {
        let gallery = Rc::downgrade(&gallery);
        let info = Rc::downgrade(&info);
        Rc::new(move || {
            let (Some(gallery), Some(info)) = (gallery.upgrade(), info.upgrade()) else {
                return;
            };
            let (count, photos) = gallery.selected_photo_preview(SELECTION_INFOBAR_PREVIEW_LIMIT);
            info.show_date_browser_selection(count, &photos);
        })
    };
    let exit_date_browser: Rc<dyn Fn()> = {
        let front = front.clone();
        let snapshot = date_browser_snapshot.clone();
        let gallery = gallery.clone();
        let browser_slot = Rc::downgrade(&date_browser_slot);
        let active = date_browser_active.clone();
        let button = date_browser_button.downgrade();
        let scroll = gallery_scroll_stack.clone();
        let filter = filter.clone();
        let sort = sort.clone();
        let group_mode = group_mode.clone();
        let search = search_text.clone();
        let sync_info = sync_date_browser_photo_info.clone();
        Rc::new(move || {
            if !active.replace(false) { return; }
            front.date_browser_changed();
            let active_photo_id = gallery.selected_photo_ids(None).first().copied();
            if let Some(snapshot) = snapshot.borrow_mut().take() {
                if gallery.restore_date_browser_snapshot(snapshot) {
                    let selected = active_photo_id
                        .filter(|photo_id| gallery.photo_objects().iter().any(|photo| photo.id() == *photo_id))
                        .into_iter()
                        .collect::<Vec<_>>();
                    // The calendar's temporary subset may have carried a
                    // multi-selection. Returning to All Photos keeps only its
                    // active photo, matching normal gallery focus behavior.
                    gallery.set_selected_photo_ids(&selected);
                }
            }
            if let Some(slot) = browser_slot.upgrade() {
                if let Some(browser) = slot.borrow().as_ref() { browser.root().set_visible(false); }
            }
            if let Some(button) = button.upgrade() { button.set_active(false); }
            scroll.set_visible(true);
            apply_gallery_grouping(&gallery, filter.get(), sort.get(), group_mode.get(), search.borrow().is_empty());
            sync_info();
        })
    };
    date_browser_exit_slot.replace(Some(exit_date_browser.clone()));
    let discard_date_browser: Rc<dyn Fn()> = {
        let front = front.clone();
        let snapshot = date_browser_snapshot.clone();
        let browser_slot = Rc::downgrade(&date_browser_slot);
        let active = date_browser_active.clone();
        let button = date_browser_button.downgrade();
        let scroll = gallery_scroll_stack.clone();
        Rc::new(move || {
            if !active.replace(false) { return; }
            front.date_browser_changed();
            snapshot.borrow_mut().take();
            if let Some(slot) = browser_slot.upgrade() {
                if let Some(browser) = slot.borrow().as_ref() { browser.root().set_visible(false); }
            }
            if let Some(button) = button.upgrade() { button.set_active(false); }
            scroll.set_visible(true);
        })
    };
    date_browser_discard_slot.replace(Some(discard_date_browser.clone()));
    {
        let exit = Rc::downgrade(&exit_date_browser);
        gallery.set_date_browser_invalidate_handler(move || {
            if let Some(exit) = exit.upgrade() { exit(); }
        });
    }
    let browser = date_browser::DateBrowser::new(
        {
            let slot = Rc::downgrade(&date_browser_slot);
            let snapshot = date_browser_snapshot.clone();
            let gallery = gallery.clone();
            let scroll = gallery_scroll_stack.clone();
            let sync_info = sync_date_browser_photo_info.clone();
            let exit = exit_date_browser.clone();
            Rc::new(move |month| {
                let indices = slot.upgrade().and_then(|slot| slot.borrow().as_ref().map(|browser| browser.indices(month)));
                let mut snapshot = snapshot.borrow_mut();
                if let (Some(indices), Some(snapshot)) = (indices, snapshot.as_mut()) {
                    if gallery.show_date_browser_subset(snapshot, &indices) {
                        scroll.set_visible(true);
                        sync_info();
                        return;
                    }
                }
                drop(snapshot);
                exit();
            })
        },
        {
            let scroll = gallery_scroll_stack.clone();
            let heading = gallery.group_header.clone();
            Rc::new(move || {
                scroll.set_visible(false);
                heading.set_visible(false);
            })
        },
        exit_date_browser.clone(),
    );
    browser.root().set_visible(false);
    grid_surface.prepend(browser.root());
    date_browser_slot.replace(Some(browser.clone()));
    {
        let front = Rc::downgrade(&front);
        browser.connect_overview_visible(move || {
            if let Some(front) = front.upgrade() {
                front.date_browser_changed();
            }
        });
    }
    {
        let browser = browser.clone();
        let snapshot = date_browser_snapshot.clone();
        let active = date_browser_active.clone();
        let gallery_for_resume = gallery.clone();
        let button = date_browser_button.downgrade();
        let front = front.clone();
        date_browser_resume_slot.replace(Some(Rc::new(move |bucket, photo_id| {
            let photos = gallery_for_resume.photo_objects();
            browser.set_photos(&photos);
            let Some(saved) = gallery_for_resume.date_browser_snapshot() else { return; };
            browser.set_tile_width(gallery_for_resume.current_zoom_width());
            snapshot.replace(Some(saved));
            active.set(true);
            front.date_browser_changed();
            if let Some(button) = button.upgrade() { button.set_active(true); }
            browser.root().set_visible(true);
            browser.resume_month(bucket);
            if let Some(photo_id) = photo_id { gallery_for_resume.select_photo(photo_id); }
        })));
    }
    {
        let active = date_browser_active.clone();
        let snapshot = date_browser_snapshot.clone();
        let gallery = gallery.clone();
        let browser_slot = date_browser_slot.clone();
        let filter = filter.clone();
        let search = search_text.clone();
        let exit = exit_date_browser.clone();
        let front = front.clone();
        date_browser_button.connect_clicked(move |button| {
            if active.get() { exit(); return; }
            if filter.get() != sidebar::SidebarFilter::All || !search.borrow().is_empty() {
                button.set_active(false);
                return;
            }
            if PENDING_REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed) != 0 {
                button.set_active(false);
                return;
            }
            let Some(saved) = gallery.date_browser_snapshot() else { button.set_active(false); return; };
            let Some(browser) = browser_slot.borrow().clone() else { button.set_active(false); return; };
            browser.set_photos(saved.photos());
            browser.set_tile_width(gallery.current_zoom_width());
            snapshot.replace(Some(saved));
            active.set(true);
            front.date_browser_changed();
            browser.root().set_visible(true);
            browser.show_years();
        });
    }

    let grid_overlay = gtk::Overlay::new();
    grid_overlay.set_hexpand(true);
    grid_overlay.set_vexpand(true);
    grid_overlay.set_child(Some(&grid_surface));
    grid_overlay.add_overlay(&scrub_date_label);

    // The context menu is a normal GtkOverlay child, so give it the
    // autohide behaviour GtkPopover used to provide. Any pointer press
    // outside the active menu dismisses it. Presses on menu buttons are
    // left alone so their normal clicked handlers still run.
    let context_menu_autohide = gtk::GestureClick::new();
    context_menu_autohide.set_button(0);
    context_menu_autohide.set_propagation_phase(gtk::PropagationPhase::Capture);
    let window_for_menu_autohide = window.clone();
    let lightbox_for_menu_autohide = lightbox.clone();
    window.connect_is_active_notify(move |window| {
        if !window.is_active() {
            dismiss_active_photo_context_menu();
        }
    });
    // Back from another app (a file manager may have deleted or restored an
    // original): check the photos on screen again, instead of waiting for the
    // Missing check's 30 s recheck. Event driven; no polling while idle.
    {
        let gallery = Rc::downgrade(&gallery);
        window.connect_is_active_notify(move |window| {
            if window.is_active() {
                if let Some(gallery) = gallery.upgrade() {
                    gallery.recheck_visible_originals();
                }
            }
        });
    }
    let lightbox_context_menu_click = gtk::GestureClick::new();
    lightbox_context_menu_click.set_button(1);
    lightbox_context_menu_click.set_propagation_phase(gtk::PropagationPhase::Capture);
    // The lightbox now owns its menu above the fullscreen photo. Capture
    // clicks outside that menu, but allow events inside to reach its buttons;
    // the old unconditional dismiss closed the menu before clicked handlers.
    let root_for_context_dismiss = lightbox.root.clone();
    lightbox_context_menu_click.connect_pressed(move |_, _, x, y| {
        let inside_menu = root_for_context_dismiss
            .pick(x, y, gtk::PickFlags::DEFAULT)
            .as_ref()
            .is_some_and(photo_context_menu_contains);
        if !inside_menu {
            dismiss_active_photo_context_menu();
        }
    });
    lightbox.root.add_controller(lightbox_context_menu_click);
    context_menu_autohide.connect_pressed(move |_, _, x, y| {
        let picked = window_for_menu_autohide.pick(x, y, gtk::PickFlags::DEFAULT);
        let inside_menu = picked
            .as_ref()
            .is_some_and(photo_context_menu_contains);
        if !inside_menu && dismiss_active_photo_context_menu() {
            let root = lightbox_for_menu_autohide.root.clone();
            glib::idle_add_local_once(move || {
                if root.is_visible() {
                    root.grab_focus();
                }
            });
        }
    });
    window.add_controller(context_menu_autohide);

    let photo_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    photo_page.set_hexpand(true);
    photo_page.set_vexpand(true);
    {
        let connection = connection.clone();
        let sort = sort.clone();
        let gallery = gallery.clone();
        // Each kind keeps its own scroll position for the session.
        let scrolled = Rc::new(RefCell::new(std::collections::HashMap::<db::HistoryKind, f64>::new()));
        photo_page.append(&result_heading::build({
            let gallery = gallery.clone();
            move |sets| {
                // As the grid is now: a copy trashed or edited since the
                // search is neither the one that stays nor an extra.
                let shown = gallery
                    .photo_objects()
                    .into_iter()
                    .map(|photo| (photo.id(), photo))
                    .collect::<std::collections::HashMap<_, _>>();
                let mut extras =
                    crate::duplicate_files::extras(sets, |id| shown.contains_key(&id));
                extras.retain(|id| {
                    let photo = &shown[id];
                    !crate::edit::export_batch::recipe_is_edited(
                        &photo.edit_recipe(),
                        &photo.path(),
                    )
                });
                gallery.set_selected_photo_ids(&extras);
            }
        }));
        photo_page.append(&history_switch::build(Rc::new(move |kind: db::HistoryKind| {
            let previous = db::HistoryKind::from_key(
                &db::setting(&connection.borrow(), db::browse_scope::HISTORY_KIND_SETTING)
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
            );
            scrolled
                .borrow_mut()
                .insert(previous, gallery.scroll_position());
            if let Err(error) = db::set_setting(
                &connection.borrow(),
                db::browse_scope::HISTORY_KIND_SETTING,
                kind.key(),
            ) {
                eprintln!("Could not save the History kind filter: {error}");
                return;
            }
            // The switch is shown only in History without a search.
            let scroll_y = scrolled.borrow().get(&kind).copied().unwrap_or(0.0);
            refresh_history_kind(&connection, sort.get(), &gallery, scroll_y);
        })));
    }
    photo_page.append(&grid_overlay);

    let album_theme_changed: Rc<dyn Fn()> = {
        let album_list = album_list.clone();
        Rc::new(move || album_list.changed(AlbumChange::Appearance))
    };
    // Clone for the theme engine: the original is captured by the layout.rs
    // include below.
    let theme_post_apply = album_theme_changed.clone();
    let albums_started = Instant::now();
    crate::startup_trace::mark("albums_widgets_start", None);
    let open_album: Rc<dyn Fn(i64)> = {
        let slot = album_home_click_slot.clone();
        Rc::new(move |album_id| {
            if let Some(open) = slot.borrow().as_ref() {
                open(album_id);
            }
        })
    };
    let albums_home = albums_view::build_deferred(
        connection.clone(),
        grid_thumbnail_size,
        open_album.clone(),
        album_theme_changed.clone(),
        {
            let present_settings = present_settings.clone();
            Rc::new(move || present_settings(Some("themes")))
        },
    );
    crate::startup_trace::mark("albums_widgets_done", Some(albums_started));
    if initial_filter == sidebar::SidebarFilter::Albums {
        let initialized = Rc::new(Cell::new(false));
        let populated = Rc::new(Cell::new(false));
        let populate_albums = {
            let album_list = album_list.clone();
            Rc::new(move || {
                if populated.replace(true) {
                    return;
                }
                let started = Instant::now();
                album_list.changed(AlbumChange::Shown);
                crate::startup_trace::mark("initial_albums_populated", Some(started));
            })
        };
        window.connect_map(move |window| {
            if initialized.replace(true) {
                return;
            }
            if let Some(surface) = window.surface() {
                let painted = Rc::new(Cell::new(false));
                let painted_once = painted.clone();
                let populate_albums = populate_albums.clone();
                surface.frame_clock().connect_after_paint(move |_| {
                    if painted_once.replace(true) {
                        return;
                    }
                    let populate_albums = populate_albums.clone();
                    glib::idle_add_local_once(move || {
                        populate_albums();
                    });
                });
            }
            // Keep the deferred first paint fast, but do not leave the Albums
            // page empty if this surface never emits after-paint.
            let populate_albums = populate_albums.clone();
            glib::timeout_add_local_once(Duration::from_millis(750), move || {
                populate_albums();
            });
        });
    }
    // Albums home is a separate ScrolledWindow, so it needs the same wheel
    // easing as the photo views. Ctrl+wheel must not zoom the hidden gallery.
    install_smooth_gallery_scroll(&albums_home, gallery.clone(), false);
    albums_view::connect_create_album(&albums_home, create_album.clone());
    {
        let context = action_context.clone();
        albums_view::connect_delete_albums(
            &albums_home,
            Rc::new(move |parent| show_delete_albums(parent, context.clone())),
        );
    }
    // Hidden pages must not impose a width on the active gallery. In
    // particular, the Albums landing page has a wider introductory toolbar.
    main_stack.set_hhomogeneous(false);
    main_stack.set_hexpand(true);
    main_stack.set_vexpand(true);
    main_stack.add_named(&photo_page, Some("photos"));
    {
        let browser = browser.clone();
        let active = date_browser_active.clone();
        let front = front.clone();
        date_browser_back_slot.replace(Some(Rc::new(move || {
            if !active.get() || !matches!(front.current(), Front::Gallery | Front::DateOverview) {
                return false;
            }
            browser.back()
        })));
    }
    {
        let browser = browser.clone();
        let active = date_browser_active.clone();
        let front = front.clone();
        date_browser_forward_slot.replace(Some(Rc::new(move || {
            if !active.get() || !matches!(front.current(), Front::Gallery | Front::DateOverview) {
                return false;
            }
            browser.forward()
        })));
    }
    main_stack.add_named(&albums_home, Some("albums"));
    let collage_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    collage_page.set_hexpand(true);
    collage_page.set_vexpand(true);
    main_stack.add_named(&collage_page, Some("collage"));
    let edit_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    edit_page.set_hexpand(true);
    edit_page.set_vexpand(true);
    // The strip lies beside the page the editors come and go on.
    let edit_surface = gtk::Box::new(gtk::Orientation::Vertical, 0);
    edit_surface.append(&edit_page);
    edit_surface.append(edit_photostrip.root());
    main_stack.add_named(&edit_surface, Some("edit"));
    let library_home = crate::library_home::LibraryHome::new(
        db::active_database_path().expect("The library database is already open"),
        {
            let slot = library_navigation_slot.clone();
            Rc::new(move |destination| {
                if let Some(navigate) = slot.borrow().as_ref() {
                    navigate(destination);
                }
            })
        },
        {
            let lightbox = lightbox.clone();
            let connection = connection.clone();
            let open_edit = open_edit.clone();
            let open_collage = open_collage.clone();
            Rc::new(move |photos, index, edited| {
                let Some(photo) = photos.get(index) else {
                    return;
                };
                if edited {
                    let collage = db::collage_project(&connection.borrow(), photo.id())
                        .ok()
                        .flatten()
                        .is_some();
                    if collage {
                        open_collage(vec![photo.id()]);
                    } else {
                        open_edit(photo.id());
                    }
                } else {
                    lightbox.open(photos, index);
                }
            })
        },
        open_edit.clone(),
        scrapbook_export_photo,
        crate::library_home::HomeSetupActions {
            add_folder: {
                let slot = import_folder_slot.clone();
                Rc::new(move || {
                    if let Some(callback) = slot.borrow().as_ref() { callback(); }
                })
            },
            import_photos: {
                let slot = sd_import_slot.clone();
                Rc::new(move || {
                    if let Some(callback) = slot.borrow().as_ref() { callback(); }
                })
            },
            open_library: {
                let settings = present_settings.clone();
                Rc::new(move || settings(Some("database")))
            },
            appearance: {
                let settings = present_settings.clone();
                Rc::new(move || settings(Some("themes")))
            },
        },
    );
    crate::startup_trace::mark("library_home_widgets_done", Some(build_started));
    main_stack.add_named(&library_home.root, Some("library"));
    // Hero options on Home: per-library settings and the Library Hero album.
    {
        use crate::library_home::HeroCommand;
        let context = action_context.clone();
        let window = window.downgrade();
        library_home.connect_hero_command(Rc::new(move |command| {
            let connection = context.connection.borrow();
            match command {
                HeroCommand::Shuffle => db::shuffle_library_hero(&connection).map(|_| ()),
                HeroCommand::Reset => db::reset_library_hero(&connection),
                HeroCommand::OpenAlbum => {
                    let created = db::library_hero_album_id(&connection)
                        .map_err(|error| error.to_string())?
                        .is_none();
                    let album_id = db::ensure_library_hero_album(&connection)
                        .map_err(|error| error.to_string())?;
                    drop(connection);
                    if created {
                        albums_edited(&context);
                    }
                    if let Some(window) = window.upgrade() {
                        let _ = gtk::prelude::WidgetExt::activate_action(
                            &window, OPEN_ALBUM_ACTION, Some(&album_id.to_variant()));
                    }
                    return Ok(());
                }
            }
            .map_err(|error| error.to_string())
        }));
    }
    main_stack.set_visible_child_name(if initial_filter == sidebar::SidebarFilter::Library {
        "library"
    } else if initial_filter == sidebar::SidebarFilter::Albums {
        "albums"
    } else {
        "photos"
    });
    // The gallery Properties panel reserves width through a right-hand split;
    // only the fullscreen viewer and its own inspector are overlays.
    let page_overlay = gtk::Overlay::new();
    page_overlay.set_hexpand(true);
    page_overlay.set_vexpand(true);
    page_overlay.set_child(Some(&main_stack));
    // Freeze the previously presented gallery before a sidebar destination
    // replaces its model. GtkWidgetPaintable::current_image() is immutable:
    // unlike a live WidgetPaintable it cannot redraw the new model underneath
    // the outgoing image. Only one viewport-sized render node is retained.
    // Keep the WidgetPaintable attached across frames so current_image() has
    // the last GTK snapshot when a sidebar click arrives.
    let nav_fade_source = gtk::WidgetPaintable::new(Some(&main_stack));
    // During rapid supersession, freeze the actual blended viewport rather
    // than restoring the first transition's original picture to full opacity.
    let nav_fade_composite_source = gtk::WidgetPaintable::new(Some(&page_overlay));
    let nav_fade_sequence = Rc::new(Cell::new(0_u64));
    let nav_fade_overlay: Rc<RefCell<Option<gtk::Picture>>> =
        Rc::new(RefCell::new(None));
    // Non-gallery navigation (viewer/edit/collage/library switch) must never
    // leave a snapshot over the new surface. Invalidate its tick generation
    // before removing the GTK overlay.
    let nav_fade_cancel: Rc<dyn Fn()> = {
        let sequence = nav_fade_sequence.clone();
        let active = nav_fade_overlay.clone();
        let overlay = page_overlay.clone();
        Rc::new(move || {
            sequence.set(sequence.get().wrapping_add(1));
            if let Some(previous) = active.borrow_mut().take() {
                overlay.remove_overlay(&previous);
                crate::nav_transition_trace!("stage=crossfade_cancel");
            }
        })
    };
    let nav_fade_begin: Rc<dyn Fn(bool, bool, bool, bool)> = {
        let page_overlay = page_overlay.clone();
        let main_stack = main_stack.clone();
        let front = front.clone();
        let source = nav_fade_source.clone();
        let composite_source = nav_fade_composite_source.clone();
        let gallery = gallery.clone();
        let sequence = nav_fade_sequence.clone();
        let active = nav_fade_overlay.clone();
        let exact_photo_revealed = open_in_folder_revealed.clone();
        Rc::new(move |folder_destination, photo_destination, layout_destination, exact_photo_destination| {
            let next = sequence.get().wrapping_add(1);
            sequence.set(next);
            // Snapshot the full currently presented blend on a rapid
            // supersession. Reusing the original picture at full opacity would
            // visibly jump backward halfway through an earlier crossfade.
            let previous = active.borrow_mut().take();
            let frozen = if layout_destination {
                if let Some(ref previous) = previous {
                    let blended = composite_source.current_image();
                    if blended.intrinsic_width() > 1 && blended.intrinsic_height() > 1 {
                        Some(blended)
                    } else {
                        previous.paintable().map(|image| image.current_image())
                    }
                } else if main_stack.is_mapped()
                    && main_stack.width() > 1
                    && main_stack.height() > 1
                    && matches!(
                        front.current(),
                        Front::Gallery
                            | Front::DateOverview
                            | Front::Lightbox
                            | Front::LibraryHome
                            | Front::Albums
                    )
                {
                    Some(source.current_image())
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(previous) = previous {
                page_overlay.remove_overlay(&previous);
            }
            // GTK's animation setting also reflects the desktop's reduced-
            // motion preference. Do not create or retain transition pictures
            // when animations are disabled.
            if layout_destination
                && gtk::Settings::default().is_some_and(|settings| {
                    !settings.property::<bool>("gtk-enable-animations")
                })
            {
                crate::nav_transition_trace!("stage=crossfade_skip reason=animations_disabled");
                return;
            }
            let outgoing = if layout_destination {
                let Some(frozen) = frozen else {
                    return;
                };
                if frozen.intrinsic_width() <= 1 || frozen.intrinsic_height() <= 1 {
                    return;
                }
                gtk::Picture::for_paintable(&frozen)
            } else {
                // Keep the outgoing album or index from showing while its
                // replacement is loading. The solid texture uses PIC's active
                // theme surface color; Grid and Photo Wall rendering stay as-is.
                let background = crate::coverflow::lookup_theme_color(
                    main_stack.upcast_ref(),
                    "theme_bg_color",
                )
                    .or_else(|| {
                        crate::coverflow::lookup_theme_color(
                            main_stack.upcast_ref(),
                            "window_bg_color",
                        )
                    })
                    .unwrap_or_else(|| {
                        if adw::StyleManager::default().is_dark() {
                            gtk::gdk::RGBA::new(0.12, 0.12, 0.12, 1.0)
                        } else {
                            gtk::gdk::RGBA::new(0.97, 0.97, 0.97, 1.0)
                        }
                    });
                let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                let pixels = glib::Bytes::from_owned(vec![
                    channel(background.red()),
                    channel(background.green()),
                    channel(background.blue()),
                    255,
                ]);
                let texture = gtk::gdk::MemoryTexture::new(
                    1,
                    1,
                    gtk::gdk::MemoryFormat::R8g8b8a8,
                    &pixels,
                    4,
                );
                gtk::Picture::for_paintable(&texture)
            };
            outgoing.set_content_fit(gtk::ContentFit::Fill);
            outgoing.set_hexpand(true);
            outgoing.set_vexpand(true);
            outgoing.set_halign(gtk::Align::Fill);
            outgoing.set_valign(gtk::Align::Fill);
            outgoing.set_can_target(false);
            page_overlay.add_overlay(&outgoing);
            active.replace(Some(outgoing.clone()));

            let previous_model_generation = gallery.navigation_model_generation();
            let previous_layout_generation = gallery.layout_presentation_generation();
            let started = Instant::now();
            let fading = Rc::new(RefCell::new(None::<Instant>));
            let ready_frames = Cell::new(0_u8);
            let sequence_for_tick = sequence.clone();
            let page_for_tick = page_overlay.clone();
            let gallery_for_tick = gallery.clone();
            let active_for_tick = active.clone();
            let exact_photo_revealed_for_tick = exact_photo_revealed.clone();
            outgoing.add_tick_callback(move |image, _clock| {
                if sequence_for_tick.get() != next {
                    return glib::ControlFlow::Break;
                }
                let now = Instant::now();
                // An empty/unavailable destination or failed DB request must
                // not leave the old picture covering the application forever.
                // Normal navigation completes much sooner; this is only an
                // error-path safety net, not an animation delay.
                if fading.borrow().is_none() && started.elapsed() > Duration::from_secs(6) {
                    crate::nav_transition_trace!(
                        "stage=crossfade_timeout generation={next} folder={folder_destination} model={photo_destination} layout={layout_destination}"
                    );
                    page_for_tick.remove_overlay(image);
                    active_for_tick.replace(None);
                    return glib::ControlFlow::Break;
                }
                if fading.borrow().is_none() {
                    let model_ready = !photo_destination
                        || (gallery_for_tick.navigation_model_generation()
                            != previous_model_generation
                            && !gallery_for_tick.stream_building());
                    let folder_ready = !folder_destination
                        || (gallery_for_tick.visible_root().opacity() >= 0.99
                            && !gallery_for_tick.stream_building());
                    let layout_ready = !layout_destination
                        || gallery_for_tick.layout_presentation_ready(previous_layout_generation);
                    // Do not expose the new gallery after its model replacement
                    // but before Open in Folder has reached the exact photo.
                    let exact_ready = !exact_photo_destination || exact_photo_revealed_for_tick.get();
                    if !model_ready || !folder_ready || !layout_ready || !exact_ready {
                        ready_frames.set(0);
                        return glib::ControlFlow::Continue;
                    }
                    // The new model must survive a GTK frame before fading
                    // away the outgoing image. No thumbnail decode is awaited.
                    ready_frames.set(ready_frames.get().saturating_add(1));
                    if ready_frames.get() < 2 {
                        return glib::ControlFlow::Continue;
                    }
                    *fading.borrow_mut() = Some(now);
                    crate::nav_transition_trace!(
                        "stage=crossfade_start generation={next} preparation_ms={} folder={folder_destination} layout={layout_destination}",
                        started.elapsed().as_millis(),
                    );
                }
                let elapsed = fading.borrow().as_ref().unwrap().elapsed().as_secs_f64();
                let t = (elapsed / 0.160).clamp(0.0, 1.0);
                // Smoothstep: ease-in/ease-out, no layout or scroll animation.
                let eased = t * t * (3.0 - 2.0 * t);
                image.set_opacity(1.0 - eased);
                if t >= 1.0 {
                    page_for_tick.remove_overlay(image);
                    active_for_tick.replace(None);
                    crate::nav_transition_trace!(
                        "stage=crossfade_complete generation={next} total_ms={}",
                        started.elapsed().as_millis(),
                    );
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        })
    };
    // The layout selector changes the renderer IN PLACE, including Masonry
    // <-> Photo Wall where GtkStack never changes child. Reuse the same frozen
    // outgoing viewport, then wait for the new layout's anchor restoration
    // before fading it away. No model reload or thumbnail decode is needed.
    {
        let gallery_for_mode = gallery.clone();
        let connection_for_mode = connection.clone();
        let filter_for_mode = filter.clone();
        let fade = nav_fade_begin.clone();
        let cancel = nav_fade_cancel.clone();
        let front = front.clone();
        info.connect_photo_layout(move |mode| {
            if gallery_for_mode.layout() != mode {
                if front.current() == Front::Lightbox {
                    cancel();
                } else {
                    fade(false, false, true, false);
                }
                gallery_for_mode.set_layout(mode);
            }
            // Similar photos open in Grid for their details; a layout tried
            // there is not a choice for the view they were asked from.
            if gallery_for_mode.shows_similar() {
                return;
            }
            if let Err(error) = save_section_layout(
                &connection_for_mode.borrow(),
                filter_for_mode.get(),
                mode,
            ) {
                eprintln!("Could not save section photo layout: {error}");
            }
        });
    }
    // Edit and Collage are not sidebar destinations. An in-flight sidebar
    // fade must never cover either page if the user opens one immediately.
    {
        let cancel = nav_fade_cancel.clone();
        main_stack.connect_visible_child_notify(move |stack| {
            if matches!(stack.visible_child_name().as_deref(), Some("edit" | "collage")) {
                cancel();
            }
        });
    }
    let action_menu_autohide = gtk::GestureClick::new();
    action_menu_autohide.set_button(1);
    action_menu_autohide.set_propagation_phase(gtk::PropagationPhase::Capture);
    let info_for_action_menu_autohide = info.clone();
    action_menu_autohide.connect_pressed(move |_, _, _, _| {
        info_for_action_menu_autohide.dismiss_action_menus();
    });
    page_overlay.add_controller(action_menu_autohide);
    context_menu_host.borrow_mut().replace(page_overlay.downgrade());
    // Match the main left sidebar: a native AdwOverlaySplitView sliding in
    // from the RIGHT. Unlike a GtkOverlay panel it reserves real gallery
    // space, so not a single photo tile can be hidden behind Properties.
    // Keep this expanded; a compact window must still lay out the grid beside
    // the inspector rather than silently switching to overlay mode.
    let properties_split = adw::OverlaySplitView::new();
    properties_split.set_sidebar_position(gtk::PackType::End);
    properties_split.set_pin_sidebar(true);
    properties_split.set_collapsed(false);
    properties_split.set_enable_show_gesture(false);
    properties_split.set_enable_hide_gesture(false);
    properties_split.set_min_sidebar_width(280.0);
    properties_split.set_max_sidebar_width(520.0);
    properties_split.set_sidebar_width_fraction(session.properties_fraction);
    properties_split.set_content(Some(&page_overlay));

    let properties_panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    properties_panel.set_width_request(280);
    properties_panel.set_hexpand(true);
    properties_panel.set_vexpand(true);
    properties_panel.set_overflow(gtk::Overflow::Hidden);
    properties_panel.add_css_class("background");
    properties_panel.add_css_class("scrapbook-inspector");
    // Never toggle child visibility: the split owns the slide animation.
    let properties_shell = gtk::Overlay::new();
    properties_shell.set_hexpand(true);
    properties_shell.set_vexpand(true);
    properties_shell.set_child(Some(&properties_panel));

    // Reuse the sidebar's capture-phase, split-coordinate resize pattern.
    // Pointer coordinates are converted to the stationary split, not the
    // moving handle, so resizing never oscillates at a fixed mouse position.
    let properties_resize_handle = gtk::Box::new(gtk::Orientation::Vertical, 0);
    properties_resize_handle.set_width_request(12);
    properties_resize_handle.set_halign(gtk::Align::Start);
    properties_resize_handle.set_valign(gtk::Align::Fill);
    properties_resize_handle.set_vexpand(true);
    properties_resize_handle.set_cursor_from_name(Some("col-resize"));
    properties_resize_handle.add_css_class("pic-properties-resize-handle");
    properties_shell.add_overlay(&properties_resize_handle);
    properties_split.set_sidebar(Some(&properties_shell));
    properties_split.set_show_sidebar(false);
    properties.attach_gallery(&properties_panel, &properties_split);

    let resize_origin = Rc::new(Cell::new(0.0_f64));
    let resize_width = Rc::new(Cell::new(0.0_f64));
    let resize_local = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
    let resize_active = inspector_resize_active.clone();
    let resize_gesture = gtk::GestureDrag::new();
    resize_gesture.set_button(1);
    resize_gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
    resize_gesture.set_exclusive(true);
    {
        let split = properties_split.clone();
        let gallery = gallery.clone();
        let panel = properties_panel.clone();
        let origin = resize_origin.clone();
        let width = resize_width.clone();
        let local = resize_local.clone();
        let active = resize_active.clone();
        let last_trace_width = inspector_trace_last_width.clone();
        let trace_frames = inspector_trace_frames.clone();
        resize_gesture.connect_drag_begin(move |gesture, x, y| {
            let Some(point) = gesture.widget().and_then(|handle| {
                handle.compute_point(&split, &gtk::graphene::Point::new(x as f32, y as f32))
            }) else {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            };
            gallery.cancel_resize_flip();
            gallery.set_photo_wall_width_frozen(false);
            active.set(true);
            last_trace_width.set(-1);
            trace_frames.set(0);
            if std::env::var_os("PIC_INSPECTOR_TRACE").is_some() {
                eprintln!(
                    "PIC_INSPECTOR_TRACE stage=drag_begin gallery_width={} panel_width={} scroll_y={:.1}",
                    split.content().map(|child| child.width()).unwrap_or(0),
                    panel.width(),
                    gallery.scroll_position()
                );
            }
            origin.set(f64::from(point.x()));
            width.set(panel.width().max(280) as f64);
            local.set((x, y));
        });
    }
    {
        let split = properties_split.clone();
        let origin = resize_origin.clone();
        let width = resize_width.clone();
        let local = resize_local.clone();
        let active = resize_active.clone();
        resize_gesture.connect_drag_update(move |gesture, dx, dy| {
            if !active.get() {
                return;
            }
            let (x, y) = local.get();
            let Some(point) = gesture.widget().and_then(|handle| {
                handle.compute_point(
                    &split,
                    &gtk::graphene::Point::new((x + dx) as f32, (y + dy) as f32),
                )
            }) else {
                return;
            };
            let total = f64::from(split.width().max(1));
            let target = (width.get() + origin.get() - f64::from(point.x()))
                .clamp(280.0, 520.0)
                .min(total * 0.55);
            split.set_sidebar_width_fraction((target / total).clamp(0.1, 0.7));
        });
    }
    {
        let active = resize_active.clone();
        let split = properties_split.clone();
        let gallery = gallery.clone();
        let connection = connection.clone();
        resize_gesture.connect_drag_end(move |_, _, _| {
            if !active.replace(false) {
                return;
            }
            if let Err(error) = record_session(
                &*connection.borrow(),
                SessionChange::PropertiesFraction(split.sidebar_width_fraction()),
            ) {
                eprintln!("Could not save Properties panel width: {error}");
            }
            if std::env::var_os("PIC_INSPECTOR_TRACE").is_some() {
                eprintln!(
                    "PIC_INSPECTOR_TRACE stage=drag_end sidebar_width={} gallery_width={} scroll_y={:.1}",
                    split.sidebar().map(|child| child.width()).unwrap_or(0),
                    split.content().map(|child| child.width()).unwrap_or(0),
                    gallery.scroll_position()
                );
            }
        });
    }
    {
        let active = resize_active.clone();
        resize_gesture.connect_cancel(move |_, _| active.set(false));
    }
    properties_resize_handle.add_controller(resize_gesture);

    // The Gallery's width observer and WidthSettleGate already handle
    // sidebar-style animated allocation. Freeze justified wall layout
    // during the slide, then consume only the final width/scroll anchor.
    // Do not move focus on reveal: grabbing the GridView triggers GTK's
    // implicit scroll-to-focused-tile and can visibly jump the viewport.
    {
        let gallery = gallery.clone();
        let active = inspector_transition_active.clone();
        let resize_active_for_transition = inspector_resize_active.clone();
        let gallery_scroll_for_settle = gallery_scroll_stack.clone();
        let last_width = inspector_trace_last_width.clone();
        let frames = inspector_trace_frames.clone();
        let generation = Rc::new(Cell::new(0_u64));
        properties_split.connect_show_sidebar_notify(move |split| {
            // Resize transitions are not photo zooms or model changes.
            gallery.cancel_resize_flip();
            let serial = generation.get().wrapping_add(1);
            generation.set(serial);
            active.set(true);
            last_width.set(-1);
            frames.set(0);
            let started = Instant::now();
            let start_scroll = gallery.scroll_position();
            let start_width = split.content().map(|child| child.width()).unwrap_or(0);
            let opening = split.shows_sidebar();
            // Capture BEFORE the first animated width change. The sectioned
            // layout's old photo/row offset is our stable visual reference.
            let grid_anchor = gallery.capture_inspector_grid_anchor();
            if std::env::var_os("PIC_INSPECTOR_TRACE").is_some() {
                eprintln!(
                    "PIC_INSPECTOR_TRACE stage=anchor_capture serial={} photo={:?} offset_y={:?} scroll_y={:.1}",
                    serial, grid_anchor.map(|anchor| anchor.0),
                    grid_anchor.map(|anchor| anchor.1), start_scroll
                );
            }
            gallery.set_photo_wall_width_frozen(true);
            if std::env::var_os("PIC_INSPECTOR_TRACE").is_some() {
                eprintln!(
                    "PIC_INSPECTOR_TRACE stage=begin serial={} open={} split_width={} gallery_width={} panel_width={} scroll_y={:.1} layout={:?} virtual={} collapsed={}",
                    serial,
                    opening,
                    split.width(),
                    start_width,
                    split.sidebar().map(|child| child.width()).unwrap_or(0),
                    start_scroll,
                    gallery.layout(),
                    gallery.using_sectioned_folder_view(),
                    split.is_collapsed()
                );
            }
            if gallery.layout() == grid::PhotoLayout::Honeycomb {
                let gallery = gallery.clone();
                let generation = generation.clone();
                let active = active.clone();
                let resize_active = resize_active_for_transition.clone();
                let last_size = Cell::new((0, 0));
                let stable_frames = Cell::new(0_u8);
                gallery_scroll_for_settle.add_tick_callback(move |surface, _| {
                    if generation.get() != serial {
                        return glib::ControlFlow::Break;
                    }
                    if resize_active.get() || gallery.layout() != grid::PhotoLayout::Honeycomb {
                        gallery.set_photo_wall_width_frozen(false);
                        active.set(false);
                        return glib::ControlFlow::Break;
                    }
                    let size = (surface.width(), gallery.honeycomb_viewport_width().unwrap_or(0));
                    if size.0 <= 100 || size.1 <= 100 || last_size.replace(size) != size {
                        stable_frames.set(0);
                    } else {
                        stable_frames.set(stable_frames.get().saturating_add(1));
                    }
                    if started.elapsed() < Duration::from_millis(400) || stable_frames.get() < 3 {
                        return glib::ControlFlow::Continue;
                    }
                    gallery.set_photo_wall_width_frozen(false);
                    active.set(false);
                    glib::ControlFlow::Break
                });
                return;
            }
            let gallery = gallery.clone();
            let split = split.clone();
            let scroll_surface = gallery_scroll_for_settle.clone();
            let generation = generation.clone();
            let active = active.clone();
            glib::timeout_add_local_once(Duration::from_millis(400), move || {
                if generation.get() != serial {
                    return;
                }
                gallery.set_photo_wall_width_frozen(false);
                if should_defer_inspector_folder_grid_reflow(
                    true,
                    gallery.layout() == grid::PhotoLayout::Grid,
                    gallery.using_sectioned_folder_view(),
                ) {
                    // One deterministic column reflow after the slide. The
                    // sectioned view's centre/header anchor preservation then
                    // runs once, rather than on each intermediate width.
                    let final_width = scroll_surface.width();
                    if final_width > 100 {
                        if std::env::var_os("PIC_INSPECTOR_TRACE").is_some() {
                            eprintln!(
                                "PIC_INSPECTOR_TRACE stage=grid_commit serial={} width={} scroll_before={:.1}",
                                serial, final_width, gallery.scroll_position()
                            );
                        }
                        gallery.update_width(final_width);
                        if let Some(anchor) = grid_anchor {
                            // Existing per-column reflow may have chosen a
                            // different centre row after GTK changed the
                            // viewport width. Restore our *original* photo.
                            let restored = gallery.restore_inspector_grid_anchor(anchor);
                            if std::env::var_os("PIC_INSPECTOR_TRACE").is_some() {
                                eprintln!(
                                    "PIC_INSPECTOR_TRACE stage=anchor_restore serial={} photo={} offset_y={:.1} success={} error_y={:?} scroll_y={:.1}",
                                    serial, anchor.0, anchor.1, restored,
                                    gallery.inspector_grid_anchor_error(anchor),
                                    gallery.scroll_position()
                                );
                            }
                            // The sectioned surface calculates its new geometry
                            // synchronously, but GtkScrolledWindow may not yet
                            // have published the matching adjustment.upper().
                            // A failed restore means "extent not ready", NOT
                            // that it is safe to abandon the captured photo.
                            // Retry for a few allocated frames; cancel stale
                            // retries if the panel is toggled again.
                            let gallery_after_layout = gallery.clone();
                            let generation_after_layout = generation.clone();
                            let mut tries: u8 = 0;
                            glib::timeout_add_local(Duration::from_millis(16), move || {
                                if generation_after_layout.get() != serial
                                    || gallery_after_layout.layout() != grid::PhotoLayout::Grid
                                    || !gallery_after_layout.using_sectioned_folder_view()
                                {
                                    return glib::ControlFlow::Break;
                                }
                                tries = tries.saturating_add(1);
                                let residual = gallery_after_layout
                                    .inspector_grid_anchor_error(anchor);
                                let corrected = if !restored
                                    || residual.is_some_and(|err| err.abs() > 2.0)
                                {
                                    gallery_after_layout.restore_inspector_grid_anchor(anchor)
                                } else {
                                    true
                                };
                                let after = gallery_after_layout.inspector_grid_anchor_error(anchor);
                                let complete = corrected
                                    && after.is_some_and(|err| err.abs() <= 2.0);
                                if std::env::var_os("PIC_INSPECTOR_TRACE").is_some()
                                    && (complete || tries >= 20 || tries == 1)
                                {
                                    eprintln!(
                                        "PIC_INSPECTOR_TRACE stage=anchor_settled serial={} photo={} attempt={} error_before={:?} corrected={} error_after={:?} scroll_y={:.1}",
                                        serial, anchor.0, tries, residual, corrected, after,
                                        gallery_after_layout.scroll_position()
                                    );
                                }
                                if complete || tries >= 20 {
                                    glib::ControlFlow::Break
                                } else {
                                    glib::ControlFlow::Continue
                                }
                            });
                        }
                        if std::env::var_os("PIC_INSPECTOR_TRACE").is_some() {
                            eprintln!(
                                "PIC_INSPECTOR_TRACE stage=grid_committed serial={} width={} scroll_after={:.1}",
                                serial, final_width, gallery.scroll_position()
                            );
                        }
                    }
                }
                active.set(false);
                if std::env::var_os("PIC_INSPECTOR_TRACE").is_some() {
                    let scroll = gallery.scroll_position();
                    let end_width = split.content().map(|child| child.width()).unwrap_or(0);
                    eprintln!(
                        "PIC_INSPECTOR_TRACE stage=end serial={} open={} elapsed_ms={} split_width={} gallery_width={} gallery_delta={} panel_width={} scroll_y={:.1} scroll_delta={:.1} collapsed={}",
                        serial,
                        opening,
                        started.elapsed().as_millis(),
                        split.width(),
                        end_width,
                        end_width - start_width,
                        split.sidebar().map(|child| child.width()).unwrap_or(0),
                        scroll,
                        scroll - start_scroll,
                        split.is_collapsed()
                    );
                }
            });
        });
    }

    let gallery_overlay = gtk::Overlay::new();
    gallery_overlay.set_hexpand(true);
    gallery_overlay.set_vexpand(true);
    gallery_overlay.set_child(Some(&properties_split));

    // The fullscreen viewer covers the actual split, and uses its own
    // independent overlay inspector without altering lightbox zoom or pan.
    gallery_overlay.add_overlay(&lightbox.root);
    let lightbox_properties_panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    lightbox_properties_panel.set_width_request(300);
    lightbox_properties_panel.set_halign(gtk::Align::End);
    lightbox_properties_panel.set_valign(gtk::Align::Fill);
    lightbox_properties_panel.set_vexpand(true);
    lightbox_properties_panel.set_overflow(gtk::Overflow::Hidden);
    lightbox_properties_panel.add_css_class("background");
    lightbox_properties_panel.add_css_class("scrapbook-inspector");
    lightbox_properties_panel.set_visible(false);
    properties.attach_lightbox(&lightbox_properties_panel);

    // Index pages and full-surface workspaces are not photo grids: close
    // the inspector on Library Home, Albums Home, Edit and Collage.
    // Folder-to-folder navigation intentionally keeps it open.
    // Only photo-gallery pages can own a Properties pane. Library/Albums
    // index, Edit and Collage cannot reopen it through stale InfoBar selection.
    // (Kept in step by FrontMirrors; see front_mirrors.rs.)

    content.append(&gallery_overlay);

    // One snapshot after the native split animation settles; unlike the
    // previous overlay the gallery must occupy only the remaining width.
    {
        let gallery_for_trace = gallery.clone();
        let page_for_trace = page_overlay.clone();
        let panel_for_trace = properties_panel.clone();
        properties_split.connect_show_sidebar_notify(move |split| {
            if std::env::var_os("PIC_INSPECTOR_TRACE").is_none() {
                return;
            }
            let opened = split.shows_sidebar();
            let gallery = gallery_for_trace.clone();
            let page = page_for_trace.clone();
            let panel = panel_for_trace.clone();
            glib::timeout_add_local_once(Duration::from_millis(420), move || {
                eprintln!(
                    "PIC_INSPECTOR_TRACE stage=settled open={} gallery_width={} panel_width={} scroll_y={:.1}",
                    opened,
                    page.width(),
                    panel.width(),
                    gallery.scroll_position()
                );
            });
        });
    }

    // Low-volume, opt-in diagnostics for lightbox close/return geometry.
    // Logs capture both transition endpoints and the settled viewport.
    {
        let gallery_for_trace = gallery.clone();
        let gallery_content_for_trace = page_overlay.clone();
        let inspector_for_trace = properties_panel.clone();
        let split_for_trace = properties_split.clone();
        let lightbox_inspector_for_trace = lightbox_properties_panel.clone();
        let overlay_for_trace = gallery_overlay.clone();
        lightbox.root.connect_visible_notify(move |root| {
            if std::env::var_os("PICASA_TRACE").is_none() {
                return;
            }
            let stage = if root.is_visible() { "opened" } else { "hidden" };
            eprintln!(
                "PIC_LIGHTBOX_LAYOUT stage={} overlay_width={} gallery_width={} inspector_width={} inspector_visible={} viewer_inspector_visible={} scroll_y={:.1}",
                stage,
                overlay_for_trace.width(),
                gallery_content_for_trace.width(),
                inspector_for_trace.width(),
                split_for_trace.shows_sidebar(),
                lightbox_inspector_for_trace.is_visible(),
                gallery_for_trace.scroll_position()
            );
            if !root.is_visible() {
                let gallery = gallery_for_trace.clone();
                let gallery_content = gallery_content_for_trace.clone();
                let inspector = inspector_for_trace.clone();
                let split = split_for_trace.clone();
                glib::timeout_add_local_once(Duration::from_millis(220), move || {
                    eprintln!(
                        "PIC_LIGHTBOX_LAYOUT stage=settled gallery_width={} inspector_width={} inspector_visible={} scroll_y={:.1}",
                        gallery_content.width(),
                        inspector.width(),
                        split.shows_sidebar(),
                        gallery.scroll_position()
                    );
                });
            }
        });
    }
    let collage_editor: Rc<RefCell<Option<crate::collage::CollageEditor>>> =
        Rc::new(RefCell::new(None));
    {
        let collage_editor = collage_editor.clone();
        collage_keys_slot.replace(Some(Rc::new(move |command| {
            let editor = collage_editor.borrow();
            match (editor.as_ref(), command) {
                (Some(editor), key_dispatch::KeyCommand::CollageUndo) => editor.undo(),
                (Some(editor), key_dispatch::KeyCommand::CollageRedo) => editor.redo(),
                _ => false,
            }
        })));
    }
    let edit_editor: Rc<RefCell<Option<crate::edit::EditEditor>>> = Rc::new(RefCell::new(None));
    // The Collage and photo editor sessions: where the editor returns to and
    // what leaving a page tears down (candidate 21).
    let workspace = Workspace::new(WorkspaceParts {
        main_stack: main_stack.clone(),
        collage_page: collage_page.clone(),
        collage_editor: collage_editor.clone(),
        detach_editor: {
            let (stack, page, editor) = (main_stack.clone(), edit_page.clone(), edit_editor.clone());
            Rc::new(move || detach_photo_editor(&stack, &page, &editor))
        },
        edit_space: edit_space_slot.clone(),
        edit_escape: edit_escape_slot.clone(),
        gallery: gallery.clone(),
        connection: connection.clone(),
    });
    {
        let edit_editor = edit_editor.clone();
        let workspace = Rc::downgrade(&workspace);
        editor_keys_slot.replace(Some(Rc::new(move |command| {
            if command == key_dispatch::KeyCommand::EditorDone {
                // Close only with the edits saved. A photo outside the library
                // has no place for them but Save Copy, so it stays open.
                let save = edit_editor.borrow().as_ref().map(|editor| editor.save_changes_handle());
                if let (Some(save), Some(workspace)) = (save, workspace.upgrade()) {
                    if save() {
                        workspace.close_open_editor();
                    }
                }
                return true;
            }
            // Release the borrow before the click: it runs editor callbacks.
            let button = edit_editor.borrow().as_ref().and_then(|editor| match command {
                key_dispatch::KeyCommand::EditorUndo => Some(editor.undo_button()),
                key_dispatch::KeyCommand::EditorRedo => Some(editor.redo_button()),
                key_dispatch::KeyCommand::EditorExport => Some(editor.export_button()),
                _ => None,
            });
            let Some(button) = button else {
                return false;
            };
            if button.is_sensitive() {
                button.emit_clicked();
            }
            true
        })));
    }
    {
        let filter = filter.clone();
        let search_text = search_text.clone();
        let workspace = workspace.clone();
        let lightbox = lightbox.clone();
        let compare = compare.clone();
        main_stack.connect_visible_child_notify(move |stack| {
            // A viewer handing off to the editor fades out over it on its own.
            if !matches!(stack.visible_child_name().as_deref(), Some("photos" | "library"))
                && !lightbox.is_handing_off()
            {
                lightbox.close();
            }
            // Compare belongs to the gallery it was opened from.
            if !matches!(stack.visible_child_name().as_deref(), Some("photos" | "library")) {
                compare.end();
            }
            if filter.get() == sidebar::SidebarFilter::Library
                && search_text.borrow().is_empty()
                && !workspace.adding_photos()
                && stack.visible_child_name().as_deref() == Some("photos")
            {
                stack.set_visible_child_name("library");
            }
        });
    }

    {
        let parent = window.clone().upcast::<gtk::Window>();
        let connection = connection.clone();
        let main_stack = main_stack.clone();
        let collage_page = collage_page.clone();
        let collage_editor = collage_editor.clone();
        let collage_add_mode_slot = collage_add_mode_slot.clone();
        let collage_close_slot = collage_close_slot.clone();
        let workspace = workspace.clone();
        // Opens the photo editor while marking the trip as collage-owned so
        // the collage editor survives and Back/Done return to the collage.
        let open_edit_from_collage = {
            let open_edit = open_edit.clone();
            let workspace = workspace.clone();
            Rc::new(move |id: i64| {
                workspace.request_collage_edit();
                open_edit(id);
            }) as Rc<dyn Fn(i64)>
        };
        // A saved collage joins History: recount the Library counts.
        let on_collage_saved: Rc<dyn Fn()> = {
            let sidebar_selection = sidebar_selection_slot.clone();
            let connection = connection.clone();
            Rc::new(move || recount_library(&sidebar_selection, &connection))
        };
        collage_open_slot.replace(Some(Rc::new(move |ids| {
            let add_mode_slot = collage_add_mode_slot.clone();
            let close_slot = collage_close_slot.clone();
            let workspace = workspace.clone();
            crate::collage::open(
                &parent,
                connection.clone(),
                ids,
                Rc::new({
                    let parent = parent.clone();
                    let main_stack = main_stack.clone();
                    let collage_page = collage_page.clone();
                    let collage_editor = collage_editor.clone();
                    let workspace = workspace.clone();
                    let open_edit_from_collage = open_edit_from_collage.clone();
                    let on_collage_saved = on_collage_saved.clone();
                    move |photos, draft| {
                        while let Some(child) = collage_page.first_child() {
                            collage_page.remove(&child);
                        }
                        // A fresh editor starts with no add-photos detour
                        // pending, so leaving the collage page tears it down.
                        workspace.collage_opened();
                        let add_photos = {
                            let slot = add_mode_slot.clone();
                            Rc::new(move || {
                                if let Some(add_mode) = slot.borrow().as_ref() {
                                    add_mode();
                                }
                            }) as Rc<dyn Fn()>
                        };
                        let close = {
                            let slot = close_slot.clone();
                            Rc::new(move || {
                                if let Some(close) = slot.borrow().as_ref() {
                                    close();
                                }
                            }) as Rc<dyn Fn()>
                        };
                        let editor = crate::collage::build_editor(
                            &parent,
                            photos,
                            add_photos,
                            close,
                            draft,
                            open_edit_from_collage.clone(),
                            on_collage_saved.clone(),
                        );
                        collage_page.append(&editor.root);
                        collage_editor.replace(Some(editor));
                        main_stack.set_visible_child_name("collage");
                    }
                }),
            );
        })));
    }

    let smart_edit_context = action_context.clone();
    let show_draw = {
        let editor = edit_editor.clone();
        Rc::new(move || {
            if let Ok(editor) = editor.try_borrow() {
                if let Some(editor) = editor.as_ref() {
                    editor.show_draw();
                }
            }
        })
    };
    let open_draw: Rc<dyn Fn(i64)> = {
        let open_edit = open_edit.clone();
        let show_draw = show_draw.clone();
        Rc::new(move |id| {
            open_edit(id);
            show_draw();
        })
    };
    // InfoBar Draw: open the editor straight on its Draw tab. In the editor
    // it switches to Draw, or closes like Edit when Draw is already showing.
    {
        let edit_editor = edit_editor.clone();
        let front = front.clone();
        let open_draw = open_draw.clone();
        let show_draw = show_draw.clone();
        let info_weak = Rc::downgrade(&info);
        info.draw.connect_clicked(move |_| {
            // Collage photos use the collage editor's own Edit Photo action.
            if front.current() == Front::Collage {
                return;
            }
            let Some(info) = info_weak.upgrade() else { return };
            if front.current() == Front::Editor {
                let draw_showing = edit_editor
                    .try_borrow()
                    .ok()
                    .and_then(|editor| editor.as_ref().map(|editor| editor.draw_is_active()))
                    .unwrap_or(false);
                if draw_showing {
                    info.edit.emit_clicked();
                } else {
                    show_draw();
                }
                return;
            }
            // Copy the id out first: open_edit() changes the stack
            // synchronously and may trigger InfoBar events.
            let photo_id = info.shown_photo().map(|photo| photo.id());
            if let Some(id) = photo_id {
                open_draw(id);
            }
        });
    }
    // Catch-all teardown when the collage/edit pages are left by any path
    // (sidebar navigation, search, opening the editor mid-collage, ...).
    // GtkStack reports the maximum minimum size of all its pages, hidden
    // ones included, so an editor left attached keeps demanding its tall
    // minimum and pushes the shared bottom bar offscreen on short windows.
    // The Exit/Done handlers tear down directly; this runs idempotently for
    // every other transition. The collage editor survives transitions to
    // the photos page while the user is picking images to add.
    {
        let main_stack_for_teardown = main_stack.clone();
        let workspace = workspace.clone();
        let gallery = gallery.clone();
        let connection_for_teardown = connection.clone();
        let filter_for_history = filter.clone();
        let search_for_history = search_text.clone();
        let sort_for_history = sort.clone();
        main_stack_for_teardown.connect_visible_child_notify(move |stack| {
            let visible = stack.visible_child_name();
            if visible.as_deref() == Some("photos")
                && (filter_for_history.get() == sidebar::SidebarFilter::History
                    || !db::filters::Filters::load(&connection_for_teardown.borrow()).is_empty())
            {
                refresh_grid(
                    &connection_for_teardown,
                    filter_for_history.get(),
                    &search_for_history.borrow(),
                    sort_for_history.get(),
                    &gallery,
                );
            }
            // The editor ends when its page is left; the collage too, unless
            // it is picking photos or a collage-owned editor is over it.
            workspace.page_shown(visible.as_deref().unwrap_or(""));
        });
    }
    {
        let parent = window.clone().upcast::<gtk::Window>();
        let connection = connection.clone();
        let main_stack = main_stack.clone();
        let front = front.clone();
        let zoom_slider = zoom_slider.clone();
        let edit_page = edit_page.clone();
        let edit_editor = edit_editor.clone();
        let gallery = gallery.clone();
        let info = info.clone();
        let lightbox = lightbox.clone();
        let workspace = workspace.clone();
        let collage_editor = collage_editor.clone();
        let lightbox_properties_panel = lightbox_properties_panel.clone();
        // Bumped by every editor open and close, so a page switch still
        // waiting for an earlier editor's preview gives up.
        let edit_open_serial = Rc::new(Cell::new(0_u64));
        // Where the editor was opened from: the page under the viewer when
        // it was the viewer, the gallery's scroll position, and the photo.
        // Moving to another photo in the strip keeps it.
        let edit_visit: Rc<RefCell<(Option<String>, f64, i64)>> = Rc::default();
        // Set while the strip opens another photo: what its editor keeps.
        let edit_moving: Rc<Cell<Option<crate::edit::EditorView>>> = Rc::default();
        edit_photostrip.attach(&gallery, {
            let edit_editor = edit_editor.clone();
            let edit_moving = edit_moving.clone();
            let open_edit = open_edit.clone();
            let front = front.clone();
            move |id| {
                // Not while the page fades out after Done or Back.
                if front.current() != Front::Editor {
                    return;
                }
                let Some((save, view)) = edit_editor
                    .borrow()
                    .as_ref()
                    .map(|editor| (editor.save_changes_handle(), editor.view()))
                else {
                    return;
                };
                if save() {
                    edit_moving.set(Some(view));
                    open_edit(id);
                }
            }
        });
        let edit_photostrip = edit_photostrip.clone();
        // Keep the shared slider synchronization handle available to the rest
        // of build.rs. The editor-open move closure owns only this cheap clone.
        // Edit-mode Export uses the exact same dialog → destination → progress
        // pipeline as the info-bar Export button (size + file type + Stop bar).
        let export_for_editor: Rc<dyn Fn(Vec<crate::edit::export_batch::ExportJob>)> = {
            let window = window.clone().upcast::<gtk::Window>();
            let progress = operation_progress.clone();
            let connection = connection.clone();
            Rc::new(move |jobs| {
                if jobs.is_empty() {
                    return;
                }
                show_photo_export_dialog(&window, connection.clone(), jobs, progress.clone());
            })
        };
        edit_open_slot.replace(Some(Rc::new(move |id| {
            let moving = edit_moving.take();
            // A photo outside the library has no row: it is the viewer's
            // photo, and closing the editor returns to that viewer.
            let outside_viewer = (id < 0).then(|| lightbox.photos());
            let photo = match &outside_viewer {
                Some(viewer) => viewer.iter().find(|photo| photo.id() == id).cloned().inspect(|photo| {
                    open_files::load_outside_metadata(photo);
                }),
                None => db::photo(&connection.borrow(), id)
                    .ok()
                    .flatten()
                    .map(|photo| crate::photo_object::PhotoObject::from_photo(&photo)),
            };
            let Some(photo) = photo else {
                // The open failed; drop a pending collage request so it
                // cannot spare the collage forever.
                workspace.editor_open_failed();
                return;
            };
            let open_serial = edit_open_serial.get().wrapping_add(1);
            edit_open_serial.set(open_serial);
            // Only a photo opened from the Library index returns to that
            // index. Photos, Folders and Albums keep their existing route.
            let opened_from_library =
                main_stack.visible_child_name().as_deref() == Some("library");
            // A library photo opened from the viewer returns to that viewer:
            // its photos (the same objects, so saved edits reach them) and
            // the page it was over.
            let library_viewer: Option<(Vec<crate::photo_object::PhotoObject>, String)> = if moving.is_some() {
                let page = edit_visit.borrow().0.clone();
                page.map(|page| (edit_photostrip.photos(), page))
            } else {
                (outside_viewer.is_none()
                && lightbox.root.is_visible()
                && lightbox.current_photo().is_some_and(|photo| photo.id() == id))
            .then(|| {
                let page = main_stack
                    .visible_child_name()
                    .map(|name| name.to_string())
                    .unwrap_or_else(|| "photos".to_string());
                (lightbox.photos(), page)
            })
            };
            if moving.is_some() {
                // The same visit to the editor, on another photo: the strip
                // has the list, and the InfoBar's marks follow the photo.
                edit_photostrip.show(edit_photostrip.photos(), id);
                if gallery.contains_photo(id) {
                    gallery.set_selected_photo_ids(&[id]);
                }
                info.show_gallery_focus(Some(&photo));
            } else {
                let origin = workspace.open_editor(
                    outside_viewer.is_some(),
                    library_viewer.is_some(),
                    opened_from_library,
                );
                let photos = match (&library_viewer, origin) {
                    (_, EditOrigin::Collage | EditOrigin::OutsideViewer) => Vec::new(),
                    (Some((photos, _)), _) => photos.clone(),
                    _ if gallery.contains_photo(id) => gallery.photo_objects(),
                    _ => Vec::new(),
                };
                edit_photostrip.show(photos, id);
                edit_visit.replace((
                    library_viewer.as_ref().map(|(_, page)| page.clone()),
                    gallery.scroll_position(),
                    id,
                ));
            }
            // The edited image already on screen (the viewer's frame, else the
            // gallery tile) stands in on the editor canvas until the editor's
            // own first frame is ready, so both fades can start at once.
            let placeholder = moving.and_then(|_| edit_photostrip.thumbnail(id));
            let placeholder = placeholder.or_else(|| lightbox.displayed_paintable(id)).or_else(|| {
                gallery
                    .transition_source_for_photo(id)
                    .map(|(_, paintable)| paintable)
                    .filter(|paintable| !paintable.is::<gtk::WidgetPaintable>())
            });
            // Opened from the viewer: its last frame stays over the editor
            // until the editor shows the photo, then fades out, instead of
            // cutting to an empty canvas. Elsewhere this closes at once.
            if moving.is_none() {
                let edit_editor = edit_editor.clone();
                lightbox.fade_out_to(
                    &[lightbox_properties_panel.clone().upcast()],
                    move || {
                        edit_editor.try_borrow().is_ok_and(|editor| {
                            editor
                                .as_ref()
                                .is_some_and(|editor| {
                                    editor.photo_id() == id
                                        && (editor.first_frame_shown() || editor.has_placeholder())
                                })
                        })
                    },
                );
            }
            let (_, library_scroll_y, first_id) = edit_visit.borrow().clone();
            while let Some(child) = edit_page.first_child() {
                edit_page.remove(&child);
            }
            let trace_uri = photo.path();
            // Save Copy reports the new file; the viewer then opens on it.
            let saved_copy: Rc<RefCell<Option<std::path::PathBuf>>> = Rc::new(RefCell::new(None));
            crate::thumbnail_trace::event(&trace_uri, "editor", "opened");
            info.one_to_one.set_active(false);
            let close = {
                let main_stack = main_stack.clone();
                let one_to_one = info.one_to_one.clone();
                let gallery = gallery.clone();
                let workspace = Rc::downgrade(&workspace);
                let collage_editor = collage_editor.clone();
                let connection = connection.clone();
                let trace_uri = trace_uri.clone();
                let lightbox = lightbox.clone();
                let outside_viewer = outside_viewer.clone();
                let library_viewer = library_viewer.clone();
                let saved_copy = saved_copy.clone();
                let edit_open_serial = edit_open_serial.clone();
                // Back, Done and the InfoBar Edit and Draw toggles all close
                // through here, so they share one way back.
                Rc::new(move || {
                    let Some(workspace) = workspace.upgrade() else {
                        return;
                    };
                    crate::thumbnail_trace::event(&trace_uri, "editor", "closed");
                    edit_open_serial.set(edit_open_serial.get().wrapping_add(1));
                    one_to_one.set_active(false);
                    let route = workspace.take_return_route();
                    if let (ReturnRoute::Viewer, Some(viewer)) = (route, outside_viewer.clone()) {
                        main_stack.set_visible_child_name("photos");
                        let (photos, index) =
                            open_files::viewer_after_edit(viewer, id, saved_copy.borrow_mut().take());
                        lightbox.open(photos, index);
                    } else if let (ReturnRoute::Viewer, Some((photos, page))) =
                        (route, library_viewer.clone())
                    {
                        // Back to the viewer on the edited photo, over the
                        // page it was opened from; the gallery underneath is
                        // put back where it was, for when the viewer closes.
                        main_stack.set_visible_child_name(&page);
                        if page == "photos" {
                            gallery.restore_view(id, library_scroll_y);
                        }
                        let index = photos
                            .iter()
                            .position(|photo| photo.id() == id)
                            .unwrap_or_default();
                        lightbox.open(photos, index);
                    } else if route == ReturnRoute::Collage {
                        // Bring the collage tile up to date with any edits
                        // saved during this detour.
                        if let Ok(editor_handle) = collage_editor.try_borrow() {
                            if let Some(collage) = editor_handle.as_ref() {
                                if let Some(updated) =
                                    db::photo(&connection.borrow(), id).ok().flatten()
                                {
                                    collage.refresh_photo_metadata(&[
                                        crate::photo_object::PhotoObject::from_photo(&updated),
                                    ]);
                                }
                            }
                        }
                        leave_photo_editor(&main_stack, "collage");
                    } else if route == ReturnRoute::Library {
                        leave_photo_editor(&main_stack, "library");
                    } else {
                        leave_photo_editor(&main_stack, "photos");
                        if id == first_id || !gallery.restore_activated_photo(id) {
                            gallery.restore_view(id, library_scroll_y);
                        }
                    }
                    // Detach the editor so it stops contributing to the
                    // stack's size request and its preview memory is
                    // released; the editor is rebuilt on the next open.
                    workspace.end_editor_session();
                }) as Rc<dyn Fn()>
            };
            let saved = {
                let trace_uri = trace_uri.clone();
                let change_context = smart_edit_context.clone();
                Rc::new(move |photo: crate::photo_object::PhotoObject| {
                    crate::thumbnail_trace::event(&trace_uri, "editor", "saved");
                    photo_changed(
                        &change_context,
                        PhotoChange::Recipes {
                            updates: &[(photo.id(), photo.edit_recipe())],
                            more_coming: false,
                        },
                    );
                }) as Rc<dyn Fn(crate::photo_object::PhotoObject)>
            };
            let editor = crate::edit::build_editor(
                &parent,
                connection.clone(),
                photo,
                close.clone(),
                saved,
                export_for_editor.clone(),
            );
            if let Some(placeholder) = &placeholder {
                editor.show_placeholder(placeholder);
            }
            if let Some(view) = moving {
                editor.restore_view(view);
            }
            {
                let one_to_one = info.one_to_one.clone();
                editor.set_one_to_one_sync_handler(move |enabled| {
                    one_to_one.set_active(enabled);
                });
            }
            {
                let saved_copy = saved_copy.clone();
                editor.set_copy_saved_handler(move |path| {
                    saved_copy.replace(Some(path));
                });
            }
            {
                // The slider switches to Edit zoom when the edit page shows.
                let zoom_slider = zoom_slider.clone();
                editor.set_zoom_sync_handler(move |native_scale, fit_scale| {
                    zoom_slider.show_edit_zoom(native_scale, fit_scale);
                });
            }
            // Make the way back explicit when the editor was opened from a
            // collage tile; Done saves and follows the same return path.
            if let Some((text, tooltip)) = workspace.back_label() {
                editor.set_back_label(text, tooltip);
            }
            let escape = editor.escape_action_handle();
            edit_page.append(&editor.root);
            {
                let text_toggle = editor.text_toggle_handle();
                edit_editor.replace(Some(editor));
                let front = front.clone();
                let one_to_one = info.one_to_one.clone();
                let space = Rc::new(move || {
                    if front.current() != Front::Editor {
                        // Not in front (still fading in, or already left):
                        // let Space fall through to the viewer or grid.
                        return false;
                    }
                    if !text_toggle.is_active() {
                        one_to_one.set_active(!one_to_one.is_active());
                    }
                    true
                }) as Rc<dyn Fn() -> bool>;
                workspace.editor_ready(close, space, escape);
            }
            if lightbox.is_handing_off()
                || !main_stack.is_mapped()
                || !main_stack.settings().is_gtk_enable_animations()
            {
                // The fading viewer covers the editor while it loads.
                main_stack.set_visible_child_name("edit");
                return;
            }
            // From a page: keep it on screen until the editor shows the photo
            // (its stand-in, else its preview, up to the viewer handoff's
            // limit), then crossfade over EDITOR_FADE_MS, instead of cutting
            // to an empty canvas.
            let edit_editor = edit_editor.clone();
            let edit_open_serial = edit_open_serial.clone();
            let requested = std::time::Instant::now();
            main_stack.add_tick_callback(move |stack, _| {
                if edit_open_serial.get() != open_serial {
                    return glib::ControlFlow::Break;
                }
                let placeholder_shown = edit_editor
                    .try_borrow()
                    .is_ok_and(|editor| editor.as_ref().is_some_and(|editor| editor.has_placeholder()));
                let ready = edit_editor.try_borrow().is_ok_and(|editor| {
                    editor
                        .as_ref()
                        .is_some_and(|editor| {
                            editor.photo_id() == id
                                && (editor.preview_ready() || editor.has_placeholder())
                        })
                });
                let waited = requested.elapsed();
                if !ready && waited < crate::lightbox::HANDOFF_WAIT_LIMIT {
                    return glib::ControlFlow::Continue;
                }
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PIC_EDIT_OPEN stage=crossfade waited_ms={:.1} ready={} placeholder={}",
                        waited.as_secs_f64() * 1000.0,
                        ready,
                        placeholder_shown
                    );
                }
                stack.set_transition_duration(crate::lightbox::EDITOR_FADE_MS);
                stack.set_visible_child_full("edit", gtk::StackTransitionType::Crossfade);
                glib::ControlFlow::Break
            });
        })));
    }

    // Photo mark commands decide the targets, values and refreshes; the
    // controls only report what the user asked for.
    let marks_for_favorite = action_context.clone();
    info.favorite.connect_clicked(move |_| {
        let Some(photo) = marks_for_favorite.info.current_photo() else {
            return;
        };
        photo_mark_commands::run(&marks_for_favorite, MarkIntent::ToggleFavorite, &photo);
    });

    for (index, button) in info.rating_buttons.iter().enumerate() {
        let marks_for_rating = action_context.clone();
        let stars = (index + 1) as u8;
        button.connect_clicked(move |_| {
            let Some(photo) = marks_for_rating.info.current_photo() else {
                return;
            };
            photo_mark_commands::run(&marks_for_rating, MarkIntent::ToggleRating(stars), &photo);
        });
    }

    let lightbox_for_one_to_one = lightbox.clone();
    {
        // Keep the toolbar 1:1 toggle in sync when the lightbox changes mode
        // itself (e.g. Ctrl+wheel leaves 1:1 for a manual zoom).
        let one_to_one_button = info.one_to_one.clone();
        lightbox.set_one_to_one_sync_handler(move |enabled| {
            one_to_one_button.set_active(enabled);
        });
    }
    let edit_editor_for_one_to_one = edit_editor.clone();
    let compare_for_one_to_one = compare.clone();
    let front_for_one_to_one = front.clone();
    let space_toggle_in_progress_for_toggle = space_toggle_in_progress.clone();
    let space_open_slot_for_one_to_one = space_open_slot.clone();
    info.one_to_one.connect_toggled(move |button| {
        let enabled = button.is_active();
        match front_for_one_to_one.current() {
            Front::Editor => {
                if let Some(editor) = edit_editor_for_one_to_one.borrow().as_ref() {
                    editor.set_one_to_one(enabled);
                }
            }
            Front::Lightbox => lightbox_for_one_to_one.set_one_to_one(enabled),
            Front::Compare => compare_for_one_to_one.set_one_to_one(enabled),
            _ => {
                if enabled {
                    // The grid toolbar 1:1 control follows Space: first open the
                    // selected photo in Fit, then toggle native pixels on the next
                    // press while the viewer is visible.
                    if let Some(open_selected) = space_open_slot_for_one_to_one.borrow().as_ref() {
                        open_selected();
                    }
                    // Reset even if no photo could be opened (e.g. no selection).
                    // The photo-changed callback may already have reset it.
                    if button.is_active() {
                        button.set_active(false);
                    }
                }
            }
        }
        if space_toggle_in_progress_for_toggle.get() {
            space_toggle_in_progress_for_toggle.set(false);
        }
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_ZOOM_UI one_to_one enabled={} lightbox_visible={} edit_visible={}",
                button.is_active(),
                front_for_one_to_one.current() == Front::Lightbox,
                front_for_one_to_one.current() == Front::Editor,
            );
        }
    });

    viewer_return_widgets::install(ViewerReturnParts {
        state: viewer_return.clone(),
        lightbox: lightbox.clone(),
        gallery: gallery.clone(),
        properties: properties.clone(),
        one_to_one: info.one_to_one.clone(),
        search_entry: search_entry_slot.clone(),
        search_text: search_text.clone(),
        filter: filter.clone(),
        navigate_to_folder: navigate_to_folder.clone(),
        clear_search_for_viewer: clear_search_after_result.clone(),
        gallery_overlay: gallery_overlay.clone(),
        properties_panel: properties_panel.clone(),
    });

    let gallery_for_zoom_slider = gallery.clone();
    let date_browser_for_zoom_slider = date_browser_slot.clone();
    let lightbox_for_zoom_slider = lightbox.clone();
    let edit_editor_for_zoom_slider = edit_editor.clone();
    let front_for_zoom_slider = front.clone();
    let grid_zoom_syncing_for_slider = grid_zoom_syncing.clone();
    let slider_last_value = Rc::new(Cell::new(info.grid_zoom.value()));
    let slider_last_value_for_change = slider_last_value.clone();
    // Lightbox slider drags can emit many value changes inside one display
    // frame. Applying every one forces GtkPicture + GtkScrolledWindow to
    // renegotiate geometry and recenter their adjustments repeatedly, which
    // becomes visible as shaking once the image overflows the viewport.
    //
    // Apply the first movement immediately for direct response, then keep only
    // the newest absolute slider value and publish at most once per ~60 Hz
    // frame. This is throttling, not a trailing debounce: the control remains
    // live under the pointer and never waits hundreds of milliseconds.
    let lightbox_slider_latest = Rc::new(Cell::new(info.grid_zoom.value()));
    let lightbox_slider_applied = Rc::new(Cell::new(info.grid_zoom.value()));
    let lightbox_slider_tick_running = Rc::new(Cell::new(false));
    let lightbox_slider_latest_for_change = lightbox_slider_latest.clone();
    let lightbox_slider_applied_for_change = lightbox_slider_applied.clone();
    let lightbox_slider_tick_running_for_change = lightbox_slider_tick_running.clone();

    let compare_for_zoom_slider = compare.clone();
    info.grid_zoom.connect_value_changed(move |scale| {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_ZOOM_UI event=value_changed value={:.3} lightbox_visible={} edit_visible={} syncing={} last={:.3}",
                scale.value(),
                front_for_zoom_slider.current() == Front::Lightbox,
                front_for_zoom_slider.current() == Front::Editor,
                grid_zoom_syncing_for_slider.get(),
                slider_last_value_for_change.get(),
            );
        }
        if grid_zoom_syncing_for_slider.get() {
            slider_last_value_for_change.set(scale.value());
            lightbox_slider_latest_for_change.set(scale.value());
            lightbox_slider_applied_for_change.set(scale.value());
            return;
        }

        let front = front_for_zoom_slider.current();
        if front == Front::Lightbox {
            let value = scale.value();
            lightbox_slider_latest_for_change.set(value);
            if std::env::var_os("PICASA_TRACE").is_some() {
                let fit = lightbox_for_zoom_slider.current_fit_scale();
                eprintln!(
                    "PIC_ZOOM_UI lightbox_input slider={value:.3} fit={fit:.6} native_req={:.6} current_native={:.6}",
                    zoom_slider::photo_scale(value, fit),
                    lightbox_for_zoom_slider.current_manual_zoom_scale(),
                );
            }

            if !lightbox_slider_tick_running_for_change.get() {
                lightbox_slider_tick_running_for_change.set(true);

                // Drive geometry from GTK's real frame clock rather than an
                // approximate 16 ms wall-clock timer. A timer can fire between
                // layout/paint phases and make GtkPicture resize twice around
                // one rendered frame, which shows up as a small flash. The
                // frame callback applies only the newest absolute slider value.
                let lightbox = lightbox_for_zoom_slider.clone();
                let latest = lightbox_slider_latest_for_change.clone();
                let applied = lightbox_slider_applied_for_change.clone();
                let running = lightbox_slider_tick_running_for_change.clone();
                let tick_root = lightbox.root.clone();
                tick_root.add_tick_callback(move |root, _| {
                    if !root.is_visible() {
                        running.set(false);
                        return glib::ControlFlow::Break;
                    }

                    let value = latest.get();
                    if (value - applied.get()).abs() <= f64::EPSILON {
                        running.set(false);
                        return glib::ControlFlow::Break;
                    }

                    let fit_scale = lightbox.current_fit_scale();
                    let requested = zoom_slider::photo_scale(value, fit_scale);
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!(
                            "PIC_ZOOM_UI frame_apply slider={value:.3} fit={fit_scale:.6} native_req={requested:.6} previous_slider={:.3}",
                            applied.get(),
                        );
                    }
                    lightbox.request_slider_zoom(requested);
                    applied.set(value);
                    glib::ControlFlow::Continue
                });
            }
        } else if front == Front::Compare {
            // The active pane (and, with sync, the other) follows at once.
            let compare = &compare_for_zoom_slider;
            compare.request_slider_zoom(zoom_slider::photo_scale(
                scale.value(),
                compare.current_fit_scale(),
            ));
        } else if front == Front::Editor {
            if let Some(editor) = edit_editor_for_zoom_slider.borrow().as_ref() {
                let fit_scale = editor.current_fit_scale();
                editor.set_manual_zoom_scale(zoom_slider::photo_scale(
                    scale.value(),
                    fit_scale,
                ));
            }
        } else if front == Front::DateOverview {
            if let Some(browser) = date_browser_for_zoom_slider.borrow().as_ref() {
                let width = zoom_slider::thumbnail_width(scale.value());
                browser.set_tile_width(width);
                gallery_for_zoom_slider.request_slider_zoom(width);
            }
        } else {
            gallery_for_zoom_slider
                .request_slider_zoom(zoom_slider::thumbnail_width(scale.value()));
        }
        slider_last_value_for_change.set(scale.value());
    });

    // Lightbox drives the same slider when Ctrl+wheel or the 1:1 action changes
    // the viewer zoom. The midpoint is always true native 100%.
    {
        let zoom_slider = zoom_slider.clone();
        let lightbox_for_zoom_sync = lightbox.clone();
        lightbox.set_zoom_sync_handler(move |native_scale| {
            // Fit is always the left endpoint and native 100% is always the
            // midpoint, independent of photo dimensions or window size.
            zoom_slider.show_photo_zoom(native_scale, lightbox_for_zoom_sync.current_fit_scale());
        });
    }

    // Compare reports its active pane like the viewer reports its photo:
    // the InfoBar, the viewer's Properties panel, the slider and 1:1.
    {
        let info = info.clone();
        let info_for_one_to_one = info.clone();
        let properties = properties.clone();
        let zoom_slider = zoom_slider.clone();
        let gallery = Rc::downgrade(&gallery);
        let marks_for_compare = action_context.clone();
        compare.connect(CompareHooks {
            mark: Box::new(move |photo, intent| {
                photo_mark_commands::run(&marks_for_compare, intent, photo);
            }),
            show_photo: Box::new(move |photo| {
                info.show_lightbox_photo(photo);
                properties.show_photo(PropertiesSurface::Lightbox, Some(photo));
            }),
            zoom_changed: Box::new(move |native_scale, fit_scale| {
                zoom_slider.show_photo_zoom(native_scale, fit_scale);
            }),
            one_to_one_changed: Box::new(move |enabled| {
                if info_for_one_to_one.one_to_one.is_active() != enabled {
                    info_for_one_to_one.one_to_one.set_active(enabled);
                }
            }),
            restore: Box::new(move |gallery_return| {
                let Some(gallery) = gallery.upgrade() else {
                    return;
                };
                // Return on the current photo with its tile centred and
                // focused, whether or not browsing moved away from it. The
                // scroll saved when Compare opened would leave a photo
                // browsed to since off screen, and focusing the gallery
                // container first would make GTK pick its first tile.
                let scheduled = gallery_return
                    .anchor
                    .filter(|anchor| gallery.contains_photo(*anchor))
                    .is_some_and(|anchor| gallery.return_to_photo_centered(anchor));
                if !scheduled || !gallery.using_virtual_photo_surface() {
                    gallery.grab_focus();
                }
                // A one-photo selection is the anchor, already selected.
                if gallery_return.selection.len() <= 1 {
                    return;
                }
                let selection = gallery_return.selection.clone();
                let gallery = Rc::downgrade(&gallery);
                glib::idle_add_local_once(move || {
                    if let Some(gallery) = gallery.upgrade() {
                        gallery.set_selected_photo_ids(&selection);
                    }
                });
            }),
        });
    }

    // The slider follows the front surface: thumbnail sizes over the
    // gallery, photo zoom over the viewer, edit zoom in the editor.
    {
        let gallery = Rc::downgrade(&gallery);
        let gallery_for_levels = gallery.clone();
        let lightbox = Rc::downgrade(&lightbox);
        let compare = Rc::downgrade(&compare);
        let front_for_source = front.clone();
        let edit_editor = edit_editor.clone();
        zoom_slider.connect(
            &front,
            ZoomSources {
                thumbnail_width: Box::new(move || {
                    gallery.upgrade().map_or(DEFAULT_GRID_THUMBNAIL_SIZE, |gallery| gallery.current_zoom_width())
                }),
                thumbnail_levels: Box::new(move || {
                    gallery_for_levels
                        .upgrade()
                        .map_or(&grid::ZOOM_LEVELS[..], |gallery| gallery.zoom_levels())
                }),
                photo_zoom: Box::new(move || {
                    // The photo surface in front decides, as for the slider's
                    // own writes (both are shown while one hands over to the
                    // other).
                    if front_for_source.current() == Front::Compare {
                        if let Some(compare) = compare.upgrade() {
                            return compare.current_zoom();
                        }
                    }
                    lightbox.upgrade().map_or((0.0, 1.0), |lightbox| {
                        (lightbox.current_manual_zoom_scale(), lightbox.current_fit_scale())
                    })
                }),
                edit_zoom: Box::new(move || {
                    edit_editor.try_borrow().ok().and_then(|editor| {
                        editor
                            .as_ref()
                            .map(|editor| (editor.current_manual_zoom_scale(), editor.current_fit_scale()))
                    })
                }),
            },
        );
    }

    let zoom_scale_scroll =
        gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    zoom_scale_scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
    let zoom_scale_for_scroll = info.grid_zoom.clone();
    let front_for_scale_scroll = front.clone();
    zoom_scale_scroll.connect_scroll(move |controller, dx, dy| {
        crate::scroll_trace::log_scroll_input("zoom_slider", controller, dx, dy);
        if controller
            .current_event_state()
            .contains(gtk::gdk::ModifierType::CONTROL_MASK)
        {
            return glib::Propagation::Proceed;
        }
        if dy == 0.0 {
            return glib::Propagation::Stop;
        }

        let step = zoom_slider::wheel_step(zoom_slider::mode_for(front_for_scale_scroll.current()));
        let direction = if dy > 0.0 { -1.0 } else { 1.0 };
        let adjustment = zoom_scale_for_scroll.adjustment();
        let next = (zoom_scale_for_scroll.value() + direction * step)
            .clamp(adjustment.lower(), adjustment.upper());
        zoom_scale_for_scroll.set_value(next);

        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_ZOOM_UI wheel_over_slider dy={dy:.3} unit={:?} step={step:.3} next={next:.3}",
                controller.unit()
            );
        }
        glib::Propagation::Stop
    });
    info.grid_zoom.add_controller(zoom_scale_scroll);

    let grid_zoom_reset_press_x = Rc::new(Cell::new(f64::NAN));
    let grid_zoom_reset_press_x_for_press = grid_zoom_reset_press_x.clone();
    info.grid_zoom_reset.connect_pressed(move |_, _, x, _| {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_ZOOM_UI gesture=press x={x:.2}");
        }
        grid_zoom_reset_press_x_for_press.set(x);
    });

    let gallery_for_zoom_reset = gallery.clone();
    let date_browser_for_zoom_reset = date_browser_slot.clone();
    let lightbox_for_zoom_reset = lightbox.clone();
    let compare_for_zoom_reset = compare.clone();
    let edit_editor_for_zoom_reset = edit_editor.clone();
    let front_for_zoom_reset = front.clone();
    let grid_zoom_for_reset = info.grid_zoom.clone();
    let grid_zoom_reset_press_x_for_release = grid_zoom_reset_press_x.clone();
    info.grid_zoom_reset
        .connect_released(move |_, n_press, x, _| {
            let press_x = grid_zoom_reset_press_x_for_release.replace(f64::NAN);
            if n_press != 1 || !press_x.is_finite() || grid_zoom_for_reset.width() <= 0 {
                return;
            }

            let centre_x = f64::from(grid_zoom_for_reset.width()) * 0.5;
            let was_click = (x - press_x).abs() <= 4.0;
            if !was_click || (x - centre_x).abs() > 12.0 {
                return;
            }

            let front = front_for_zoom_reset.current();
            if front == Front::Lightbox {
                lightbox_for_zoom_reset.set_manual_zoom_scale(1.0);
            } else if front == Front::Compare {
                // The slider is in Photo mode over Compare: its centre is
                // 100% for the active pane (and, with sync, the other), not
                // the hidden gallery's thumbnail size.
                compare_for_zoom_reset.request_slider_zoom(1.0);
            } else if front == Front::Editor {
                if let Some(editor) = edit_editor_for_zoom_reset.borrow().as_ref() {
                    editor.fit();
                }
            } else if front == Front::DateOverview {
                if let Some(browser) = date_browser_for_zoom_reset.borrow().as_ref() {
                    gallery_for_zoom_reset.reset_zoom();
                    browser.set_tile_width(gallery_for_zoom_reset.current_zoom_width());
                }
            } else {
                gallery_for_zoom_reset.reset_zoom();
            }
        });

    let edit_editor_for_rotate = edit_editor.clone();
    let front_for_rotate = front.clone();

    let rotate_context = action_context.clone();
    let rotate_photo: Rc<dyn Fn(bool)> = Rc::new(move |counter_clockwise| {
        let Some((photo, rotation)) = rotate_current_photo(&rotate_context, counter_clockwise)
        else {
            return;
        };
        if front_for_rotate.current() == Front::Editor {
            if let Some(editor) = edit_editor_for_rotate.borrow().as_ref() {
                if editor.photo_id() == photo.id() {
                    editor.set_library_rotation(rotation);
                }
            }
        }
    });
    let rotate_photo_for_click = rotate_photo.clone();
    info.rotate.connect_clicked(move |_| rotate_photo_for_click(false));
    let rotate_right_click = gtk::GestureClick::new();
    rotate_right_click.set_button(3);
    rotate_right_click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let rotate_photo_for_right_click = rotate_photo;
    rotate_right_click.connect_pressed(move |gesture, _, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        rotate_photo_for_right_click(true);
    });
    info.rotate.add_controller(rotate_right_click);

thread_local! {
    // True while `leave_photo_editor` starts its crossfade. GtkStack reports
    // the new page before the transition counts as running, so the page
    // handlers that detach the editor read this instead.
    static LEAVING_EDITOR_WITH_FADE: Cell<bool> = const { Cell::new(false) };
}

/// Leave the photo editor for `page`, crossfading over EDITOR_FADE_MS like
/// the editor's open does. Without animations the switch
/// is immediate; switching to the page already shown does nothing.
fn leave_photo_editor(stack: &gtk::Stack, page: &str) {
    if stack.is_mapped() && stack.settings().is_gtk_enable_animations() {
        stack.set_transition_duration(crate::lightbox::EDITOR_FADE_MS);
        LEAVING_EDITOR_WITH_FADE.with(|leaving| leaving.set(true));
        stack.set_visible_child_full(page, gtk::StackTransitionType::Crossfade);
        LEAVING_EDITOR_WITH_FADE.with(|leaving| leaving.set(false));
    } else {
        stack.set_visible_child_name(page);
    }
}

/// Detach the photo editor from its page and drop it, so it stops adding to
/// the stack's size request and releases its preview memory. While the stack
/// still crossfades away from the editor, wait for the fade to finish so the
/// editor fades out instead of vanishing; an editor opened meanwhile has
/// already replaced it and is kept.
fn detach_photo_editor(
    stack: &gtk::Stack,
    edit_page: &gtk::Box,
    edit_editor: &Rc<RefCell<Option<crate::edit::EditEditor>>>,
) {
    let fading =
        LEAVING_EDITOR_WITH_FADE.with(Cell::get) || stack.is_transition_running();
    let Some(old_root) = edit_page.first_child().filter(|_| fading) else {
        while let Some(child) = edit_page.first_child() {
            edit_page.remove(&child);
        }
        edit_editor.replace(None);
        return;
    };
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!("PIC_EDIT_CLOSE detach=after_fade");
    }
    let edit_page = edit_page.clone();
    let edit_editor = edit_editor.clone();
    glib::timeout_add_local_once(
        Duration::from_millis(u64::from(crate::lightbox::EDITOR_FADE_MS) + 60),
        move || {
            if old_root.parent().as_ref() != Some(edit_page.upcast_ref::<gtk::Widget>()) {
                return;
            }
            edit_page.remove(&old_root);
            let same_editor = edit_editor.try_borrow().is_ok_and(|editor| {
                editor
                    .as_ref()
                    .is_some_and(|editor| editor.root.clone().upcast::<gtk::Widget>() == old_root)
            });
            if same_editor {
                edit_editor.replace(None);
            }
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!("PIC_EDIT_CLOSE detached dropped={same_editor}");
            }
        },
    );
}

fn show_photo_export_dialog(
    window: &gtk::Window,
    connection: Rc<RefCell<Connection>>,
    jobs: Vec<crate::edit::export_batch::ExportJob>,
    progress: Rc<OperationProgressUi>,
) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_spacing(12);
    content.set_margin_top(18);
    content.set_margin_bottom(6);
    content.set_margin_start(18);
    content.set_margin_end(18);

    let grid = gtk::Grid::new();
    grid.set_row_spacing(12);
    grid.set_column_spacing(12);

    if jobs.len() > 1 {
        let count = gtk::Label::new(Some(&format!("{} photos selected", jobs.len())));
        count.set_xalign(0.0);
        grid.attach(&count, 0, 0, 2, 1);
    }

    let size_label = gtk::Label::new(Some("Maximum long edge"));
    size_label.set_xalign(0.0);
    let size = gtk::DropDown::from_strings(&[
        "Original dimensions",
        "3840 px maximum (4K)",
        "2048 px maximum",
        "1920 px maximum (Full HD)",
        "1280 px maximum (HD)",
        "Custom maximum…",
    ]);
    size.set_selected(0);
    let size_row = if jobs.len() > 1 { 1 } else { 0 };
    grid.attach(&size_label, 0, size_row, 1, 1);
    grid.attach(&size, 1, size_row, 1, 1);

    let custom_size_label = gtk::Label::new(Some("Maximum long edge (px)"));
    custom_size_label.set_xalign(0.0);
    let custom_size = gtk::SpinButton::with_range(1.0, 30000.0, 100.0);
    custom_size.set_value(3000.0);
    custom_size.set_numeric(true);
    custom_size.set_digits(0);
    custom_size.set_tooltip_text(Some("Longest edge (px)"));
    let custom_size_row = size_row + 1;
    grid.attach(&custom_size_label, 0, custom_size_row, 1, 1);
    grid.attach(&custom_size, 1, custom_size_row, 1, 1);
    custom_size_label.set_visible(false);
    custom_size.set_visible(false);
    {
        let custom_size_label = custom_size_label.clone();
        let custom_size = custom_size.clone();
        size.connect_selected_notify(move |dropdown| {
            let visible = dropdown.selected() == 5;
            custom_size_label.set_visible(visible);
            custom_size.set_visible(visible);
        });
    }

    let quality_label = gtk::Label::new(Some("JPEG quality"));
    quality_label.set_xalign(0.0);
    let quality = gtk::Scale::with_range(gtk::Orientation::Horizontal, 60.0, 100.0, 1.0);
    quality.set_value(crate::edit::export_batch::default_export_quality() as f64);
    quality.set_draw_value(false);
    quality.set_hexpand(true);
    quality.set_tooltip_text(Some("JPEG quality"));
    let quality_value = gtk::Label::new(None);
    quality_value.set_width_chars(5);
    quality_value.set_xalign(1.0);
    quality_value.add_css_class("edit-adjustment-value");
    quality_value.set_text(&format!("{:.0}", quality.value()));
    let quality_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    quality_row.append(&quality);
    quality_row.append(&quality_value);
    let quality_grid_row = size_row + 2;
    grid.attach(&quality_label, 0, quality_grid_row, 1, 1);
    grid.attach(&quality_row, 1, quality_grid_row, 1, 1);
    quality.connect_value_changed({
        let quality_value = quality_value.clone();
        move |scale| quality_value.set_text(&format!("{:.0}", scale.value()))
    });

    let type_label = gtk::Label::new(Some("File type"));
    type_label.set_xalign(0.0);
    let file_type = gtk::DropDown::from_strings(
        &crate::edit::export_batch::ExportFormat::dialog_labels(),
    );
    file_type.set_selected(0);
    let type_row = size_row + 3;
    grid.attach(&type_label, 0, type_row, 1, 1);
    grid.attach(&file_type, 1, type_row, 1, 1);
    {
        let quality = quality.clone();
        let quality_label = quality_label.clone();
        file_type.connect_selected_notify(move |dropdown| {
            let enabled = dropdown.selected() == 0;
            quality.set_sensitive(enabled);
            quality_label.set_sensitive(enabled);
        });
    }
    content.append(&grid);
    let includes_nikon_raw = jobs.iter().any(|job| {
        crate::image_format::for_path(&job.source_path)
            .is_some_and(|format| format.id == "nikon_raw")
    });
    let size_help = gtk::Label::new(Some(if includes_nikon_raw {
        "NEF exports use full-resolution sensor data. Size limits the long edge; JPEG quality controls compression."
    } else {
        "Size limits the long edge; JPEG quality controls compression."
    }));
    size_help.set_xalign(0.0);
    size_help.set_wrap(true);
    size_help.add_css_class("dim-label");
    content.append(&size_help);
    let dialog = adw::AlertDialog::builder()
        .heading(if jobs.len() == 1 {
            "Export Photo"
        } else {
            "Export Photos"
        })
        .extra_child(&content)
        .close_response("cancel")
        .default_response("export")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("export", "Export");
    dialog.set_response_appearance("export", adw::ResponseAppearance::Suggested);

    {
        let window = window.clone();
        let size = size.clone();
        let custom_size = custom_size.clone();
        let quality = quality.clone();
        let file_type = file_type.clone();
        dialog.connect_response(Some("export"), move |_, _| {
            let max_edge = match size.selected() {
                1 => 3840,
                2 => 2048,
                3 => 1920,
                4 => 1280,
                5 => custom_size.value().round() as u32,
                _ => 0,
            };
            let quality = quality.value().round().clamp(60.0, 100.0) as u8;
            let format =
                crate::edit::export_batch::ExportFormat::from_dialog_index(file_type.selected());
            let jobs = jobs
                .iter()
                .map(|job| {
                    let mut job = job.clone();
                    job.file_name =
                        crate::edit::export_batch::file_name_for_format(&job.file_name, format);
                    job
                })
                .collect::<Vec<_>>();
            choose_photo_export_destination(
                &window,
                &connection,
                jobs,
                max_edge,
                quality,
                format,
                progress.clone(),
            );
        });
    }
    dialog.present(Some(window));
}

/// The library setting that holds the folder of the last photo export.
const EXPORT_FOLDER_SETTING: &str = "photo-export-folder";

fn choose_photo_export_destination(
    window: &gtk::Window,
    connection: &Rc<RefCell<Connection>>,
    jobs: Vec<crate::edit::export_batch::ExportJob>,
    max_edge: u32,
    quality: u8,
    format: crate::edit::export_batch::ExportFormat,
    progress: Rc<OperationProgressUi>,
) {
    let multiple = jobs.len() > 1;
    // Where the last export went. Left to itself, the system picker opens in a
    // folder of its own choice, and the photo is saved somewhere unexpected.
    let last_folder = crate::db::setting(&connection.borrow(), EXPORT_FOLDER_SETTING)
        .ok()
        .flatten()
        .map(std::path::PathBuf::from)
        .filter(|folder| folder.is_dir());
    let remember = {
        let connection = connection.clone();
        move |folder: &std::path::Path| {
            let folder = folder.to_string_lossy();
            if let Err(error) =
                crate::db::set_setting(&connection.borrow(), EXPORT_FOLDER_SETTING, &folder)
            {
                eprintln!("Could not remember the export folder: {error}");
            }
        }
    };
    if multiple {
        let dialog = gtk::FileDialog::builder()
            .title("Export Photos to Folder")
            .accept_label("Export")
            .modal(true)
            .build();
        if let Some(folder) = &last_folder {
            dialog.set_initial_folder(Some(&gio::File::for_path(folder)));
        }
        let parent = window.clone();
        dialog.select_folder(Some(window), None::<&gio::Cancellable>, move |result| {
            if let Some(file) = crate::save_dialog::chosen(&parent, result) {
                if let Some(path) = file.path() {
                    remember(&path);
                    if jobs.iter().any(|job| path.join(&job.file_name).exists()) {
                        let confirm = adw::AlertDialog::builder()
                            .heading("Export files already exist")
                            .body("Replace files with matching names, or keep both by adding numbers to the new filenames?")
                            .close_response("cancel")
                            .default_response("keep-both")
                            .build();
                        confirm.add_response("cancel", "Cancel");
                        confirm.add_response("keep-both", "Keep Both");
                        confirm.add_response("replace", "Replace Existing");
                        confirm.set_response_appearance(
                            "replace",
                            adw::ResponseAppearance::Destructive,
                        );
                        let parent = parent.clone();
                        let progress = progress.clone();
                        let jobs = jobs.clone();
                        let path = path.clone();
                        confirm.connect_response(None, move |_, response| {
                            if response == "keep-both" || response == "replace" {
                                start_photo_export_folder(
                                    progress.clone(),
                                    jobs.clone(),
                                    path.clone(),
                                    max_edge,
                                    quality,
                                    format,
                                    response == "replace",
                                );
                            }
                        });
                        confirm.present(Some(&parent));
                    } else {
                        start_photo_export_folder(
                            progress.clone(),
                            jobs.clone(),
                            path,
                            max_edge,
                            quality,
                            format,
                            false,
                        );
                    }
                }
            }
        });
    } else {
        let Some(job) = jobs.first().cloned() else {
            return;
        };
        let initial_name = job.file_name.clone();
        let on_selected = Rc::new(move |path: std::path::PathBuf, replace_existing| {
            if let Some(folder) = path.parent() {
                remember(folder);
            }
            start_photo_export_single(
                progress.clone(),
                job.clone(),
                path,
                max_edge,
                quality,
                format,
                replace_existing,
            );
        });
        crate::save_dialog::choose_export_save_path(
            window,
            "Export Photo",
            "Export",
            &initial_name,
            Some(format.extension()),
            last_folder,
            on_selected,
        );
    }
}

enum ExportProgressMessage {
    File { path: std::path::PathBuf, outcome: crate::operation_outcome::FileOutcome, reason: String },
    Update {
        done: usize,
        failed: usize,
    },
    Done(crate::edit::export_batch::BatchExportOutcome),
}

fn watch_export_progress(
    operation: activity::Operation,
    receiver: std::sync::mpsc::Receiver<ExportProgressMessage>,
    total: usize,
    folder: &std::path::Path,
) {
    let folder = folder
        .file_name()
        .unwrap_or(folder.as_os_str())
        .to_string_lossy()
        .into_owned();
    let mut operation = Some(operation);
    glib::timeout_add_local(Duration::from_millis(80), move || {
        loop {
            let message = match receiver.try_recv() {
                Ok(message) => message,
                Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if let Some(export) = operation.take() {
                        export.finish("Export failed — the export stopped unexpectedly");
                    }
                    return glib::ControlFlow::Break;
                }
            };
            match message {
                ExportProgressMessage::File { path, outcome, reason } => {
                    if let Some(export) = operation.as_ref() {
                        export.file(path, outcome, reason);
                    }
                }
                ExportProgressMessage::Update { done, failed } => {
                    if let Some(export) = operation.as_ref() {
                        export.progress(done as u64, Some(total as u64), failed as u64);
                    }
                }
                ExportProgressMessage::Done(outcome) => {
                    let cancelled = outcome
                        .errors
                        .iter()
                        .any(|error| error.contains("cancelled"));
                    let summary = if cancelled {
                        format!(
                            "Export stopped — {} exported · {} skipped · {} failed",
                            outcome.exported, outcome.skipped, outcome.failed
                        )
                    } else if outcome.exported == 0 && outcome.failed > 0 {
                        format!(
                            "Export failed — {} failed · {} skipped",
                            outcome.failed, outcome.skipped
                        )
                    } else if outcome.failed == 0 && outcome.skipped == 0 {
                        format!("Export complete — {} exported to “{folder}”", outcome.exported)
                    } else {
                        format!(
                            "Export complete — {} exported to “{folder}” · {} skipped · {} failed",
                            outcome.exported, outcome.skipped, outcome.failed
                        )
                    };
                    let summary = match outcome.camera_jpeg_summary() {
                        Some(fallbacks) => format!("{summary}\n{fallbacks}"),
                        None => summary,
                    };
                    for error in outcome.errors.iter().take(5) {
                        eprintln!("Export issue: {error}");
                    }
                    if let Some(export) = operation.take() {
                        export.finish(&summary);
                    }
                    return glib::ControlFlow::Break;
                }
            }
        }
    });
}

/// Begin an export operation whose Stop sets its own token.
fn begin_export(progress: &OperationProgressUi, total: usize) -> activity::Operation {
    let export = progress
        .activity()
        .begin(activity::OperationKind::Export, "Exporting photos", Some(total as u64));
    export.set_stop(None, None);
    export
}

fn start_photo_export_folder(
    progress: Rc<OperationProgressUi>,
    jobs: Vec<crate::edit::export_batch::ExportJob>,
    folder: std::path::PathBuf,
    max_edge: u32,
    quality: u8,
    format: crate::edit::export_batch::ExportFormat,
    replace_existing: bool,
) {
    let total = jobs.len();
    let export = begin_export(&progress, total);
    let cancel = export.cancel_token();
    let (sender, receiver) = std::sync::mpsc::channel();
    watch_export_progress(export, receiver, total, &folder);
    std::thread::spawn(move || {
        let outcome = crate::edit::export_batch::run_batch_export_with_workers_and_overwrite_reported(
            &jobs,
            &folder,
            max_edge,
            quality,
            format,
            crate::edit::export_batch::DEFAULT_BATCH_EXPORT_WORKERS,
            replace_existing,
            |job| crate::edit::export_batch::render_job(job),
            |done, _total, _filename, failed| {
                let _ = sender.send(ExportProgressMessage::Update { done, failed });
            },
            |path, outcome, reason| {
                let _ = sender.send(ExportProgressMessage::File { path, outcome, reason });
            },
            Some(&cancel),
        );
        let _ = sender.send(ExportProgressMessage::Done(outcome));
    });
}

fn start_photo_export_single(
    progress: Rc<OperationProgressUi>,
    job: crate::edit::export_batch::ExportJob,
    destination: std::path::PathBuf,
    max_edge: u32,
    quality: u8,
    format: crate::edit::export_batch::ExportFormat,
    replace_existing: bool,
) {
    let export = begin_export(&progress, 1);
    let cancel = export.cancel_token();
    let (sender, receiver) = std::sync::mpsc::channel();
    watch_export_progress(
        export,
        receiver,
        1,
        destination.parent().unwrap_or(&destination),
    );
    std::thread::spawn(move || {
        let outcome = if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            crate::edit::export_batch::BatchExportOutcome {
                errors: vec!["cancelled".into()],
                ..Default::default()
            }
        } else if !crate::source::file_available(&job.source_path) {
            crate::edit::export_batch::BatchExportOutcome {
                skipped: 1,
                errors: vec![format!("skipped (missing): {}", job.source_path)],
                ..Default::default()
            }
        } else {
            let render = |job: &crate::edit::export_batch::ExportJob| {
                crate::edit::export_batch::render_job(job)
            };
            let result = if replace_existing {
                crate::edit::export_batch::export_job_to_confirmed_replace(
                    &job,
                    &destination,
                    max_edge,
                    quality,
                    format,
                    &render,
                )
            } else {
                crate::edit::export_batch::export_job_to(
                    &job,
                    &destination,
                    max_edge,
                    quality,
                    format,
                    &render,
                )
            };
            match result {
                Ok(provenance) => {
                    let mut outcome = crate::edit::export_batch::BatchExportOutcome::default();
                    outcome.record_export(&job, &provenance);
                    outcome
                }
                Err(error) => crate::edit::export_batch::BatchExportOutcome {
                    failed: 1,
                    errors: vec![format!("{}: {error:#}", job.source_path)],
                    ..Default::default()
                },
            }
        };
        let _ = sender.send(ExportProgressMessage::Update {
            done: 1,
            failed: outcome.failed,
        });
        if outcome.exported > 0 {
            let _ = sender.send(ExportProgressMessage::File { path: destination, outcome: crate::operation_outcome::FileOutcome::Exported, reason: String::new() });
        } else if outcome.skipped > 0 {
            let _ = sender.send(ExportProgressMessage::File { path: job.source_path.into(), outcome: crate::operation_outcome::FileOutcome::Skipped, reason: "Source missing".into() });
        } else if outcome.failed > 0 {
            let _ = sender.send(ExportProgressMessage::File { path: job.source_path.into(), outcome: crate::operation_outcome::FileOutcome::Failed, reason: outcome.errors.first().cloned().unwrap_or_default() });
        }
        let _ = sender.send(ExportProgressMessage::Done(outcome));
    });
}

    let parent_for_export = window.clone();
    let gallery_for_export = gallery.clone();
    let progress_for_export = operation_progress.clone();

    let export_anchored: ExportAnchored = {
        let parent_for_export = parent_for_export;
        let gallery_for_export = gallery_for_export;
        let progress_for_export = progress_for_export;
        let connection_for_export = connection.clone();
        Rc::new(move |photo: &crate::photo_object::PhotoObject| {
            let ids = gallery_for_export.selected_photo_ids(Some(photo.id()));
            let jobs = anchored_export_jobs(photo, &ids, gallery_for_export.photo_objects());
            if jobs.is_empty() {
                return;
            }
            show_photo_export_dialog(
                parent_for_export.upcast_ref::<gtk::Window>(),
                connection_for_export.clone(),
                jobs,
                progress_for_export.clone(),
            );
        })
    };
    info.export.connect_clicked({
        let info = Rc::downgrade(&info);
        let export_anchored = export_anchored.clone();
        move |_| {
            if let Some(photo) = info.upgrade().and_then(|info| info.shown_photo()) {
                export_anchored(&photo);
            }
        }
    });
    export_slot.replace(Some(export_anchored));
    // Export Album… (sidebar and album card menus): the whole album through
    // the same Export dialog.
    {
        let connection = connection.clone();
        let parent = window.clone().upcast::<gtk::Window>();
        let progress = operation_progress.clone();
        let export_album = gio::SimpleAction::new(
            sidebar::EXPORT_ALBUM_ACTION.trim_start_matches("win."),
            Some(glib::VariantTy::INT64),
        );
        export_album.connect_activate(move |_, target| {
            let Some(album_id) = target.and_then(|value| value.get::<i64>()) else {
                return;
            };
            let jobs: Vec<_> = photo_list::album_export_photos(&connection.borrow(), album_id)
                .iter()
                .map(|record| {
                    let object = crate::photo_object::PhotoObject::from_photo(record);
                    crate::edit::export_batch::ExportJob::from_record(
                        object.path(),
                        object.rotation(),
                        object.edit_recipe(),
                        object.width(),
                        object.height(),
                        &object.filename(),
                    )
                })
                .collect();
            if jobs.is_empty() {
                show_error(
                    parent.upcast_ref(),
                    "Nothing to export",
                    "This album has no photos.",
                );
                return;
            }
            show_photo_export_dialog(&parent, connection.clone(), jobs, progress.clone());
        });
        window.add_action(&export_album);
    }
    // The Scrapbook Library selection is independent of the photo grid;
    // export the exact clicked photo through PIC's normal export dialog.
    scrapbook_export_slot.replace(Some(Rc::new({
        let connection = connection.clone();
        let parent = window.clone().upcast::<gtk::Window>();
        let progress = operation_progress.clone();
        move |id| {
            let Some(record) = db::photo(&connection.borrow(), id).ok().flatten() else {
                return;
            };
            let object = crate::photo_object::PhotoObject::from_photo(&record);
            let job = crate::edit::export_batch::ExportJob::from_record(
                object.path(),
                object.rotation(),
                object.edit_recipe(),
                object.width(),
                object.height(),
                &object.filename(),
            );
            show_photo_export_dialog(&parent, connection.clone(), vec![job], progress.clone());
        }
    })));

    let info_for_print = Rc::downgrade(&info);
    let window_for_print = window.clone();
    let connection_for_print = connection.clone();
    let activity_for_print = operation_progress.activity().clone();
    let gallery_for_print = gallery.clone();

    info.print.connect_clicked(move |_| {
        let Some(photo) = info_for_print.upgrade().and_then(|info| info.shown_photo()) else {
            return;
        };

        // Print every selected photo (the full multi-selection, falling back
        // to the anchor photo when nothing extra is selected). PhotoObject is
        // a GTK object and must stay on the GTK thread: copy only Send-safe
        // scalar/string values into the print requests; the renders happen on
        // a worker thread while the dialog runs here.
        let ids = gallery_for_print.selected_photo_ids(Some(photo.id()));
        let requests = anchored_print_requests(&connection_for_print.borrow(), &photo, &ids);

        print_photos(&window_for_print, &connection_for_print, &activity_for_print, requests);
    });

    let layout_started = Instant::now();
    let (
        main_split,
        main_surface,
        sidebar,
        thumbnail_recovery_requested,
        thumbnail_recovery_deferred,
        sidebar_for_events,
        right_column,
        right_header,
        _search,
        left_column,
        sidebar_shell,
        sidebar_widgets,
    ) = include!("layout.rs");
    crate::startup_trace::mark("layout_widgets_done", Some(layout_started));

    // Up/Down in the viewer moves to the previous or next collection in the
    // sidebar's visible order (candidate 18).
    {
        let navigation = CollectionNavigation::new(CollectionNavigationParts {
            connection: connection.clone(),
            filter: filter.clone(),
            search: search_text.clone(),
            sort: sort.clone(),
            group_mode: group_mode.clone(),
            gallery: gallery.clone(),
            lightbox: lightbox.clone(),
            front: front.clone(),
            sidebar_destinations: {
                let sidebar = sidebar_selection_slot.clone();
                Rc::new(move || {
                    sidebar
                        .borrow()
                        .as_ref()
                        .map(sidebar::navigation_destinations)
                        .unwrap_or_default()
                })
            },
            enter_destination: {
                let enter = enter_destination_slot.clone();
                Rc::new(move |page| {
                    if let Some(enter) = enter.borrow().as_ref() {
                        enter(page);
                    }
                })
            },
            reveal_folder_row: {
                let sidebar = sidebar_selection_slot.clone();
                Rc::new(move |folder_id| {
                    if let Some(sidebar) = sidebar.borrow().as_ref().cloned() {
                        // After the row is selected and laid out.
                        glib::timeout_add_local_once(Duration::from_millis(100), move || {
                            sidebar::scroll_to_folder(&sidebar, folder_id);
                        });
                    }
                })
            },
        });
        navigation.install();
    }

    // The gallery's side of the window keys (`shortcuts.rs` decides which
    // key is which command through `key_dispatch::key_command`).
    {
        let gallery_for_keys = gallery.clone();
        let window_for_keys = window.clone();
        let filter_for_keys = filter.clone();
        let marks_for_keys = action_context.clone();
        let search_for_keys = search_text.clone();
        let focus_in_gallery: Rc<dyn Fn() -> bool> = {
            let gallery = gallery.clone();
            Rc::new(move || {
                std::iter::successors(gtk::prelude::RootExt::focus(&window_for_keys), |widget| {
                    widget.parent()
                })
                .any(|widget| widget == gallery.visible_root())
            })
        };
        let run: Rc<dyn Fn(key_dispatch::KeyCommand, gtk::gdk::Key) -> bool> =
            Rc::new(move |command, key| match command {
                key_dispatch::KeyCommand::GalleryBrowse { control } => {
                    let current_photo_id =
                        marks_for_keys.info.current_photo().map(|photo| photo.id());
                    gallery_for_keys.navigate_browser_key(key, control, current_photo_id)
                }
                key_dispatch::KeyCommand::SelectAll => {
                    // Ctrl+A selects the complete visible result set. A
                    // folder normally scopes selection to the active folder,
                    // but search can return matches from elsewhere in the
                    // catalogue, so its filtered gallery is the scope.
                    let folder_id = if search_for_keys.borrow().is_empty() {
                        match filter_for_keys.get() {
                            sidebar::SidebarFilter::Folder(sidebar_folder_id) => {
                                gallery_for_keys.selected_folder_id().or(Some(sidebar_folder_id))
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!("UI TRACE ctrl_a folder_id={folder_id:?}");
                    }
                    gallery_for_keys.select_all_keyboard_scope(folder_id);
                    true
                }
                key_dispatch::KeyCommand::ClearSelection => {
                    gallery_for_keys.clear_keyboard_selection();
                    true
                }
                key_dispatch::KeyCommand::CopyEdits => {
                    if let Some(photo) = marks_for_keys.info.current_photo() {
                        copy_edits(&marks_for_keys, &photo);
                    }
                    true
                }
                key_dispatch::KeyCommand::PasteEdits => {
                    if let Some(photo) = marks_for_keys.info.current_photo() {
                        // Like the marks: the viewer and Compare change the
                        // photo on screen, the gallery its selection.
                        let front = marks_for_keys.front.upgrade().map(|front| front.current());
                        let shown_only = front == Some(Front::Compare)
                            || (front == Some(Front::Lightbox)
                                && !marks_for_keys.info.viewer_picking());
                        let ids = if shown_only {
                            vec![photo.id()]
                        } else {
                            selected_photo_ids(&marks_for_keys, Some(photo.id()))
                        };
                        paste_edits(&marks_for_keys, ids);
                    }
                    true
                }
                key_dispatch::KeyCommand::SetRating(stars) => {
                    if let Some(photo) = marks_for_keys.info.current_photo() {
                        photo_mark_commands::run(
                            &marks_for_keys,
                            MarkIntent::SetRating(stars),
                            &photo,
                        );
                    }
                    true
                }
                _ => false,
            });
        gallery_keys_slot.replace(Some(key_dispatch::GalleryKeys { focus_in_gallery, run }));
    }

    // Compare opens on the gallery selection (Shift+C, or the selection strip's
    // Compare button) and takes its own keys while in front.
    {
        let open_compare: Rc<dyn Fn() -> bool> = {
            let gallery = Rc::downgrade(&gallery);
            let compare = compare.clone();
            let info = info.clone();
            let lightbox = Rc::downgrade(&lightbox);
            let front = Rc::downgrade(&front);
            Rc::new(move || {
                // The button and C close Compare again.
                if compare.is_open() {
                    compare.close();
                    return true;
                }
                let Some(gallery) = gallery.upgrade() else {
                    return false;
                };
                if gallery.collage_selection_mode() {
                    return false;
                }
                // Over the viewer: Compare starts on its photo, browses its
                // photos, and Escape comes back to it.
                let viewer = front
                    .upgrade()
                    .is_some_and(|front| front.current() == Front::Lightbox);
                if std::env::var_os("PIC_SCROLL_TRACE").is_some() {
                    eprintln!("PIC_COMPARE_TRACE open from_viewer={viewer}");
                }
                if let Some(lightbox) = lightbox.upgrade().filter(|_| viewer) {
                    let Some(anchor) = lightbox.current_photo().map(|photo| photo.id()) else {
                        return false;
                    };
                    let scroll = gallery.scroll_position();
                    let picked = if info.viewer_picking() {
                        gallery.selected_photos()
                    } else {
                        Vec::new()
                    };
                    let opened = if picked.len() >= 2 {
                        compare.open(&picked, Some(anchor), scroll).is_ok()
                    } else {
                        compare
                            .open_from_viewer(&lightbox.photos(), anchor, scroll)
                            .is_ok()
                    };
                    if opened {
                        lightbox.close();
                    }
                    return opened;
                }
                let selection = gallery.selected_photos();
                let anchor = info.current_photo().map(|photo| photo.id());
                let scroll = gallery.scroll_position();
                if selection.len() >= 2 {
                    return compare.open(&selection, anchor, scroll).is_ok();
                }
                // One photo: Compare starts on it and browses the whole
                // view.
                let Some(anchor) = selection.first().map(|photo| photo.id()).or(anchor) else {
                    return false;
                };
                compare
                    .open_on_view(&gallery.photo_objects(), anchor, scroll)
                    .is_ok()
            })
        };
        {
            let open_compare = open_compare.clone();
            info.compare.connect_clicked(move |_| {
                open_compare();
            });
        }
        let compare = compare.clone();
        compare_keys_slot.replace(Some(Rc::new(move |command| match command {
            key_dispatch::KeyCommand::OpenCompare => open_compare(),
            command => compare.run_key(command),
        })));
    }
    // A sidebar destination is another gallery: Compare ends there.
    {
        let compare = compare.clone();
        filter.connect_changed(move |_| compare.end());
    }

    // Appearance button: opens Settings → Themes, where the theme list is
    // built from the theme folders on disk. toolbar.rs appends the
    // `settings` button to the infobar utilities.
    let settings = crate::window::theme::appearance_button();
    theme_engine.set_appearance_button(&settings);
    // Theme switches redraw the albums home so covers pick up the palette.
    // Window chrome (traffic lights vs native title buttons) is wired inside
    // layout.rs, where the headers and the placement closure live.
    theme_engine.set_post_apply(theme_post_apply);
    {
        let present_settings_for_appearance = present_settings.clone();
        settings.connect_clicked(move |_| {
            present_settings_for_appearance(Some("themes"));
        });
    }
    let (refresh, metadata_panel) = include!("toolbar.rs");
    #[cfg(target_os = "linux")]
    screenshot::install(action_context.clone(), rebuild_folder_watches.clone(), open_draw);
    metadata_panel.set_operation_progress(operation_progress.clone());
    // Suppress the metadata bar while viewing a photo and restore its prior
    // mode (individual filters or ALL columns) when returning to the grid.
    // The InfoBar, Properties and the metadata panel follow the front
    // surface through one listener.
    front_mirrors::FrontMirrors {
        info: info.clone(),
        properties: properties.clone(),
        metadata_panel: metadata_panel.clone(),
        gallery: Rc::downgrade(&gallery),
        filter: filter.clone(),
        selection_preview_limit: SELECTION_INFOBAR_PREVIEW_LIMIT,
    }
    .connect(&front);
    // Restore the panel before preparing the destination grid. The lightbox
    // still covers the combined surface, so GTK can finish the gallery's
    // shorter allocation before the close fade reveals it.
    {
        let panel_for_close = metadata_panel.clone();
        lightbox.set_close_started_handler(move || {
            panel_for_close.set_lightbox_open(false);
        });
    }

    // The viewer must include the metadata panel's former space. Parent it
    // above the combined panel and gallery surface, so hiding the panel frees
    // that height to the lightbox while the gallery reflows behind its cover.
    gallery_overlay.remove_overlay(&lightbox.root);
    let gallery_surface = gtk::Overlay::new();
    gallery_surface.set_hexpand(true);
    gallery_surface.set_vexpand(true);
    let gallery_stack = gtk::Box::new(gtk::Orientation::Vertical, 0);
    gallery_stack.add_css_class("gallery-content-surface");
    // The transparent filter panel should reveal the same surface as the grid.
    gallery_stack.add_css_class("photo-grid");
    gallery_stack.set_hexpand(true);
    gallery_stack.set_vexpand(true);
    gallery_stack.append(&metadata_panel.root);
    gallery_stack.append(&content);
    gallery_surface.set_child(Some(&gallery_stack));
    // Compare sits under the viewer and its Properties panel, which serve it
    // too (the panel shows Compare's active photo).
    gallery_surface.add_overlay(compare.root());
    gallery_surface.add_overlay(&lightbox.root);
    // Keep the viewer's Properties panel above the lightbox itself. The
    // shared InfoBar routes toggles here while the lightbox is active.
    gallery_surface.add_overlay(&lightbox_properties_panel);
    // Both start under the filter panel when it is open in the viewer. The
    // gallery, with the panel at its top, is laid out before its overlays.
    gallery_surface.connect_get_child_position({
        let panel = Rc::downgrade(&metadata_panel);
        let below: [gtk::Widget; 2] = [
            lightbox.root.clone().upcast(),
            lightbox_properties_panel.clone().upcast(),
        ];
        move |surface, child| {
            if !below.contains(child) {
                return None;
            }
            let (width, height) = (surface.width(), surface.height());
            let top = panel.upgrade()?.height_over_viewer().min(height);
            Some(gtk::gdk::Rectangle::new(0, top, width, height - top))
        }
    });
    // The photostrip lies along the bottom of the viewer, which makes room
    // for it; the gallery underneath keeps its size and scroll position.
    gallery_surface.add_overlay(&photostrip.root);
    let compare_photostrip = viewer_photostrip::build_for_compare(&compare, &connection);
    let sync_photostrip = viewer_photostrip::present(
        &window,
        &lightbox,
        &photostrip,
        Some(&compare_photostrip),
        Some(&edit_photostrip),
        &lightbox_properties_panel,
        &immersive_active,
        Some(viewer_photostrip::StripButton::new(
            &info,
            &front,
            &edit_photostrip,
            &connection,
        )),
    );
    front.connect_changed({
        let sync = sync_photostrip.clone();
        move |_| sync()
    });
    right_column.append(&right_header);
    right_column.append(&gallery_surface);
    // Allocate the toolbar outside the viewer. An overlay here made Fit
    // center in a taller area whose bottom was covered by the toolbar.
    info.root.set_hexpand(true);
    info.root.set_valign(gtk::Align::End);
    right_column.append(&info.root);
    // The header has a parent now: place it above a compact rail if the
    // window controls are on the left (issue #297).
    sidebar_widgets.sync_controls();
    // Build the immersive overlays once from PIC's existing controls.
    include!("immersive.rs");
    {
        let panel=metadata_panel.clone();
        window.connect_close_request(move |_| {panel.cancel_index();glib::Propagation::Proceed});
    }

    window.set_content(Some(&main_surface));
    crate::startup_trace::mark("widget_content_and_signals_done", Some(build_started));

    let startup_gallery = gallery.clone();
    let startup_photos_for_idle = startup_photos.clone();
    let startup_view_restored = Rc::new(Cell::new(false));
    let last_activated_for_restore = last_activated_photo_id.clone();
    let restore_startup_view: Rc<dyn Fn()> = {
        let restored = startup_view_restored.clone();
        let gallery = gallery.clone();
        let albums_home = albums_home.clone();
        let recovery_requested = thumbnail_recovery_requested.clone();
        Rc::new(move || {
            if restored.replace(true) {
                return;
            }
            restore_saved_viewport(
                &gallery,
                &albums_home,
                SavedViewport {
                    filter: initial_filter,
                    activated_photo: last_activated_for_restore.get(),
                    anchor_photo: saved_view_photo_id,
                    gallery_scroll: saved_view_scroll,
                    albums_scroll: saved_albums_scroll,
                },
            );
            recovery_requested.set(true);
        })
    };
    let startup_generation = REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed);
    populate_startup_gallery(
        startup_gallery, gallery_scroll_stack.clone().upcast(), startup_photos_for_idle,
        Rc::new(move || REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed) == startup_generation),
        restore_startup_view,
    );

    // Responsive sidebar transition.
    //
    // Do not use an AdwBreakpoint to flip `collapsed` directly: changing
    // collapsed is a structural side-by-side -> overlay switch and therefore
    // looks like the sidebar is cut out before its drawer animation can run.
    //
    // Instead stage the transition:
    //   narrow: slide sidebar out -> then collapse
    //   wide:   expand while hidden -> then slide sidebar in
    //
    // Small hysteresis avoids chattering when the user drags around 1050 px.
    // The widths and hysteresis live in `sidebar_presentation::breakpoint_step`.

    {
        // The sidebar presentation module decides each step (and ignores the
        // breakpoint while immersive, where the sidebar must stay a
        // collapsed overlay); its adapter times the two-phase transitions.
        let widgets = sidebar_widgets.clone();
        window.add_tick_callback(move |window, _| {
            widgets.dispatch(SidebarEvent::BreakpointCrossed {
                window_width: window.width(),
            });
            glib::ControlFlow::Continue
        });
    }

    crate::css::install_foundation(&display);
    // Apply the persisted theme (and the base layer) before the window's
    // first rendered frame. Must run after the foundation so the base theme
    // is added after base.css at the same priority and wins.
    theme_engine.startup();

    let (scan_sender, scan_receiver) = std::sync::mpsc::channel::<ScanUiEvent>();
    let (refresh_prepare_sender, refresh_prepare_receiver) =
        std::sync::mpsc::channel::<RefreshPrepareEvent>();

    let scan_job = Rc::new(RefCell::new(ScanJob::default()));
    maintenance_cancel_scans.replace(Some({
        let scan_job = scan_job.clone();
        let folder_watcher = folder_watcher.clone();
        let operation_progress = operation_progress.clone();
        Rc::new(move || {
            let traced = std::env::var_os("PIC_LIBRARY_MAINTENANCE_TRACE").is_some();
            scan_job::stop_for_cleared_database(&scan_job, operation_progress.activity());
            folder_watcher.clear_pending();
            if traced {
                eprintln!("PIC_LIBRARY_MAINTENANCE action=cancel_scans phase=complete");
            }
        })
    }));
    sidebar::bind_refresh_gate(&sidebar, &refresh);
    {
        let job = scan_job.clone();
        let refresh = refresh.downgrade();
        // Includes preparation and cancellation acknowledgement, not merely
        // the time an individual folder worker is active.
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(refresh) = refresh.upgrade() else {
                return glib::ControlFlow::Break;
            };
            refresh.set_sensitive(job.borrow().is_idle());
            glib::ControlFlow::Continue
        });
    }
    // Scans and batch operations share the compact Stop control in the
    // notification panel beside Search.
    let start_next_scan: Rc<dyn Fn()> = {
        let scan_job = scan_job.clone();
        let scan_sender = scan_sender.clone();
        Rc::new(move || {
            scan_job.borrow_mut().start_next(|root, generation, resume| {
                let database = db::active_database_path().ok()?;
                Some(spawn_tagged_scan(
                    root.to_owned(),
                    database,
                    generation,
                    scan_sender.clone(),
                    resume,
                ))
            });
        })
    };

    refresh_folder_slot.replace(Some({
        let scan_job = scan_job.clone();
        let refresh_prepare_sender = refresh_prepare_sender.clone();
        let operation_progress = operation_progress.clone();
        let refresh = refresh.clone();
        Rc::new(move |reason: PhotoScanRequestReason, path: String| {
            let Some(generation) = scan_job.borrow_mut().begin_refresh(reason) else {
                return;
            };
            // A full Refresh All may still have a background availability/sidebar
            // rebuild pending. Do not let that stale worker mutate the sidebar
            // while a targeted folder refresh is starting.
            refresh.set_sensitive(false);
            invalidate_availability_refreshes();
            let activity = operation_progress.activity();
            activity.set_preparing(true);
            activity.set_preparing_status(&format!("Refreshing {}…", crate::source::filename(&path)));
            activity.set_preparing_stoppable(true);
            let sender = refresh_prepare_sender.clone();
            let database = db::active_database_path();
            std::thread::spawn(move || {
                let imported_root = database
                    .and_then(|database| db::open_existing(&database))
                    .and_then(|connection| db::folders(&connection))
                    .map(|folders| {
                        folders
                            .into_iter()
                            .any(|folder| folder.path == path && folder.imported_root)
                    })
                    .map_err(|error| error.to_string());
                let _ = sender.send(RefreshPrepareEvent::FolderReady {
                    generation,
                    path,
                    imported_root,
                });
            });
        })
    }));

    // Debounce/coalesce monitor activity independently from scan authorization.
    // One busy scan cannot be interrupted by a watch event; the dirty root
    // remains pending and is submitted after the current job becomes idle.
    {
        let folder_watcher = folder_watcher.clone();
        let scan_job = scan_job.clone();
        let refresh_folder_slot = refresh_folder_slot.clone();
        glib::timeout_add_local(Duration::from_millis(250), move || {
            let busy = !scan_job.borrow().is_idle();
            if let Some(path) = folder_watcher.take_due(busy) {
                if let Some(callback) = refresh_folder_slot.borrow().as_ref() {
                    callback(PhotoScanRequestReason::DebouncedWatchRefresh, path);
                }
            }
            glib::ControlFlow::Continue
        });
    }
    rebuild_folder_watches();

    let cancel_scan_job: Rc<dyn Fn()> = {
        let scan_job = scan_job.clone();
        let connection = connection.clone();
        let refresh_status_progress = operation_progress.clone();
        Rc::new(move || {
            // Stop means the whole current job. In particular, a library refresh
            // must not continue with the next queued folder after cancellation.
            let kind = scan_job.borrow().kind();
            let stopped = scan_job.borrow_mut().stop();
            // The thumbnail worker may finish its current decoder batch before
            // it reports cancellation. Hide/disable Stop immediately so the
            // user sees that the request was accepted.
            let activity = refresh_status_progress.activity();
            activity.set_preparing_stoppable(false);
            activity.set_preparing_status(if matches!(kind, Some(scan_job::ScanJobKind::Refresh | scan_job::ScanJobKind::FolderRefresh)) {
                "Stopping refresh…"
            } else { "Stopping scan…" });
            // Last: SQLite can wait for the writer.
            local_import::pause_network_imports(&connection.borrow(), &stopped);
        })
    };
    // Each operation's row stops only that operation; the preparation row
    // (before a scan's first folder starts) stops the scan job.
    operation_progress.activity().set_preparing_stop(cancel_scan_job.clone());

    // Recover existing indexed photos at startup, on mount changes, or after
    // manual Refresh. Offline drives may stay disconnected for hours; leave
    // them idle until one of those events requests another recovery pass.
    let startup_paths = std::sync::Arc::new(
        startup_photos
            .iter()
            .map(|photo| photo.path.clone())
            .collect::<std::collections::HashSet<_>>(),
    );
    let start_thumbnail_recovery: Rc<dyn Fn()> = {
        let connection = connection.clone();
        let scan_job = scan_job.clone();
        let sender = scan_sender.clone();
        let requested = thumbnail_recovery_requested.clone();
        let operation_progress = operation_progress.clone();
        Rc::new(move || {
            if !scan_job.borrow().is_idle() || !requested.get() {
                return;
            }
            crate::startup_trace::mark("thumbnail_recovery_start", None);
            let recovery_query_started = Instant::now();
            let Ok(mut photos) = db::photos(&connection.borrow(), None, false, None) else {
                return;
            };
            crate::startup_trace::mark(
                "thumbnail_recovery_photo_query",
                Some(recovery_query_started),
            );
            retain_enabled_formats(&connection.borrow(), &mut photos);
            requested.set(false);
            // No enabled photos need no cache checks, worker, or progress UI.
            if photos.is_empty() {
                return;
            }
            let Some((generation, control)) = scan_job.borrow_mut().begin_maintenance() else {
                return;
            };
            let activity = operation_progress.activity();
            activity.set_preparing(true);
            activity.set_preparing_status("Checking previews…");
            activity.set_preparing_stoppable(true);
            spawn_thumbnail_recovery(
                photos,
                startup_paths.clone(),
                generation,
                sender.clone(),
                control,
            );
        })
    };
    let restored_for_recovery_fallback = startup_view_restored.clone();
    let recovery_requested_for_fallback = thumbnail_recovery_requested.clone();
    glib::timeout_add_local_once(Duration::from_secs(5), move || {
        if !restored_for_recovery_fallback.get() {
            crate::startup_trace::mark("thumbnail_recovery_fallback_request", None);
            recovery_requested_for_fallback.set(true);
        }
    });

    let parent = window.clone();
    let connection_for_import = connection.clone();
    let sidebar_refresh_for_import = availability_refresh.clone();
    let scan_job_for_import = scan_job.clone();
    let start_next_scan_for_import = start_next_scan.clone();

    sd_import_slot.replace(Some({
        let parent = parent.clone();
        let connection = connection_for_import.clone();
        let sidebar_refresh = sidebar_refresh_for_import.clone();
        let scan_job = scan_job_for_import.clone();
        let start_next_scan = start_next_scan_for_import.clone();
        let operation_progress = operation_progress.clone();
        Rc::new(move || {
            let connection = connection.clone();
            let sidebar_refresh = sidebar_refresh.clone();
            let scan_job = scan_job.clone();
            let start_next_scan = start_next_scan.clone();
            let operation_progress = operation_progress.clone();
            let imported: Rc<dyn Fn(String)> = Rc::new(move |root: String| {
                if let Err(error) = local_import::queue_local_import(&connection, &scan_job, &root) {
                    eprintln!("Could not register imported SD-card destination {root}: {error}");
                    return;
                }
                sidebar_refresh();
                start_next_scan();
            });
            crate::sd_import::present(&parent, imported, operation_progress);
        })
    }));

    #[cfg(target_os = "linux")]
    let scan_job_for_network = scan_job_for_import.clone();
    #[cfg(target_os = "linux")]
    let start_next_scan_for_network = start_next_scan_for_import.clone();
    #[cfg(target_os = "linux")]
    let connection_for_network = connection_for_import.clone();
    #[cfg(target_os = "linux")]
    let sidebar_refresh_for_network = sidebar_refresh_for_import.clone();
    #[cfg(target_os = "linux")]
    let parent_for_network = parent.clone();

    let queue_explicit_local_import: Rc<dyn Fn(String)> = {
        let connection = connection_for_import.clone();
        let sidebar_refresh = sidebar_refresh_for_import.clone();
        let scan_job = scan_job_for_import.clone();
        let start_next_scan = start_next_scan_for_import.clone();
        Rc::new(move |root: String| {
            match local_import::queue_local_import(&connection, &scan_job, &root) {
                Ok(()) => {
                    sidebar_refresh();
                    start_next_scan();
                }
                Err(error) => eprintln!("Could not import folder {root}: {error}"),
            }
        })
    };
    let selected_local_folder: Rc<dyn Fn(String)> = {
        let connection = connection_for_import.clone();
        let parent = parent.clone();
        let queue = queue_explicit_local_import.clone();
        Rc::new(move |root: String| {
            let exclusions = match db::excluded_folders(&connection.borrow()) {
                Ok(rules) => rules,
                Err(error) => {
                    eprintln!("Could not read excluded folders: {error}");
                    return;
                }
            };
            let blocked = exclusions.into_iter().filter(|excluded| {
                db::path_is_excluded(&root, std::slice::from_ref(excluded))
            }).collect::<Vec<_>>();
            if blocked.is_empty() {
                queue(root);
                return;
            }
            let dialog = adw::AlertDialog::builder()
                .heading("This folder is excluded")
                .body("You previously chose Remove & Exclude. Restore this folder to the library and import its photos?")
                .close_response("cancel")
                .build();
            dialog.add_response("cancel", "Keep Excluded");
            dialog.add_response("restore", "Restore & Import");
            dialog.set_response_appearance("restore", adw::ResponseAppearance::Suggested);
            let connection_for_restore = connection.clone();
            let queue_for_restore = queue.clone();
            dialog.connect_response(Some("restore"), move |_, _| {
                for excluded in &blocked {
                    if let Err(error) = db::restore_excluded_folder(&connection_for_restore.borrow(), excluded) {
                        eprintln!("Could not restore excluded folder {excluded}: {error}");
                        return;
                    }
                }
                queue_for_restore(root.clone());
            });
            dialog.present(Some(&parent));
        })
    };
    let choose_local_folder: Rc<dyn Fn()> = {
        let parent = parent.downgrade();
        let selected = selected_local_folder;
        Rc::new(move || {
            let Some(parent) = parent.upgrade() else {
                return;
            };
            let selected = selected.clone();
            let dialog = gtk::FileDialog::builder()
                .title("Import Local Folder")
                .accept_label("Import")
                .modal(true)
                .build();
            dialog.select_folder(Some(&parent), None::<&gio::Cancellable>, move |result| {
                if let Ok(file) = result {
                    selected(crate::source::reference(&file));
                }
            });
        })
    };
    import_folder_slot.replace(Some(choose_local_folder));
    // Only persisted unfinished jobs authorize continuation. A completed root,
    // sidebar selection, or a generic startup signal never requests discovery.
    #[cfg(target_os="linux")]
    match db::resumable_network_imports(&connection.borrow()) {
        Ok(roots) if !roots.is_empty() => {
            for root in roots { scan_job.borrow_mut().queue_import(root); }
            start_next_scan();
        }
        Ok(_) => {},
        Err(error) => eprintln!("Could not recover unfinished network imports: {error}"),
    }
    let getting_started = gio::SimpleAction::new("getting-started", None);
    {
        let show_setup = library_home.setup_action();
        let slot = library_navigation_slot.clone();
        let filter = filter.clone();
        let set_help_return = library_home.help_return_setter();
        help_keys_slot.replace(Some((library_home.help_open(), library_home.close_help_action())));
        getting_started.connect_activate(move |_, _| {
            // Closing Help (Back, Escape, mouse Back) returns to this view.
            let previous = filter.get();
            let back = (previous != sidebar::SidebarFilter::Library).then(|| {
                let slot = slot.clone();
                Rc::new(move || {
                    if let Some(navigate) = slot.borrow().as_ref() {
                        navigate(previous);
                    }
                }) as Rc<dyn Fn()>
            });
            if let Some(navigate) = slot.borrow().as_ref() {
                navigate(sidebar::SidebarFilter::Library);
                // After the navigation: entering the Library home clears
                // any earlier return.
                set_help_return(back);
                show_setup();
            }
        });
    }
    window.add_action(&getting_started);
    open_files::install(&window, &lightbox, &connection, &front);

    #[cfg(target_os="linux")]
    add_network_share_slot.replace(Some(Rc::new(move || {
        let scan_job=scan_job_for_network.clone();
        let start_next_scan=start_next_scan_for_network.clone();
        let connection=connection_for_network.clone();
        let sidebar_refresh=sidebar_refresh_for_network.clone();
        let queue_network_import: Rc<dyn Fn(String)> = Rc::new(move |root: String| {
            if scan_job.borrow().has(&root) { return; }
            if let Err(error)=db::mark_import_root(&connection.borrow(),&root){
                eprintln!("Could not register imported folder {root}: {error}");
                return;
            }
            if let Err(error)=db::register_network_import(&connection.borrow(),&root) {
                eprintln!("Could not save queued network import {root}: {error}");return;
            }
            crate::source::roots().add_root(&root);
            sidebar_refresh();
            scan_job.borrow_mut().queue_import(root);
            start_next_scan();
        });
        let selected: Rc<dyn Fn(String)> = {
            let connection = connection_for_network.clone();
            let parent = parent_for_network.clone();
            let queue = queue_network_import.clone();
            Rc::new(move |root: String| {
                let rules = match db::excluded_folders(&connection.borrow()) {
                    Ok(rules) => rules,
                    Err(error) => {
                        eprintln!("Could not read excluded folders: {error}");
                        return;
                    }
                };
                let blocked = rules.into_iter().filter(|excluded| {
                    db::path_is_excluded(&root, std::slice::from_ref(excluded))
                }).collect::<Vec<_>>();
                if blocked.is_empty() {
                    queue(root);
                    return;
                }
                let dialog = adw::AlertDialog::builder()
                    .heading("This network folder is excluded")
                    .body("You previously chose Remove & Exclude. Restore this folder and import its photos?")
                    .close_response("cancel")
                    .build();
                dialog.add_response("cancel", "Keep Excluded");
                dialog.add_response("restore", "Restore & Import");
                dialog.set_response_appearance("restore", adw::ResponseAppearance::Suggested);
                let connection_for_restore = connection.clone();
                let queue_for_restore = queue.clone();
                dialog.connect_response(Some("restore"), move |_, _| {
                    for excluded in &blocked {
                        if let Err(error) = db::restore_excluded_folder(&connection_for_restore.borrow(), excluded) {
                            eprintln!("Could not restore excluded folder {excluded}: {error}");
                            return;
                        }
                    }
                    queue_for_restore(root.clone());
                });
                dialog.present(Some(&parent));
            })
        };
        let parent_for_network=parent_for_network.clone();
        crate::network_picker::open(
            parent_for_network.upcast_ref::<gtk::Window>(),selected);
    })));

    let scan_job_for_refresh = scan_job.clone();
    let refresh_prepare_sender_for_click = refresh_prepare_sender.clone();
    let recovery_requested_for_refresh = thumbnail_recovery_requested.clone();
    let operation_progress_for_refresh_click = operation_progress.clone();

    refresh.connect_clicked(move |button| {
        let Some(generation) = scan_job_for_refresh
            .borrow_mut()
            .begin_refresh(PhotoScanRequestReason::ManualLibraryRefresh)
        else {
            return;
        };
        button.set_sensitive(false);
        // Do not request a full post-refresh thumbnail recovery pass here.
        // Refresh scans already create thumbnails for changed items; a recovery
        // pass over the entire 66k-photo library immediately after repeated
        // refreshes can monopolize the app. Startup/mount recovery remains.
        recovery_requested_for_refresh.set(false);
        let activity = operation_progress_for_refresh_click.activity();
        activity.set_preparing(true);
        activity.set_preparing_status("Refreshing library…");
        activity.set_preparing_stoppable(true);

        let sender = refresh_prepare_sender_for_click.clone();
        let database = db::active_database_path();
        std::thread::spawn(move || {
            
            let roots = database
                .and_then(|database| db::open_existing(&database))
                .and_then(|connection| db::imported_root_paths(&connection))
                .map_err(|error| error.to_string());
            
            let _ = sender.send(RefreshPrepareEvent::LibraryReady {
                generation,
                roots,
            });
        });
    });

    // The scan timer: the reducer (scan_view) behind its GTK adapter.
    scan_view_widgets::install(scan_view_widgets::ScanTimerParts {
        context: action_context.clone(),
        gallery: gallery.clone(),
        sidebar: sidebar_for_events,
        scan_job: scan_job.clone(),
        scan_receiver,
        refresh_prepare_receiver,
        start_next_scan: start_next_scan.clone(),
        cancel_scan_job: cancel_scan_job.clone(),
        start_thumbnail_recovery,
        availability_refresh: availability_refresh.clone(),
        rebuild_folder_watches: rebuild_folder_watches.clone(),
        thumbnail_recovery_deferred,
        watch_trace,
    });

    // What the window saves when it leaves a library: on close and before a
    // library switch (session_state::LeaveSnapshot).
    let leave_snapshot: Rc<dyn Fn() -> LeaveSnapshot> = {
        let connection = connection.clone();
        let filter = filter.clone();
        let gallery = gallery.clone();
        let albums_home = albums_home.clone();
        let main_split = main_split.clone();
        let window = window.clone();
        Rc::new(move || {
            let view = filter.get();
            let viewport = if view == sidebar::SidebarFilter::Albums {
                Viewport::Albums {
                    scroll: albums_home.vadjustment().value(),
                }
            } else {
                Viewport::Gallery {
                    scroll: gallery.scroll_position(),
                    anchor: gallery.viewport_center_photo().map(|photo| photo.id()),
                }
            };
            // A compact rail uses a different width. Leaving in compact mode
            // must not overwrite the normal sidebar's saved fraction.
            let mode = SidebarMode::from_setting(
                db::setting(&connection.borrow(), SIDEBAR_MODE_SETTING_KEY)
                    .ok()
                    .flatten()
                    .as_deref(),
            );
            LeaveSnapshot {
                view,
                viewport,
                window: WindowSize {
                    width: window.width(),
                    height: window.height(),
                    maximized: window.is_maximized(),
                },
                sidebar_fraction: mode
                    .is_normal()
                    .then(|| main_split.sidebar_width_fraction()),
            }
        })
    };

    switch_library_slot.replace(Some({
        let leave_snapshot = leave_snapshot.clone();
        let exit_date_browser = discard_date_browser.clone();
        let date_browser_button = date_browser_button.clone();
        let toolbar_destination_for_switch = toolbar_destination_slot.clone();
        let nav_fade_cancel = nav_fade_cancel.clone();
        let connection = connection.clone();
        let scan_job = scan_job.clone();
        let lightbox = lightbox.clone();
        let compare_for_switch = compare.clone();
        let info = info.clone();
        let folder_cache = folder_cache.clone();
        let gallery = gallery.clone();
        let sidebar_slot = sidebar_for_unavailable.clone();
        let on_unavailable = availability_refresh.clone();
        let album_list = album_list.clone();
        let filter = filter.clone();
        let search_text = search_text.clone();
        let search_entry = search_entry_slot.clone();
        let sort = sort.clone();
        let group_mode = group_mode.clone();
        let last_activated_photo_id = last_activated_photo_id.clone();
        let main_stack = main_stack.clone();
        let library_home = library_home;
        let rebuild_folder_watches = rebuild_folder_watches.clone();
        let theme_engine = theme_engine.clone();
        let window = window.clone();
        let refresh_status_spinner = refresh_status_spinner.clone();
        let settings_window = settings_window_for_switch.clone();
        let metadata_panel_for_switch = Rc::downgrade(&metadata_panel);
        let start_next_scan = start_next_scan.clone();
        let albums_home = albums_home.clone();
        let gallery_surface: gtk::Widget = gallery_scroll_stack.clone().upcast();
        Rc::new(move |id: &str| -> Result<(), String> {
            let switch_started = Instant::now();
            let target = db::known_libraries()
                .map_err(|error| format!("{error:#}"))?
                .into_iter()
                .find(|library| library.id == id)
                .ok_or_else(|| "Library is no longer registered".to_owned())?;
            if !target.path.is_file() {
                return Err(format!(
                    "Library '{}' was not found at {}",
                    target.name,
                    target.path.display()
                ));
            }
            // The outgoing library keeps its view and viewport, as on close.
            if let Err(error) = record_session(
                &*connection.borrow(),
                SessionChange::Leave(leave_snapshot()),
            ) {
                eprintln!("Could not save the session before switching library: {error}");
            }

            let stopped = scan_job.borrow_mut().leave_library();
            local_import::pause_network_imports(&connection.borrow(), &stopped);
            nav_fade_cancel();
            invalidate_pending_grid_navigation();
            gallery.cancel_folder_destination_hold();
            invalidate_availability_refreshes();
            refresh_status_spinner.activity().set_preparing(false);
            refresh_status_spinner.activity().set_preparing_stoppable(false);
            lightbox.close();
            compare_for_switch.end();

            let (library, new_connection) = db::select_library(id)
                .map_err(|error| format!("{error:#}"))?;
            operation_progress.show_library(&new_connection);
            crate::edit::overlay_store::copy_library_overlays_in_background(library.path.clone());
            crate::startup_trace::mark("switch_database_open", Some(switch_started));
            // Clears the session-only filters (rating, metadata) as startup does.
            let new_settings = library_settings::LibrarySettings::open(&new_connection)?;
            // The new library's roots replace the old ones; answers still
            // coming for the old library are dropped.
            open_library_roots(&new_connection);
            let folders = db::folders(&new_connection).map_err(|error| error.to_string())?;
            let switch_roots_version = crate::source::roots().version();
            let counts = db::sidebar_counts(&new_connection).unwrap_or_default();
            let new_session = SessionState::load(&new_connection);
            let new_filter = if counts.photos == 0 {
                sidebar::SidebarFilter::Library
            } else {
                new_session.view(SessionEntry::LibrarySwitch, &folders, &albums)
            };
            let new_sort = saved_sort(&new_connection, new_filter);
            let new_group = new_settings.group_mode;
            let switch_photos_started = Instant::now();
            // The new library opens unfiltered by rating (opening reset the
            // setting), so its list must not use a stale saved one.
            let switch_scope = db::BrowseScope {
                rating: RatingFilter::All,
                ..browse_scope(&new_connection, new_filter, "")
            };
            // The grid refresh's pipeline (Albums and Library list nothing).
            let switch_list = photo_list(
                &new_connection,
                &PhotoListRequest {
                    filter: new_filter,
                    scope: switch_scope,
                    sort: new_sort,
                    favorites_only: false,
                },
            )
            .unwrap_or_default();
            crate::startup_trace::mark("switch_photo_query", Some(switch_photos_started));

            exit_date_browser();
            // No refresh started for the old library may land on the new one.
            invalidate_pending_grid_navigation();
            connection.replace(new_connection);
            settings_window.menu_controls.reload(&connection.borrow());
            folder_cache.replace(folders.clone());
            crate::source::replace_folder_availability(db::folder_reachability(&folders));
            availability_view_shown(switch_roots_version);
            info.clear_photo();
            filter.set(new_filter);
            date_browser_button.set_visible(new_filter == sidebar::SidebarFilter::All);
            date_browser_button.set_sensitive(true);
            restore_section_layout(&connection.borrow(), &gallery, &info, new_filter);
            sort.set(new_sort);
            group_mode.set(new_group);
            last_activated_photo_id.set(new_session.activated_photo);
            search_text.replace(String::new());
            if let Some(entry) = search_entry.borrow().as_ref() {
                entry.set_text("");
            }
            // Bring the session's rating picker back to Clear too (it only
            // fires when another choice was active).
            if let Some(panel) = metadata_panel_for_switch.upgrade() {
                panel.clear_rating_filter();
                panel.library_opened();
            }
            if let Some(sync) = toolbar_destination_for_switch.borrow().as_ref() {
                sync();
            }
            let display_mode = sidebar::FolderDisplayMode::from_setting(
                db::setting(&connection.borrow(), sidebar::FOLDER_DISPLAY_MODE_SETTING_KEY)
                    .ok()
                    .flatten()
                    .as_deref(),
            );
            gallery.set_folder_catalog(&folders, &folder_stream_order(&folders, display_mode));
            crate::settings::CornerStyle::saved(&connection.borrow()).apply(&window);
            library_settings::apply_to_gallery(&gallery, &new_settings);
            match new_settings.thumbnails.grid_size {
                Some(width) => {
                    gallery.request_slider_zoom(width);
                    zoom_slider.show_thumbnail_width(width);
                }
                // No size of its own: the session default, as at startup,
                // never the size of the library before.
                None => {
                    gallery.adopt_default_zoom(DEFAULT_GRID_THUMBNAIL_SIZE);
                    zoom_slider.show_thumbnail_width(gallery.current_zoom_width());
                }
            }
            apply_gallery_grouping(&gallery, new_filter, new_sort, new_group, true);
            show_photo_list_now(&gallery, switch_list);
            if let Some(sidebar) = sidebar_slot.borrow().as_ref() {
                sidebar::refresh(sidebar, &folders, counts, on_unavailable.clone());
                sidebar::set_library_name(sidebar, Some(&library.name));
                sidebar::set_active_filter(sidebar, new_filter);
                sidebar::apply_visibility(
                    sidebar,
                    sidebar::SidebarVisibility::from_connection(&connection.borrow()),
                );
                sidebar::set_section_heights(sidebar, new_session.section_heights);
                sidebar::set_sections_open(sidebar, new_session.sections_open);
            }
            // After the connection swap and the rating reset: nothing counted
            // for the old library lands; the sidebar's album rows and the
            // home are counted for the new one.
            album_list.changed(AlbumChange::LibraryOpened);
            library_home.reload(library.path.clone());
            main_stack.set_visible_child_name(if new_filter == sidebar::SidebarFilter::Library {
                "library"
            } else if new_filter == sidebar::SidebarFilter::Albums {
                "albums"
            } else {
                "photos"
            });
            theme_engine.reload_from_connection();
            rebuild_folder_watches();
            window.set_title(Some(&format!("PIC — {}", library.name)));
            settings_window.reset();
            #[cfg(target_os="linux")]
            {
                let roots=db::resumable_network_imports(&connection.borrow()).map_err(|error|error.to_string())?;
                for root in roots {scan_job.borrow_mut().queue_import(root);}
                start_next_scan();
            }
            // Come back to where this library was left, as startup does, once
            // its gallery is built; any navigation before then wins.
            let saved = SavedViewport {
                filter: new_filter,
                activated_photo: new_session.activated_photo,
                anchor_photo: new_session.view_anchor,
                gallery_scroll: new_session.gallery_scroll,
                albums_scroll: new_session.albums_scroll,
            };
            let generation = REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed);
            let gallery_for_restore = gallery.clone();
            let albums_home = albums_home.clone();
            when_gallery_built(
                gallery.clone(),
                gallery_surface.clone(),
                Rc::new(move || {
                    REFRESH_GENERATION.load(std::sync::atomic::Ordering::Relaxed) == generation
                }),
                Rc::new(move || {
                    restore_saved_viewport(&gallery_for_restore, &albums_home, saved);
                    crate::startup_trace::mark("switch_viewport_restored", Some(switch_started));
                }),
            );
            crate::startup_trace::mark("switch_complete", Some(switch_started));
            Ok(())
        })
    }));
    #[cfg(test)]
    unsafe {
        window.set_data(
            library_settings::SWITCH_PROBE,
            library_settings::SwitchProbe {
                switch: switch_library_slot
                    .borrow()
                    .clone()
                    .expect("library switch installed"),
                gallery: gallery.clone(),
                group_mode: group_mode.clone(),
            },
        );
    }

    // Persist the browsing destination and its viewport only after the user
    // confirms Exit. Destination changes are also written immediately in
    // layout.rs, so an abnormal process termination still restores the most
    // important part of the session.
    install_close_confirmation(&window, {
        let connection = connection.clone();
        let scan_job = scan_job.clone();
        Rc::new(move || {
            scan_job.borrow().interrupt();
            if let Err(error) = record_session(
                &*connection.borrow(),
                SessionChange::Leave(leave_snapshot()),
            ) {
                eprintln!("Could not save the session: {error}");
            }
        })
    });

    crate::startup_trace::mark("window_build_done", Some(build_started));
    window
}

// Renderer updates should only move focus that already belongs to the gallery.
fn gallery_owns_focus(container: &impl IsA<gtk::Widget>) -> bool {
    let container = container.as_ref();
    container.root().and_then(|root| root.focus()).is_some_and(|focus| {
        focus == *container || focus.is_ancestor(container)
    })
}

/// Give up the search field's focus, if it has it: to `viewer` when that is
/// open (its zoom keys need focus), else to no widget, where the window's own
/// keys and type-to-search still work and nothing scrolls.
fn leave_search_field(search: &gtk::SearchEntry, viewer: Option<&gtk::Overlay>) {
    let Some(root) = search.root() else {
        return;
    };
    let focused = gtk::prelude::RootExt::focus(&root).is_some_and(|focus| {
        focus == *search.upcast_ref::<gtk::Widget>() || focus.is_ancestor(search)
    });
    if !focused {
        return;
    }
    match viewer {
        Some(viewer) => {
            viewer.grab_focus();
        }
        None => gtk::prelude::RootExt::set_focus(&root, None::<&gtk::Widget>),
    }
}

fn transfer_gallery_focus(had_gallery_focus: bool, target: &impl IsA<gtk::Widget>) {
    if had_gallery_focus {
        target.grab_focus();
    }
}

#[cfg(test)]
mod gallery_search_focus_tests {
    use super::*;

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn gallery_updates_preserve_search_focus() {
        gtk::init().expect("GTK display");
        let window = gtk::Window::new();
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let search = gtk::SearchEntry::new();
        let gallery = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let photo = gtk::Button::with_label("Photo");
        let next_photo = gtk::Button::with_label("Next photo");
        gallery.append(&photo);
        gallery.append(&next_photo);
        layout.append(&search);
        layout.append(&gallery);
        window.set_child(Some(&layout));
        window.present();
        search.grab_focus();
        for query in ["f", "fo", "folder"] {
            search.set_text(query);
            transfer_gallery_focus(gallery_owns_focus(&gallery), &photo);
            let focus = gtk::prelude::RootExt::focus(&window).expect("focused widget");
            assert!(focus == search.clone().upcast::<gtk::Widget>() || focus.is_ancestor(&search),
                "gallery update stole focus while typing {query}");
            assert_eq!(search.text(), query);
        }
        photo.grab_focus();
        transfer_gallery_focus(gallery_owns_focus(&gallery), &next_photo);
        assert!(gallery_owns_focus(&next_photo));
        window.close();
    }
}
