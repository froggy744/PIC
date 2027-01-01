fn install_bookshelf_background_css(scrolled: &gtk::ScrolledWindow) {
    if scrolled.has_css_class("albums-background-css-loaded") {
        return;
    }
    let background = gtk::CssProvider::new();
    let background_rules = bookshelf_background_rules(&crate::css::resolve_runtime_dir(Path::new(
        BOOKSHELF_THEME_DIRECTORY,
    )));
    background.load_from_string(&background_rules);
    gtk::style_context_add_provider_for_display(
        &scrolled.display(),
        &background,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
    );
    scrolled.add_css_class("albums-background-css-loaded");
}

#[cfg(test)]
pub fn build(
    albums: &[Album],
    connection: Rc<RefCell<Connection>>,
    thumbnail_width: i32,
    on_album: Rc<dyn Fn(i64)>,
    on_appearance_changed: Rc<dyn Fn()>,
    open_theme_settings: Rc<dyn Fn()>,
) -> gtk::ScrolledWindow {
    build_inner(albums, connection, thumbnail_width, on_album,
        on_appearance_changed, open_theme_settings, false)
}

pub fn build_deferred(
    connection: Rc<RefCell<Connection>>,
    thumbnail_width: i32,
    on_album: Rc<dyn Fn(i64)>,
    on_appearance_changed: Rc<dyn Fn()>,
    open_theme_settings: Rc<dyn Fn()>,
) -> gtk::ScrolledWindow {
    build_inner(&[], connection, thumbnail_width, on_album,
        on_appearance_changed, open_theme_settings, true)
}

