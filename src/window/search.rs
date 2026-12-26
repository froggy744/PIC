fn connect_type_to_search(
    source: &impl IsA<gtk::Widget>,
    search: &gtk::SearchEntry,
    begin: Rc<dyn Fn() -> bool>,
) {
    // Bubble so normal text editors and existing shortcuts get first use of
    // the event. Only unhandled printable input starts a fresh search.
    let keyboard = gtk::EventControllerKey::new();
    keyboard.set_propagation_phase(gtk::PropagationPhase::Bubble);
    let search_weak = search.downgrade();
    keyboard.connect_key_pressed(move |controller, key, _, modifiers| {
        if modifiers.intersects(
            gtk::gdk::ModifierType::CONTROL_MASK
                | gtk::gdk::ModifierType::ALT_MASK
                | gtk::gdk::ModifierType::SUPER_MASK
                | gtk::gdk::ModifierType::META_MASK,
        ) {
            return glib::Propagation::Proceed;
        }
        let Some(character) = key
            .to_unicode()
            .filter(|c| !c.is_control() && !c.is_whitespace())
        else {
            return glib::Propagation::Proceed;
        };
        let Some(search) = search_weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let Some(root) = search.root() else {
            return glib::Propagation::Proceed;
        };
        let mut focus = root.focus();
        while let Some(widget) = focus {
            if widget.is::<gtk::Editable>()
                || widget.is::<gtk::TextView>()
                || widget.is::<gtk::Popover>()
                || widget.is::<adw::Dialog>()
            {
                return glib::Propagation::Proceed;
            }
            focus = widget.parent();
        }
        if !begin() || !search.grab_focus() {
            return glib::Propagation::Proceed;
        }
        search.set_text("");
        // Forward the original event to GtkText so GTK handles the keyboard
        // layout and inserts the first character exactly once.
        let handled = root
            .focus()
            .is_some_and(|target| controller.forward(&target));
        if !handled {
            search.set_text(&character.to_string());
            search.set_position(-1);
        }
        
        glib::Propagation::Stop
    });
    source.add_controller(keyboard);
}

