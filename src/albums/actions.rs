#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AlbumAppearanceAction {
    ToggleBookshelf,
    NextBackground,
    ToggleCovers,
    NextCovers,
    DisableAll,
    ResetBookshelfTheme,
    OpenThemeSettings,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AlbumContextMenuItem {
    label: &'static str,
    action: AlbumAppearanceAction,
    checked: Option<bool>,
    sensitive: bool,
}

fn album_context_menu_items(appearance: AlbumAppearance) -> Vec<AlbumContextMenuItem> {
    vec![
        AlbumContextMenuItem {
            label: "Bookshelf",
            action: AlbumAppearanceAction::ToggleBookshelf,
            checked: Some(appearance.bookshelf_enabled),
            sensitive: true,
        },
        AlbumContextMenuItem {
            label: "Next Background",
            action: AlbumAppearanceAction::NextBackground,
            checked: None,
            sensitive: true,
        },
        AlbumContextMenuItem {
            label: "Album Covers",
            action: AlbumAppearanceAction::ToggleCovers,
            checked: Some(appearance.covers_enabled),
            sensitive: true,
        },
        AlbumContextMenuItem {
            label: "Next Album Covers",
            action: AlbumAppearanceAction::NextCovers,
            checked: None,
            sensitive: true,
        },
        AlbumContextMenuItem {
            label: "Disable All Themes",
            action: AlbumAppearanceAction::DisableAll,
            checked: None,
            sensitive: appearance.bookshelf_enabled || appearance.covers_enabled,
        },
        AlbumContextMenuItem {
            label: "Theme Settings…",
            action: AlbumAppearanceAction::OpenThemeSettings,
            checked: None,
            sensitive: true,
        },
    ]
}

// Alpha below this value counts as part of a frame's transparent opening.
fn install_context_menu(
    scrolled: &gtk::ScrolledWindow,
    connection: Rc<RefCell<Connection>>,
    on_appearance_changed: Rc<dyn Fn()>,
    open_theme_settings: Rc<dyn Fn()>,
) {
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_SECONDARY);
    click.set_propagation_phase(gtk::PropagationPhase::Bubble);
    let anchor = scrolled.clone();
    click.connect_pressed(move |_, _, x, y| {
        if settings::album_layout(&connection.borrow()) == settings::AlbumLayout::CoverFlow {
            return;
        }
        show_context_menu(
            &anchor,
            x,
            y,
            connection.clone(),
            on_appearance_changed.clone(),
            open_theme_settings.clone(),
        );
    });
    scrolled.add_controller(click);
}

fn install_album_context_menu(
    card: &gtk::Button,
    connection: Rc<RefCell<Connection>>,
    album: Album,
    on_appearance_changed: Rc<dyn Fn()>,
    allow_custom_cover: bool,
) {
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_SECONDARY);
    let anchor = card.clone();
    click.connect_pressed(move |gesture, _, x, y| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        show_album_context_menu(
            &anchor,
            x,
            y,
            connection.clone(),
            album.clone(),
            on_appearance_changed.clone(),
            allow_custom_cover,
        );
    });
    card.add_controller(click);
}