fn build_inner(
    albums: &[Album],
    connection: Rc<RefCell<Connection>>,
    thumbnail_width: i32,
    on_album: Rc<dyn Fn(i64)>,
    on_appearance_changed: Rc<dyn Fn()>,
    open_theme_settings: Rc<dyn Fn()>,
    defer_initial: bool,
) -> gtk::ScrolledWindow {
    let album_started = std::time::Instant::now();
    crate::startup_trace::mark("albums_build_enter", None);
    let scrolled = gtk::ScrolledWindow::new();
    scrolled.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scrolled.set_hexpand(true);
    scrolled.set_vexpand(true);

    if !defer_initial {
        install_bookshelf_background_css(&scrolled);
    }
    crate::startup_trace::mark("albums_background_rules_done", Some(album_started));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content.add_css_class("albums-index-content");
    // Keep page controls inset while allowing bookshelf art to span the album
    // index edge to edge.
    content.set_margin_start(0);
    content.set_margin_end(0);
    content.set_margin_top(BOOKSHELF_TOP_INSET);
    content.set_margin_bottom(32);

    let style = gtk::CssProvider::new();
    style.load_from_string(crate::css::ALBUMS);
    gtk::style_context_add_provider_for_display(
        &scrolled.display(),
        &style,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
    );

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.set_margin_start(32);
    header.set_margin_end(32);
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    heading.set_hexpand(true);

    let title = gtk::Label::new(Some("Albums"));
    title.set_xalign(0.0);
    title.add_css_class("albums-index-title");
    heading.append(&title);

    let count = gtk::Label::new(None);
    count.set_xalign(0.0);
    count.add_css_class("dim-label");
    count.add_css_class("albums-home-count");
    heading.append(&count);
    header.append(&heading);

    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let kind = gtk::DropDown::from_strings(&["All types", "Albums", "Smart Albums"]);
    kind.add_css_class("albums-type");
    kind.set_tooltip_text(Some("Album type"));
    kind.set_selected(index_setting(&connection.borrow(), ALBUM_TYPE_KEY, 0, 2));
    let kind_label = gtk::Label::new(Some("Type"));
    kind_label.set_mnemonic_widget(Some(&kind));
    controls.append(&kind_label);
    controls.append(&kind);
    let layout = gtk::DropDown::from_strings(&["Grid", "Bookshelf", "Cover Flow"]);
    layout.add_css_class("albums-layout");
    layout.set_tooltip_text(Some("Album layout"));
    layout.set_selected(settings::album_layout(&connection.borrow()).index());
    let layout_label = gtk::Label::new(Some("Layout"));
    layout_label.set_mnemonic_widget(Some(&layout));
    controls.append(&layout_label);
    controls.append(&layout);
    let sort =
        gtk::DropDown::from_strings(&["Name A–Z", "Name Z–A", "Newest first", "Most photos"]);
    sort.add_css_class("albums-sort");
    sort.set_tooltip_text(Some("Sort albums"));
    sort.set_selected(index_setting(&connection.borrow(), ALBUM_SORT_KEY, 0, 3));
    let sort_label = gtk::Label::new(Some("Sort"));
    sort_label.set_mnemonic_widget(Some(&sort));
    controls.append(&sort_label);
    controls.append(&sort);
    let size = gtk::DropDown::from_strings(&["Compact", "Comfortable", "Large"]);
    size.add_css_class("albums-size");
    size.set_tooltip_text(Some("Album cover size"));
    size.set_selected(index_setting(&connection.borrow(), ALBUM_SIZE_KEY, 1, 2));
    let size_label = gtk::Label::new(Some("Cover size"));
    size_label.add_css_class("albums-size-label");
    size_label.set_mnemonic_widget(Some(&size));
    controls.append(&size_label);
    controls.append(&size);
    header.append(&controls);

    let delete_several = gtk::Button::with_label("Delete Albums…");
    delete_several.add_css_class("albums-delete-several");
    delete_several.set_tooltip_text(Some("Select albums to delete"));
    header.append(&delete_several);
    let create = gtk::Button::with_label("New Album");
    create.add_css_class("suggested-action");
    create.add_css_class("albums-create");
    header.append(&create);
    content.append(&header);
    let notice = gtk::Label::new(Some(
        "Cover Flow needs OpenGL 3.2, which this computer does not offer. Your albums are shown as a grid.",
    ));
    notice.set_xalign(0.0);
    notice.set_wrap(true);
    notice.set_margin_start(32);
    notice.set_margin_end(32);
    notice.set_visible(false);
    notice.add_css_class("dim-label");
    notice.add_css_class("albums-coverflow-notice");
    content.append(&notice);

    let cards = gtk::FlowBox::new();
    cards.set_selection_mode(gtk::SelectionMode::None);
    cards.set_min_children_per_line(1);
    cards.set_max_children_per_line(6);
    cards.set_row_spacing(20);
    cards.set_column_spacing(20);
    cards.set_homogeneous(false);
    cards.set_hexpand(true);
    cards.set_vexpand(false);
    cards.set_valign(gtk::Align::Start);
    cards.set_margin_start(32);
    cards.set_margin_end(32);
    cards.add_css_class("albums-home-grid");

    let bookshelf_scene = gtk::Overlay::new();
    bookshelf_scene.set_hexpand(true);
    bookshelf_scene.set_vexpand(false);
    bookshelf_scene.set_valign(gtk::Align::Start);
    bookshelf_scene.set_visible(false);
    bookshelf_scene.add_css_class("albums-bookshelf-scene");
    let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
    backdrop.set_hexpand(true);
    backdrop.set_vexpand(true);
    backdrop.set_can_target(false);
    bookshelf_scene.set_child(Some(&backdrop));
    let bookshelf_layout = gtk::Fixed::new();
    bookshelf_layout.set_hexpand(true);
    bookshelf_layout.set_vexpand(true);
    bookshelf_layout.set_overflow(gtk::Overflow::Visible);
    bookshelf_scene.add_overlay(&bookshelf_layout);
    bookshelf_scene.set_measure_overlay(&bookshelf_layout, false);

    let coverflow = gtk::Box::new(gtk::Orientation::Vertical, 0);
    coverflow.add_css_class("albums-coverflow-host");
    coverflow.set_hexpand(true);
    coverflow.set_vexpand(true);
    coverflow.set_visible(false);

    let bookshelf_runtime = BookshelfRuntime {
        scene: bookshelf_scene.clone(),
        layout: bookshelf_layout,
        items: Rc::new(RefCell::new(Vec::new())),
        motion: Rc::new(RefCell::new(None)),
        coverflow: coverflow.clone(),
        focused_album_id: Rc::new(Cell::new(None)),
        focused_index: Rc::new(Cell::new(0)),
        last_width: Rc::new(Cell::new(0)),
        cover_preset: Rc::new(Cell::new(BookshelfCoverPreset::Standard)),
        requested_size: Rc::new(Cell::new(1)),
        selected_theme: Rc::new(RefCell::new(None)),
        standard_width: Rc::new(Cell::new(0)),
        last_standard_width: Rc::new(Cell::new(0)),
        shown_albums: Rc::new(RefCell::new(Vec::new())),
        covers: Rc::default(),
    };
    unsafe {
        scrolled.set_data(BOOKSHELF_RUNTIME_KEY, bookshelf_runtime.clone());
    }

    content.append(&cards);
    content.append(&bookshelf_scene);
    content.append(&coverflow);
    scrolled.set_child(Some(&content));
    {
        let weak_view = scrolled.downgrade();
        let connection = connection.clone();
        let on_album = on_album.clone();
        let changed = on_appearance_changed.clone();
        let shown = bookshelf_runtime.shown_albums.clone();
        layout.connect_selected_notify(move |choice| {
            let chosen = settings::AlbumLayout::from_index(choice.selected());
            if settings::album_layout(&connection.borrow()) != chosen {
                if let Err(error) = settings::set_album_layout(&connection.borrow(), chosen) {
                    eprintln!("Could not save album layout: {error}");
                    return;
                }
            }
            if let Some(view) = weak_view.upgrade() {
                let albums = shown.borrow().clone();
                refresh(&view, &albums, connection.clone(), thumbnail_width,
                    on_album.clone(), changed.clone());
            }
        });
    }
    for (control, key) in [(kind, ALBUM_TYPE_KEY), (sort, ALBUM_SORT_KEY), (size, ALBUM_SIZE_KEY)] {
        let weak_view = scrolled.downgrade();
        let connection = connection.clone();
        let on_album = on_album.clone();
        let changed = on_appearance_changed.clone();
        let shown = bookshelf_runtime.shown_albums.clone();
        control.connect_selected_notify(move |control| {
            if let Err(error) =
                db::set_setting(&connection.borrow(), key, &control.selected().to_string())
            {
                eprintln!("Could not save album presentation: {error}");
                return;
            }
            if let Some(view) = weak_view.upgrade() {
                let albums = shown.borrow().clone();
                refresh(
                    &view,
                    &albums,
                    connection.clone(),
                    thumbnail_width,
                    on_album.clone(),
                    changed.clone(),
                );
            }
        });
    }
    if !defer_initial {
        refresh_presentation(&scrolled, &connection.borrow());
        crate::startup_trace::mark("albums_presentation_done", Some(album_started));
        populate(
            &cards,
            &bookshelf_runtime,
            &count,
            albums,
            connection.clone(),
            thumbnail_width,
            on_album.clone(),
            on_appearance_changed.clone(),
        );
    }
    crate::startup_trace::mark("albums_populate_done", Some(album_started));

    let runtime_for_resize = bookshelf_runtime.clone();
    let bookshelf_viewport = scrolled.clone();
    let standard_cards = cards.clone();
    crate::frame_watch::watch(&scrolled, move |_, _| {
        let preferred = runtime_for_resize.standard_width.get();
        if preferred > 0 && standard_cards.width() > 0 {
            let width = standard_cards.width();
            if width != runtime_for_resize.last_standard_width.get() {
                resize_standard_cards(&standard_cards, width, preferred);
                runtime_for_resize.last_standard_width.set(width);
            }
        }
        if runtime_for_resize.scene.is_visible() {
            if let Some(theme) = runtime_for_resize.selected_theme.borrow().clone() {
                let width = runtime_for_resize.scene.width();
                let available_height = bookshelf_available_height(
                    &bookshelf_viewport, &runtime_for_resize.scene,
                );
                reflow_bookshelf_layout(&runtime_for_resize, width, available_height, &theme);
                advance_bookshelf_motion(&runtime_for_resize);
            }
        }

        glib::ControlFlow::Continue
    });

    install_context_menu(
        &scrolled,
        connection,
        on_appearance_changed,
        open_theme_settings,
    );

    scrolled
}