fn folder_suggestion_popup(search: &gtk::SearchEntry) -> (gtk::Popover, gtk::ListBox) {
    let popover = gtk::Popover::new();
    popover.set_has_arrow(false);
    popover.set_position(gtk::PositionType::Bottom);
    // Autohide popovers are modal: they grab keyboard input from the entry.
    // Completion must let the user keep typing while matches are visible.
    popover.set_autohide(false);
    popover.set_can_focus(false);
    popover.set_parent(search);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    list.set_can_focus(false);
    list.add_css_class("navigation-sidebar");
    list.set_size_request(320, -1);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    scroll.set_max_content_height(300);
    scroll.set_child(Some(&list));
    popover.set_child(Some(&scroll));

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let popup_weak = popover.downgrade();
    let list_weak = list.downgrade();
    let scroll_weak = scroll.downgrade();
    let search_weak = search.downgrade();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let (Some(popup), Some(list), Some(scroll), Some(search)) = (
            popup_weak.upgrade(),
            list_weak.upgrade(),
            scroll_weak.upgrade(),
            search_weak.upgrade(),
        ) else {
            return glib::Propagation::Proceed;
        };
        if !popup.is_visible()
            || !list.is_sensitive()
            || modifiers.intersects(
                gtk::gdk::ModifierType::CONTROL_MASK
                    | gtk::gdk::ModifierType::ALT_MASK
                    | gtk::gdk::ModifierType::SUPER_MASK,
            )
        {
            return glib::Propagation::Proceed;
        }
        match key {
            gtk::gdk::Key::Down | gtk::gdk::Key::Up => {
                let last = list.last_child().and_downcast::<gtk::ListBoxRow>();
                let Some(last) = last else {
                    return glib::Propagation::Proceed;
                };
                let down = key == gtk::gdk::Key::Down;
                let index = list
                    .selected_row()
                    .map_or(if down { 0 } else { last.index() }, |row| {
                        (row.index() + if down { 1 } else { -1 }).clamp(0, last.index())
                    });
                if let Some(row) = list.row_at_index(index) {
                    list.select_row(Some(&row));
                    if let Some(bounds) = row.compute_bounds(&list) {
                        scroll
                            .vadjustment()
                            .clamp_page(bounds.y() as f64, (bounds.y() + bounds.height()) as f64);
                    }
                    
                }
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter => {
                // Let GtkSearchEntry emit its normal activate signal. Folder
                // navigation is resolved there from the current query.
                glib::Propagation::Proceed
            }
            gtk::gdk::Key::Escape => {
                // One Escape closes, clears and leaves the field, as it does
                // without suggestions.
                search.emit_stop_search();
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    });
    search.add_controller(keys);

    // A selected suggestion belongs to the previous text until the delayed
    // search-changed signal rebuilds the results. Never activate stale rows.
    let popup_weak = popover.downgrade();
    let list_weak = list.downgrade();
    search.connect_changed(move |entry| {
        if let Some(list) = list_weak.upgrade() {
            list.unselect_all();
            list.set_sensitive(false);
        }
        // Keep the completion surface mapped while typing. Repeatedly hiding
        // and reopening it disrupts native keyboard focus on some backends.
        if entry.text().is_empty() {
            if let Some(popup) = popup_weak.upgrade() {
                popup.popdown();
            }
        }
    });
    (popover, list)
}

fn connect_search_popup_dismissal(
    window: &gtk::Window,
    search: &gtk::SearchEntry,
    popup: &gtk::Popover,
    leave: Rc<dyn Fn()>,
) {
    let click = gtk::GestureClick::new();
    click.set_button(0);
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let search_weak = search.downgrade();
    let popup_weak = popup.downgrade();
    let window_weak = window.downgrade();
    let leave_on_click = leave.clone();
    click.connect_pressed(move |_, _, x, y| {
        let (Some(window), Some(search), Some(popup)) = (
            window_weak.upgrade(),
            search_weak.upgrade(),
            popup_weak.upgrade(),
        ) else {
            return;
        };
        let inside = window
            .pick(x, y, gtk::PickFlags::DEFAULT)
            .is_some_and(|picked| {
                picked == search.upcast_ref::<gtk::Widget>().clone()
                    || picked.is_ancestor(&search)
                    || picked == popup.upcast_ref::<gtk::Widget>().clone()
                    || picked.is_ancestor(&popup)
            });
        if !inside {
            popup.popdown();
            // Not every surface takes focus on a click (Honeycomb does not),
            // and the field would then take the next digit as typing.
            leave_on_click();
        }
    });
    window.add_controller(click);

    let focus = gtk::EventControllerFocus::new();
    let popup_weak = popup.downgrade();
    let search_weak = search.downgrade();
    focus.connect_leave(move |_| {
        if let (Some(_search), Some(popup)) = (search_weak.upgrade(), popup_weak.upgrade()) {
            popup.popdown();
        }
    });
    search.add_controller(focus);

    let popup_weak = popup.downgrade();
    search.connect_stop_search(move |search| {
        if let Some(popup) = popup_weak.upgrade() {
            popup.popdown();
        }
        search.set_text("");
        leave();
    });
    let popup_weak = popup.downgrade();
    search.connect_unmap(move |_| {
        if let Some(popup) = popup_weak.upgrade() {
            popup.popdown();
        }
    });
}

/// One flat suggestion row: icon, title and a dimmed second line.
fn suggestion_button(icon: &str, title: &str, detail: &str) -> gtk::Button {
    let button = gtk::Button::new();
    button.set_halign(gtk::Align::Fill);
    button.set_focusable(false);
    button.add_css_class("flat");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_start(8);
    row.set_margin_end(8);
    row.set_margin_top(5);
    row.set_margin_bottom(5);
    row.append(&gtk::Image::from_icon_name(icon));
    let labels = gtk::Box::new(gtk::Orientation::Vertical, 1);
    let name = gtk::Label::new(Some(title));
    name.set_xalign(0.0);
    let detail = gtk::Label::new(Some(detail));
    detail.set_xalign(0.0);
    detail.add_css_class("dim-label");
    detail.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    labels.append(&name);
    labels.append(&detail);
    labels.set_hexpand(true);
    row.append(&labels);
    button.set_child(Some(&row));
    button
}

fn album_suggestion_detail(album: &db::Album) -> String {
    // Counting a Smart Album's photos would hold up typing.
    if album.is_smart() {
        return "Smart Album".to_owned();
    }
    format!("Album · {}", album.count_text())
}

/// Destination suggestions for the gallery search: matching albums first,
/// then matching folders. Activating a row navigates to that destination.
fn update_folder_suggestions(
    popover: &gtk::Popover,
    list: &gtk::ListBox,
    albums: &[db::Album],
    folders: &[db::FolderSearchResult],
    query: &str,
    on_album: Rc<dyn Fn(i64)>,
    on_folder: Rc<dyn Fn(i64)>,
) {
    list.set_sensitive(true);
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }

    if query.is_empty() {
        popover.popdown();
        return;
    }

    let query = normalized_search_text(query);
    if query.chars().count() < 2 {
        popover.popdown();
        return;
    }
    let matches = folders
        .iter()
        .filter(|folder| {
            normalized_search_text(&folder.name).contains(&query)
                || normalized_search_text(&folder.path).contains(&query)
        })
        .collect::<Vec<_>>();

    let append = |button: gtk::Button| {
        list.append(&button);
        if let Some(row) = button.parent().and_downcast::<gtk::ListBoxRow>() {
            row.set_can_focus(false);
        }
    };
    for album in albums {
        let button = suggestion_button(
            "folder-pictures-symbolic",
            &album.name,
            &album_suggestion_detail(album),
        );
        let album_id = album.id;
        let popover = popover.clone();
        let on_album = on_album.clone();
        button.connect_clicked(move |_| {
            popover.popdown();
            on_album(album_id);
        });
        append(button);
    }
    for folder in &matches {
        let button = suggestion_button("folder-symbolic", &folder.name, &folder.path);
        let folder_id = folder.id;
        let popover = popover.clone();
        let on_folder = on_folder.clone();
        button.connect_clicked(move |_| {
            popover.popdown();
            on_folder(folder_id);
        });
        append(button);
    }

    if matches.is_empty() && albums.is_empty() {
        popover.popdown();
    } else {
        // Enter should activate the best match immediately after typing,
        // without requiring an extra Down key first.
        if let Some(first) = list.row_at_index(0) {
            list.select_row(Some(&first));
        }
        if !popover.is_visible() {
            popover.popup();
        }
    }
}