fn show_album_context_menu(
    anchor: &gtk::Button,
    x: f64,
    y: f64,
    connection: Rc<RefCell<Connection>>,
    album: Album,
    on_appearance_changed: Rc<dyn Fn()>,
    allow_custom_cover: bool,
) {
    let frame_root = crate::css::resolve_runtime_dir(Path::new(ALBUM_COVER_THEME_DIRECTORY));
    let frames = album_frame_paths_in(&frame_root);
    let popover = gtk::Popover::new();
    popover.add_css_class("album-context-menu");
    popover.set_autohide(true);
    popover.set_has_arrow(false);
    popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(
        x.round() as i32,
        y.round() as i32,
        1,
        1,
    )));

    let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
    menu.set_margin_top(6);
    menu.set_margin_bottom(6);
    menu.set_margin_start(6);
    menu.set_margin_end(6);
    let heading = gtk::Label::new(Some(&album.name));
    heading.set_xalign(0.0);
    heading.set_margin_start(8);
    heading.set_margin_end(8);
    heading.set_margin_top(4);
    heading.set_margin_bottom(4);
    heading.add_css_class("heading");
    menu.append(&heading);

    let rename = gtk::Button::with_label("Rename Album…");
    rename.set_halign(gtk::Align::Fill);
    rename.add_css_class("flat");
    rename.add_css_class("rename-album-action");
    let popover_for_rename = popover.clone();
    let rename_connection = connection.clone();
    let rename_album = album.clone();
    let rename_changed = on_appearance_changed.clone();
    let rename_anchor = anchor.clone();
    rename.connect_clicked(move |_| {
        popover_for_rename.popdown();
        show_rename_album_dialog(
            &rename_anchor,
            rename_connection.clone(),
            rename_album.clone(),
            rename_changed.clone(),
        );
    });
    // PIC's own albums (Library Hero) keep their name.
    rename.set_visible(!album.is_system());
    menu.append(&rename);
    let smart = album.is_smart();
    if smart {
        let edit_rules = gtk::Button::with_label("Edit Rules…");
        edit_rules.set_halign(gtk::Align::Fill);
        edit_rules.add_css_class("flat");
        edit_rules.add_css_class("edit-album-rules-action");
        // Activate before closing: closing unparents the menu, and a button
        // outside the window cannot reach `win.` actions any more.
        let popover_for_rules = popover.clone();
        let album_id = album.id;
        edit_rules.connect_clicked(move |button| {
            let _ = button.activate_action(
                crate::sidebar::EDIT_ALBUM_RULES_ACTION,
                Some(&album_id.to_variant()),
            );
            popover_for_rules.popdown();
        });
        menu.append(&edit_rules);
    }
    let export = gtk::Button::with_label("Export Album…");
    export.set_halign(gtk::Align::Fill);
    export.add_css_class("flat");
    export.add_css_class("export-album-action");
    let popover_for_export = popover.clone();
    let export_album_id = album.id;
    export.connect_clicked(move |button| {
        // Activate before closing: closing unparents the menu.
        let _ = button.activate_action(
            crate::sidebar::EXPORT_ALBUM_ACTION,
            Some(&export_album_id.to_variant()),
        );
        popover_for_export.popdown();
    });
    menu.append(&export);
    menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

    if allow_custom_cover {
        let next_frame = gtk::Button::with_label("Next Album Cover");
        next_frame.set_halign(gtk::Align::Fill);
        next_frame.set_sensitive(!frames.is_empty());
        next_frame.add_css_class("flat");
        next_frame.add_css_class("next-album-frame-action");
        let popover_for_action = popover.clone();
        let reset_connection = connection.clone();
        let reset_album = album.clone();
        let reset_appearance_changed = on_appearance_changed.clone();
        let album_has_own_cover = album.cover_frame.is_some() || album.cover_photo_id.is_some();
        next_frame.connect_clicked(move |_| {
            popover_for_action.popdown();
            let result = (|| {
                settings::set_covers_enabled(&connection.borrow(), true)?;
                let cover_index = settings::album_appearance(&connection.borrow()).cover_index;
                change_to_next_album_cover(
                    &connection.borrow(),
                    &album,
                    &frame_root,
                    &frames,
                    cover_index,
                )?;
                anyhow::Ok(())
            })();
            if let Err(error) = result {
                eprintln!("Could not change album cover: {error}");
                return;
            }
            on_appearance_changed();
        });
        menu.append(&next_frame);

        // Only an album with a cover of its own can lose one, so the reset stays
        // disabled for albums that already follow the page-wide design and its
        // automatic thumbnail.
        let reset_frame = gtk::Button::with_label("Reset Album Cover");
        reset_frame.set_halign(gtk::Align::Fill);
        reset_frame.set_sensitive(album_has_own_cover);
        reset_frame.add_css_class("flat");
        reset_frame.add_css_class("reset-album-frame-action");
        let popover_for_reset = popover.clone();
        reset_frame.connect_clicked(move |_| {
            popover_for_reset.popdown();
            let result = (|| {
                let connection = reset_connection.borrow();
                db::clear_album_cover_frame(&connection, reset_album.id)?;
                db::clear_album_cover_photo(&connection, reset_album.id)?;
                anyhow::Ok(())
            })();
            if let Err(error) = result {
                eprintln!("Could not reset album cover: {error}");
                return;
            }
            reset_appearance_changed();
        });
        menu.append(&reset_frame);
    }
    if smart {
        // Without cover actions, the line above is already there.
        if allow_custom_cover {
            menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        }
        let delete_all = gtk::Button::with_label("Delete Smart Albums…");
        delete_all.set_halign(gtk::Align::Fill);
        delete_all.add_css_class("flat");
        delete_all.add_css_class("destructive-action");
        delete_all.add_css_class("delete-rule-albums-action");
        let popover_for_all = popover.clone();
        delete_all.connect_clicked(move |button| {
            // Activate before closing: closing unparents the menu.
            let _ = button.activate_action(
                crate::sidebar::DELETE_RULE_ALBUMS_ACTION,
                Some(&export_album_id.to_variant()),
            );
            popover_for_all.popdown();
        });
        menu.append(&delete_all);
    }

    popover.set_child(Some(&menu));
    popover.set_parent(anchor);
    popover.connect_closed(|popover| {
        popover.unparent();
        crate::closed_popover::free(popover);
    });
    popover.popup();
}