pub fn connect_create_album(scrolled: &gtk::ScrolledWindow, create_album: Rc<dyn Fn()>) {
    if let Some(button) = find_descendant_with_css_class(scrolled.upcast_ref(), "albums-create")
        .and_then(|widget| widget.downcast::<gtk::Button>().ok())
    {
        button.connect_clicked(move |_| create_album());
    }
}

/// Delete Albums… in the header: `delete_albums` gets the button as the
/// dialog's parent.
pub fn connect_delete_albums(
    scrolled: &gtk::ScrolledWindow,
    delete_albums: Rc<dyn Fn(&gtk::Widget)>,
) {
    if let Some(button) =
        find_descendant_with_css_class(scrolled.upcast_ref(), "albums-delete-several")
            .and_then(|widget| widget.downcast::<gtk::Button>().ok())
    {
        button.connect_clicked(move |button| delete_albums(button.upcast_ref()));
    }
}

/// The overview's Type choice: 0 all types (the default), 1 manual albums,
/// 2 Smart Albums. Both kinds share one list, sort and presentation.
fn albums_of_type(albums: &[Album], kind: u32) -> Vec<Album> {
    albums
        .iter()
        .filter(|album| match kind {
            1 => !album.is_smart(),
            2 => album.is_smart(),
            _ => true,
        })
        .cloned()
        .collect()
}