fn update_photo_suggestions(
    popover: &gtk::Popover,
    list: &gtk::ListBox,
    photos: &[db::Photo],
    on_photo: Rc<dyn Fn(i64)>,
) {
    list.set_sensitive(true);
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    for photo in photos {
        let button = gtk::Button::new();
        button.set_halign(gtk::Align::Fill);
        button.set_focusable(false);
        button.add_css_class("flat");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_margin_start(8);
        row.set_margin_end(8);
        row.set_margin_top(5);
        row.set_margin_bottom(5);
        let object = crate::photo_object::PhotoObject::from_photo(photo);
        if let Some(path) = object
            .cached_thumbnail_path()
            .filter(|path| std::path::Path::new(path).exists())
        {
            let preview = gtk::Picture::new();
            preview.set_size_request(48, 48);
            preview.set_content_fit(gtk::ContentFit::Cover);
            preview.set_filename(Some(path));
            row.append(&preview);
        } else {
            let preview = gtk::Image::from_icon_name("image-x-generic-symbolic");
            preview.set_size_request(48, 48);
            row.append(&preview);
        }
        let labels = gtk::Box::new(gtk::Orientation::Vertical, 1);
        let name = std::path::Path::new(&photo.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| photo.path.clone());
        let title = gtk::Label::new(Some(&name));
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        labels.append(&title);
        let path = gtk::Label::new(Some(&photo.path));
        path.set_xalign(0.0);
        path.add_css_class("dim-label");
        path.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        labels.append(&path);
        labels.set_hexpand(true);
        row.append(&labels);
        button.set_child(Some(&row));
        let id = photo.id;
        let popover = popover.clone();
        let on_photo = on_photo.clone();
        button.connect_clicked(move |_| {
            popover.popdown();
            on_photo(id);
        });
        list.append(&button);
    }
    if let Some(first) = list.row_at_index(0) {
        list.select_row(Some(&first));
        if !popover.is_visible() {
            popover.popup();
        }
    } else {
        popover.popdown();
    }
}

fn normalized_search_text(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect()
}