pub(crate) fn show_rename_album_dialog(
    parent: &impl IsA<gtk::Widget>,
    connection: Rc<RefCell<Connection>>,
    album: Album,
    on_changed: Rc<dyn Fn()>,
) {
    let entry = gtk::Entry::new();
    entry.set_text(&album.name);
    entry.set_activates_default(true);
    entry.select_region(0, -1);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.append(&gtk::Label::new(Some("Enter a new album name:")));
    content.append(&entry);
    let dialog = adw::AlertDialog::builder()
        .heading("Rename Album")
        .extra_child(&content)
        .close_response("cancel")
        .default_response("rename")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("rename", "Rename");
    dialog.set_response_appearance("rename", adw::ResponseAppearance::Suggested);
    let parent_for_response = parent.clone();
    let entry_for_response = entry.clone();
    dialog.connect_response(Some("rename"), move |dialog, _| {
        if let Err(error) = db::rename_album(
            &connection.borrow(),
            album.id,
            entry_for_response.text().as_str(),
        ) {
            let error_dialog = adw::AlertDialog::builder()
                .heading("Could not rename album")
                .body(error.to_string())
                .close_response("close")
                .build();
            error_dialog.add_response("close", "Close");
            error_dialog.present(Some(&parent_for_response));
            return;
        }
        dialog.close();
        on_changed();
    });
    dialog.present(Some(parent));
    entry.grab_focus();
}