fn index_setting(connection: &Connection, key: &str, default: u32, max: u32) -> u32 {
    db::setting(connection, key)
        .ok()
        .flatten()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|value| *value <= max)
        .unwrap_or(default)
}

fn resize_standard_cards(grid: &gtk::FlowBox, available: i32, preferred: i32) {
    let gap = if preferred == 180 { 8 } else { 24 };
    let columns = ((available + gap) / (preferred + gap)).max(1);
    let width = ((available - (columns - 1) * gap) / columns)
        .min(preferred + 24)
        .max(1);
    grid.set_max_children_per_line(columns as u32);
    let mut cards = Vec::new();
    collect_bookshelf_cards(grid.upcast_ref(), &mut cards);
    for card in cards {
        card.set_width_request(width);
        if let Some(content) = card.child() {
            content.set_width_request(width);
        }
        if let Some(cover) = find_descendant_with_css_class(card.upcast_ref(), "album-cover") {
            let picture = find_descendant_with_css_class(&cover, "thumbnail")
                .and_then(|widget| widget.downcast::<gtk::Picture>().ok());
            let height = if picture
                .as_ref()
                .is_some_and(|picture| picture.content_fit() == gtk::ContentFit::Contain)
            {
                plain_cover_height(width, picture.as_ref().and_then(picture_dimensions))
            } else {
                width * 2 / 3
            };
            cover.set_size_request(width, height);
        }
        // The overlay and FlowBox wrapper must shrink along with the cover.
        if let Some(tile) = card.parent() {
            tile.set_width_request(width);
            if let Some(slot) = tile.parent() {
                slot.set_width_request(width);
            }
        }
    }
}

fn album_frame_paths_for_layout(
    root: &Path,
    appearance: AlbumAppearance,
    layout: settings::AlbumLayout,
) -> Vec<PathBuf> {
    match layout {
        settings::AlbumLayout::Grid => album_frame_paths_for_appearance(root, appearance),
        // The Bookshelf context menu cycles these designs independently from
        // the shelf backgrounds.
        settings::AlbumLayout::Bookshelf => album_frame_paths_in(root),
        settings::AlbumLayout::CoverFlow => Vec::new(),
    }
}

fn bookshelf_frame_index(
    album: &Album,
    root: &Path,
    frames: &[PathBuf],
    cover_index: usize,
) -> Option<usize> {
    if let Some(selected) = album.cover_frame.as_deref() {
        if let Some(index) = frames
            .iter()
            .position(|path| frame_identifier(root, path).as_deref() == Some(selected))
        {
            return Some(index);
        }
    }

    automatic_frame_index(album, root, frames, cover_index)
}

/// Covers for the next [`refresh`] and the redraws after it. `None`: each card
/// picks its own, which is slow for large Smart Albums.
pub fn set_covers(scrolled: &gtk::ScrolledWindow, covers: Option<Rc<AlbumCovers>>) {
    if let Some(runtime) = unsafe { scrolled.data::<BookshelfRuntime>(BOOKSHELF_RUNTIME_KEY) } {
        unsafe { runtime.as_ref() }.covers.replace(covers);
    }
}