fn show_context_menu(
    anchor: &gtk::ScrolledWindow,
    x: f64,
    y: f64,
    connection: Rc<RefCell<Connection>>,
    on_appearance_changed: Rc<dyn Fn()>,
    open_theme_settings: Rc<dyn Fn()>,
) {
    let appearance = settings::album_appearance(&connection.borrow());
    let popover = gtk::Popover::new();
    popover.add_css_class("album-context-menu");
    popover.set_autohide(true);
    popover.set_has_arrow(false);
    popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(
        x.round() as i32,
        y.round() as i32,
        1,
        1,
    )));

    let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
    menu.set_margin_top(6);
    menu.set_margin_bottom(6);
    menu.set_margin_start(6);
    menu.set_margin_end(6);

    let current_layout = settings::album_layout(&connection.borrow());
    for mut item in album_context_menu_items(appearance) {
        if current_layout == settings::AlbumLayout::Bookshelf
            && item.action == AlbumAppearanceAction::DisableAll
        {
            item.label = "Reset";
            item.action = AlbumAppearanceAction::ResetBookshelfTheme;
            item.sensitive = true;
        }
        if current_layout == settings::AlbumLayout::CoverFlow
            && matches!(
                item.action,
                AlbumAppearanceAction::ToggleBookshelf | AlbumAppearanceAction::NextBackground
            )
        {
            continue;
        }
        if matches!(
            item.action,
            AlbumAppearanceAction::DisableAll
                | AlbumAppearanceAction::ResetBookshelfTheme
                | AlbumAppearanceAction::OpenThemeSettings
        ) {
            menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        }
        let button = gtk::Button::new();
        button.set_halign(gtk::Align::Fill);
        button.set_sensitive(item.sensitive);
        button.add_css_class("flat");

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        if let Some(checked) = item.checked {
            let mark = gtk::Image::from_icon_name("object-select-symbolic");
            mark.set_visible(checked);
            mark.set_size_request(16, 16);
            row.append(&mark);
        } else {
            let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            spacer.set_size_request(16, 16);
            row.append(&spacer);
        }
        let label = gtk::Label::new(Some(item.label));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        row.append(&label);
        button.set_child(Some(&row));

        let popover_for_action = popover.clone();
        let connection = connection.clone();
        let on_appearance_changed = on_appearance_changed.clone();
        let open_theme_settings = open_theme_settings.clone();
        button.connect_clicked(move |_| {
            popover_for_action.popdown();
            if item.action == AlbumAppearanceAction::OpenThemeSettings {
                open_theme_settings();
                return;
            }
            let result = match item.action {
                AlbumAppearanceAction::ToggleBookshelf => settings::set_bookshelf_enabled(
                    &connection.borrow(),
                    !settings::album_appearance(&connection.borrow()).bookshelf_enabled,
                ),
                AlbumAppearanceAction::NextBackground => settings::next_bookshelf_background(
                    &connection.borrow(),
                    &bookshelf_background_ids(),
                )
                .map(|_| ()),
                AlbumAppearanceAction::ToggleCovers => settings::set_covers_enabled(
                    &connection.borrow(),
                    !settings::album_appearance(&connection.borrow()).covers_enabled,
                ),
                AlbumAppearanceAction::NextCovers => {
                    let frame_count = album_cover_theme_count();
                    if current_layout == settings::AlbumLayout::Bookshelf {
                        settings::next_bookshelf_covers(&connection.borrow(), frame_count)
                            .map(|_| ())
                    } else {
                        settings::next_album_covers(&connection.borrow(), frame_count).map(|_| ())
                    }
                }
                AlbumAppearanceAction::DisableAll => {
                    settings::disable_all_album_themes(&connection.borrow())
                }
                AlbumAppearanceAction::ResetBookshelfTheme => {
                    settings::reset_bookshelf_theme(&connection.borrow())
                }
                AlbumAppearanceAction::OpenThemeSettings => unreachable!(),
            };
            if let Err(error) = result {
                eprintln!("Could not update album appearance: {error}");
                return;
            }
            on_appearance_changed();
        });
        menu.append(&button);
    }

    popover.set_child(Some(&menu));
    popover.set_parent(anchor);
    popover.connect_closed(|popover| {
        popover.unparent();
        crate::closed_popover::free(popover);
    });
    popover.popup();
}