pub fn refresh(
    scrolled: &gtk::ScrolledWindow,
    albums: &[Album],
    connection: Rc<RefCell<Connection>>,
    thumbnail_width: i32,
    on_album: Rc<dyn Fn(i64)>,
    on_appearance_changed: Rc<dyn Fn()>,
) {
    install_bookshelf_background_css(scrolled);
    refresh_presentation(scrolled, &connection.borrow());
    // The ScrolledWindow may expose a GTK viewport around its content. Find
    // the existing widgets by their local CSS markers instead of assuming
    // that the content box is the direct child.
    let root = scrolled.clone().upcast::<gtk::Widget>();
    let Some(count) = find_descendant_with_css_class(&root, "albums-home-count")
        .and_then(|widget| widget.downcast::<gtk::Label>().ok())
    else {
        return;
    };
    let Some(cards) = find_descendant_with_css_class(&root, "albums-home-grid")
        .and_then(|widget| widget.downcast::<gtk::FlowBox>().ok())
    else {
        return;
    };
    let Some(runtime) = (unsafe { scrolled.data::<BookshelfRuntime>(BOOKSHELF_RUNTIME_KEY) })
        .map(|runtime| unsafe { runtime.as_ref() }.clone())
    else {
        return;
    };

    populate(
        &cards,
        &runtime,
        &count,
        albums,
        connection,
        thumbnail_width,
        on_album,
        on_appearance_changed,
    );
}

/// The layout to draw: the grid where this computer cannot draw Cover Flow.
/// The saved one stays saved and selected.
fn shown_album_layout(connection: &Connection) -> settings::AlbumLayout {
    match settings::album_layout(connection) {
        settings::AlbumLayout::CoverFlow if !crate::coverflow::is_supported() => {
            settings::AlbumLayout::Grid
        }
        saved => saved,
    }
}

pub fn refresh_presentation(scrolled: &gtk::ScrolledWindow, connection: &Connection) {
    let appearance = settings::album_appearance(connection);
    let saved = settings::album_layout(connection);
    let layout = shown_album_layout(connection);
    if let Some(notice) = find_descendant_with_css_class(scrolled.upcast_ref(), "albums-coverflow-notice") {
        notice.set_visible(layout != saved);
    }
    if layout == settings::AlbumLayout::CoverFlow {
        scrolled.add_css_class("albums-coverflow-active");
    } else {
        scrolled.remove_css_class("albums-coverflow-active");
    }
    if let Some(content) = find_descendant_with_css_class(scrolled.upcast_ref(), "albums-index-content") {
        content.set_margin_bottom(if layout == settings::AlbumLayout::CoverFlow { 0 } else { 32 });
    }
    if let Some(choice) = find_descendant_with_css_class(scrolled.upcast_ref(), "albums-layout")
        .and_then(|widget| widget.downcast::<gtk::DropDown>().ok()) {
        if choice.selected() != saved.index() { choice.set_selected(saved.index()); }
    }
    for class in ["albums-size", "albums-size-label"] {
        if let Some(widget) = find_descendant_with_css_class(scrolled.upcast_ref(), class) {
            widget.set_visible((layout == settings::AlbumLayout::Grid && !appearance.covers_enabled)
                || layout == settings::AlbumLayout::Bookshelf);
        }
    }
    remove_bookshelf_background_classes(scrolled.upcast_ref());
    if let Some(cards) = find_descendant_with_css_class(scrolled.upcast_ref(), "albums-home-grid") {
        remove_bookshelf_background_classes(&cards);
    }

    let has_theme = layout == settings::AlbumLayout::Bookshelf
        && bookshelf_background_count() > 0;
    if has_theme {
        scrolled.add_css_class("albums-bookshelf");
    } else {
        scrolled.remove_css_class("albums-bookshelf");
    }
    if let Some(content) = find_descendant_with_css_class(scrolled.upcast_ref(), "albums-index-content") {
        content.set_margin_bottom(if has_theme { 0 } else { 32 });
    }
    // Row artwork belongs to the scene, whose minimum height fills the
    // viewport and whose tiles move with the scroll content. Legacy page
    // artwork retains its original scrolled-window treatment.
    if let Some(scene) = find_descendant_with_css_class(scrolled.upcast_ref(), "albums-bookshelf-scene") {
        remove_bookshelf_background_classes(&scene);
        if has_theme {
            if let Some(background_class) = bookshelf_background_css_class(connection) {
                if bookshelf_theme(connection).is_some_and(|theme| theme.kind == BookshelfThemeKind::Row) {
                    scene.add_css_class(&background_class);
                } else {
                    scrolled.add_css_class(&background_class);
                }
            }
        }
    }
}

fn remove_bookshelf_background_classes(widget: &gtk::Widget) {
    for class_name in widget
        .css_classes()
        .into_iter()
        .filter(|name|
            name.starts_with("albums-bookshelf-")
                // Keep the scene marker while swapping numbered theme classes.
                && name != "albums-bookshelf-scene"
        )
    {
        widget.remove_css_class(&class_name);
    }
}