/// Delete Albums… from the Albums view header: tick several albums (search
/// narrows the list, e.g. one event's time albums), confirm once, and they
/// are deleted together. Photos are never touched; PIC's own albums are not
/// listed. `on_deleted` gets the deleted ids after the delete.
pub fn present_delete_albums(
    parent: &gtk::Widget,
    connection: Rc<RefCell<Connection>>,
    on_deleted: Rc<dyn Fn(&[i64])>,
) -> adw::Dialog {
    let albums: Vec<Album> = db::album_list(&connection.borrow(), None)
        .unwrap_or_default()
        .into_iter()
        .filter(|album| !album.is_system())
        .collect();
    let dialog = adw::Dialog::builder()
        .title("Delete Albums")
        .content_width(460)
        .content_height(560)
        .build();
    dialog.add_css_class("delete-albums-dialog");
    let header = adw::HeaderBar::new();
    header.set_show_start_title_buttons(false);
    header.set_show_end_title_buttons(false);
    let cancel = gtk::Button::with_label("Cancel");
    header.pack_start(&cancel);
    let delete = gtk::Button::with_label("Delete");
    delete.add_css_class("destructive-action");
    delete.add_css_class("delete-albums-confirm");
    delete.set_sensitive(false);
    header.pack_end(&delete);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search album names"));
    content.append(&search);
    let bulk = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let select_shown = gtk::Button::with_label("Select All Shown");
    select_shown.add_css_class("flat");
    select_shown.add_css_class("delete-albums-select-shown");
    let select_none = gtk::Button::with_label("Select None");
    select_none.add_css_class("flat");
    bulk.append(&select_shown);
    bulk.append(&select_none);
    content.append(&bulk);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list));
    content.append(&scroll);
    let error = gtk::Label::new(None);
    error.add_css_class("error");
    error.set_wrap(true);
    error.set_xalign(0.0);
    error.set_visible(false);
    content.append(&error);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));

    let chosen: Rc<RefCell<Vec<i64>>> = Rc::default();
    let update_delete = {
        let chosen = chosen.clone();
        let delete = delete.clone();
        Rc::new(move || {
            let count = chosen.borrow().len();
            delete.set_sensitive(count > 0);
            delete.set_label(&match count {
                0 => "Delete".to_string(),
                1 => "Delete 1 Album".to_string(),
                count => format!("Delete {count} Albums"),
            });
        })
    };
    let mut rows = Vec::new();
    for album in &albums {
        let kind = match album.photo_count {
            // Counting its photos would hold the dialog up.
            _ if album.is_smart() => "Smart Album".to_string(),
            1 => "1 photo".to_string(),
            count => format!("{count} photos"),
        };
        let check = gtk::CheckButton::with_label(&format!("{}  ({kind})", album.name));
        check.add_css_class("delete-albums-choice");
        check.set_margin_top(6);
        check.set_margin_bottom(6);
        check.set_margin_start(6);
        let album_id = album.id;
        let chosen = chosen.clone();
        let update_delete = update_delete.clone();
        check.connect_toggled(move |check| {
            chosen.borrow_mut().retain(|id| *id != album_id);
            if check.is_active() {
                chosen.borrow_mut().push(album_id);
            }
            update_delete();
        });
        let row = gtk::ListBoxRow::new();
        row.set_activatable(false);
        row.set_child(Some(&check));
        list.append(&row);
        rows.push((album.name.to_lowercase(), row, check));
    }
    let rows = Rc::new(rows);
    {
        let rows = rows.clone();
        search.connect_search_changed(move |search| {
            let query = search.text().trim().to_lowercase();
            for (name, row, _) in rows.iter() {
                row.set_visible(query.is_empty() || name.contains(&query));
            }
        });
    }
    {
        // The typed text, not row visibility: the search filters after a
        // short typing delay.
        let rows = rows.clone();
        let search = search.clone();
        select_shown.connect_clicked(move |_| {
            let query = search.text().trim().to_lowercase();
            for (name, _, check) in rows.iter() {
                if query.is_empty() || name.contains(&query) {
                    check.set_active(true);
                }
            }
        });
    }
    {
        let rows = rows.clone();
        select_none.connect_clicked(move |_| {
            for (_, _, check) in rows.iter() {
                check.set_active(false);
            }
        });
    }
    let weak_dialog = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(dialog) = weak_dialog.upgrade() {
            dialog.close();
        }
    });
    let weak_dialog = dialog.downgrade();
    delete.connect_clicked(move |delete| {
        let ids = chosen.borrow().clone();
        let count = ids.len();
        let confirm = adw::AlertDialog::builder()
            .heading(if count == 1 {
                "Delete 1 album?".to_string()
            } else {
                format!("Delete {count} albums?")
            })
            .body("Photos will remain in their original folders.")
            .close_response("cancel")
            .build();
        confirm.add_css_class("delete-albums-confirmation");
        confirm.add_response("cancel", "Cancel");
        confirm.add_response("delete", "Delete");
        confirm.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let connection = connection.clone();
        let on_deleted = on_deleted.clone();
        let error = error.clone();
        let weak_dialog = weak_dialog.clone();
        confirm.connect_response(Some("delete"), move |_, _| {
            match db::delete_albums(&connection.borrow(), &ids) {
                Ok(_) => {
                    if let Some(dialog) = weak_dialog.upgrade() {
                        dialog.close();
                    }
                    on_deleted(&ids);
                }
                Err(failure) => {
                    error.set_text(&format!("Could not delete albums: {failure}"));
                    error.set_visible(true);
                }
            }
        });
        confirm.present(Some(delete));
    });
    dialog.present(Some(parent));
    search.grab_focus();
    dialog
}