fn find_descendant_with_css_class(root: &gtk::Widget, class_name: &str) -> Option<gtk::Widget> {
    if root.has_css_class(class_name) {
        return Some(root.clone());
    }

    let mut child = root.first_child();
    while let Some(candidate) = child {
        let next = candidate.next_sibling();
        if let Some(found) = find_descendant_with_css_class(&candidate, class_name) {
            return Some(found);
        }
        child = next;
    }

    None
}

fn populate(
    cards: &gtk::FlowBox,
    bookshelf_runtime: &BookshelfRuntime,
    count: &gtk::Label,
    albums: &[Album],
    connection: Rc<RefCell<Connection>>,
    thumbnail_width: i32,
    on_album: Rc<dyn Fn(i64)>,
    on_appearance_changed: Rc<dyn Fn()>,
) {
    let populate_started = std::time::Instant::now();
    crate::startup_trace::mark("albums_populate_enter", None);
    while let Some(child) = cards.first_child() {
        cards.remove(&child);
    }
    clear_bookshelf_layout(bookshelf_runtime);
    bookshelf_runtime.selected_theme.replace(None);
    bookshelf_runtime.shown_albums.replace(albums.to_vec());

    let any_albums = !albums.is_empty();
    let kind = index_setting(&connection.borrow(), ALBUM_TYPE_KEY, 0, 2);
    let albums = albums_of_type(albums, kind);
    let albums = albums.as_slice();
    count.set_text(&format!(
        "{} album{}",
        albums.len(),
        if albums.len() == 1 { "" } else { "s" }
    ));



    let appearance = settings::album_appearance(&connection.borrow());
    let layout = shown_album_layout(&connection.borrow());
    let bookshelf_cover_index = if layout == settings::AlbumLayout::Bookshelf {
        settings::bookshelf_cover_index(&connection.borrow())
    } else {
        0
    };
    let fit_whole_photo = settings::saved_bool(
        &connection.borrow(),
        crate::db::THUMBNAIL_FIT_WHOLE_PHOTO_SETTING_KEY,
    )
    .unwrap_or(false);
    let bookshelf_theme = bookshelf_theme(&connection.borrow());
    let row_theme = bookshelf_theme
        .as_ref()
        .filter(|theme| {
            layout == settings::AlbumLayout::Bookshelf && theme.kind == BookshelfThemeKind::Row
        })
        .cloned();
    let responsive_bookshelf = layout == settings::AlbumLayout::Bookshelf && row_theme.is_some();
    let standard = layout == settings::AlbumLayout::Grid && !appearance.covers_enabled;
    let size_index = index_setting(&connection.borrow(), ALBUM_SIZE_KEY, 1, 2);
    bookshelf_runtime.requested_size.set(size_index);
    let preferred_width = [180, 240, 280][size_index as usize];
    bookshelf_runtime
        .standard_width
        .set(if standard { preferred_width } else { 0 });
    bookshelf_runtime.last_standard_width.set(0);
    cards.set_homogeneous(standard);
    cards.set_max_children_per_line(if standard { 20 } else { 6 });
    if standard {
        cards.add_css_class("albums-standard");
    } else {
        cards.remove_css_class("albums-standard");
    }
    let mut albums = albums.to_vec();
    let sort = index_setting(&connection.borrow(), ALBUM_SORT_KEY, 0, 3);
    albums.sort_by(|a, b| {
        let names = || {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.id.cmp(&b.id))
        };
        match sort {
            1 => names().reverse(),
            2 => b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)),
            3 => b.photo_count.cmp(&a.photo_count).then_with(names),
            _ => names(),
        }
    });

    cards.set_visible(layout == settings::AlbumLayout::Grid
        || (layout == settings::AlbumLayout::Bookshelf && row_theme.is_none()));
    cards.set_vexpand(false);
    cards.set_valign(gtk::Align::Start);
    bookshelf_runtime.scene.set_visible(responsive_bookshelf);
    bookshelf_runtime.coverflow.set_visible(layout == settings::AlbumLayout::CoverFlow);
    bookshelf_runtime.selected_theme.replace(row_theme.clone());

    let cover_root = crate::css::resolve_runtime_dir(Path::new(ALBUM_COVER_THEME_DIRECTORY));
    let frame_paths = album_frame_paths_for_layout(&cover_root, appearance, layout);
    let frames: Vec<FrameAsset> = frame_paths
        .iter()
        .cloned()
            .filter_map(|path| {
                gtk::gdk::Texture::from_filename(&path).ok().map(|texture| {
                    let opening = frame_photo_opening(&path);
                    FrameAsset {
                        path,
                        texture,
                        opening,
                    }
                })
            })
            .collect();
    crate::startup_trace::mark("albums_frames_loaded", Some(populate_started));
    let framed = !frames.is_empty();
    if layout == settings::AlbumLayout::CoverFlow {
        clear_box(&bookshelf_runtime.coverflow);
        let focus = restored_album_focus(&albums,
            bookshelf_runtime.focused_album_id.get(), bookshelf_runtime.focused_index.get());
        let flow = build_album_coverflow(&albums, bookshelf_runtime.covers.borrow().clone(), connection.clone(),
            fit_whole_photo, focus, bookshelf_runtime.focused_album_id.clone(),
            bookshelf_runtime.focused_index.clone(), on_album);
        bookshelf_runtime.coverflow.append(&flow);
        return;
    }
    cards.set_row_spacing(if standard {
        32
    } else if framed {
        28
    } else {
        20
    });
    cards.set_column_spacing(if standard {
        if preferred_width == 180 {
            8
        } else {
            24
        }
    } else if framed {
        24
    } else {
        20
    });

    if albums.is_empty() {
        let empty = gtk::Label::new(Some(match (any_albums, kind) {
            (true, 2) => "No Smart Albums yet\nChoose New Album, then Smart Album, to collect photos by their details.",
            (true, _) => "No albums yet\nChoose New Album to organise your photos into a collection.",
            (false, _) => "Your albums start here\nChoose New Album to organise your photos into a collection.",
        }));
        empty.set_xalign(0.0);
        empty.add_css_class("dim-label");
        if row_theme.is_some() {
            bookshelf_runtime.layout.put(&empty, 24.0, 24.0);
        } else {
            insert_child(cards, &empty, None, None);
        }
        return;
    }

    let thumbnail_width = if standard {
        preferred_width
    } else if framed {
        thumbnail_width.clamp(220, 300)
    } else {
        thumbnail_width
    };
    let frame_height = (thumbnail_width as f64 * 500.0 / 805.0).round() as i32;
    let card_width = frames
        .iter()
        .map(|frame| {
            (frame_height as f64 * frame.texture.width() as f64 / frame.texture.height() as f64)
                .round() as i32
        })
        .max()
        .unwrap_or_else(|| cover_width(thumbnail_width));
    let frame_paths: Vec<_> = frames.iter().map(|frame| frame.path.clone()).collect();
    let mut bookshelf_cards = Vec::with_capacity(albums.len());
    let covers = bookshelf_runtime.covers.borrow().clone();

    for album in &albums {
        let selected_frame = if layout == settings::AlbumLayout::Bookshelf {
            bookshelf_frame_index(album, &cover_root, &frame_paths, bookshelf_cover_index)
        } else {
            selected_frame_index(album, &cover_root, &frame_paths, appearance.cover_index)
        };
        let frame = selected_frame
        .map(|index| &frames[index]);
        let card = album_card(
            album,
            covers.as_deref(),
            &connection.borrow(),
            thumbnail_width,
            on_album.clone(),
            frame,
            responsive_bookshelf,
            fit_whole_photo,
            connection.clone(),
            on_appearance_changed.clone(),
            layout == settings::AlbumLayout::Grid,
        );
        if framed {
            card.set_width_request(card_width);
        }

        if row_theme.is_some() {
            bookshelf_cards.push(card);
        } else if standard {
            if !fit_whole_photo {
                if let Some(cover) = find_descendant_with_css_class(card.upcast_ref(), "album-cover") {
                    cover.set_height_request(thumbnail_width * 2 / 3);
                }
            }
            let tile = gtk::Overlay::new();
            tile.set_child(Some(&card));
            insert_child(cards, &tile, Some(card_width), None);
        } else {
            insert_child(cards, &card, Some(card_width), None);
        }
    }

    if let Some(theme) = row_theme {
        install_bookshelf_cards(bookshelf_runtime, &bookshelf_cards, &theme);
        reflow_bookshelf_layout(bookshelf_runtime, bookshelf_runtime.scene.width(), 0, &theme);
    }
}

fn clear_box(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}
