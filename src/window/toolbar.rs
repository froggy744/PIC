{
    use crate::toolbar_action::icons;

    let refresh = {
        let button = gtk::Button::new();
        button.set_child(Some(&gtk::Image::from_icon_name(icons::REFRESH_LIBRARY)));
        button
    };
    refresh.set_tooltip_text(Some("Refresh library"));

    let sort_button = gtk::Button::new();
    let sort_icon = gtk::Image::from_icon_name(match sort.get().direction {
        SortDirection::Ascending => icons::SORT_ASCENDING,
        SortDirection::Descending => icons::SORT_DESCENDING,
    });
    sort_button.set_child(Some(&sort_icon));
    sort_button.set_tooltip_text(Some("Sort photos"));

    let sort_popover = gtk::Popover::new();
    let sort_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    sort_box.add_css_class("sort-popover-content");
    sort_box.set_margin_top(8);
    sort_box.set_margin_bottom(8);
    sort_box.set_margin_start(8);
    sort_box.set_margin_end(8);

    let sort_heading = gtk::Label::new(Some("Sort by"));
    sort_heading.set_xalign(0.0);
    sort_heading.add_css_class("heading");
    sort_box.append(&sort_heading);

    // History only: shown while History is the destination.
    let date_edited_sort = gtk::CheckButton::with_label("Date edited");
    let date_taken_sort = gtk::CheckButton::with_label("Date taken");
    let date_added_sort = gtk::CheckButton::with_label("Date added");
    let rating_sort = gtk::CheckButton::with_label("Rating");
    let name_sort = gtk::CheckButton::with_label("Name");
    let file_size_sort = gtk::CheckButton::with_label("File size");
    let dimensions_sort = gtk::CheckButton::with_label("Dimensions");
    for button in [
        &date_edited_sort,
        &date_added_sort,
        &rating_sort,
        &name_sort,
        &file_size_sort,
        &dimensions_sort,
    ] {
        button.set_group(Some(&date_taken_sort));
    }
    let sort_field_buttons = Rc::new([
        (SortField::DateEdited, date_edited_sort.clone()),
        (SortField::DateTaken, date_taken_sort.clone()),
        (SortField::DateAdded, date_added_sort.clone()),
        (SortField::Rating, rating_sort.clone()),
        (SortField::Name, name_sort.clone()),
        (SortField::FileSize, file_size_sort.clone()),
        (SortField::Dimensions, dimensions_sort.clone()),
    ]);
    for (field, button) in sort_field_buttons.iter() {
        if *field == sort.get().field {
            button.set_active(true);
        }
    }
    // Set while the menu shows another view's saved sort, so the radio
    // handlers below do not treat it as the user's choice.
    let syncing_sort = Rc::new(Cell::new(false));
    for button in [
        &date_edited_sort,
        &date_taken_sort,
        &date_added_sort,
        &rating_sort,
        &name_sort,
        &file_size_sort,
        &dimensions_sort,
    ] {
        sort_box.append(button);
    }

    sort_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let order_heading = gtk::Label::new(Some("Order"));
    order_heading.set_xalign(0.0);
    order_heading.add_css_class("heading");
    sort_box.append(&order_heading);
    let ascending_sort = gtk::CheckButton::with_label("Ascending");
    let descending_sort = gtk::CheckButton::with_label("Descending");
    descending_sort.set_group(Some(&ascending_sort));
    match sort.get().direction {
        SortDirection::Ascending => ascending_sort.set_active(true),
        SortDirection::Descending => descending_sort.set_active(true),
    }
    sort_box.append(&ascending_sort);
    sort_box.append(&descending_sort);

    sort_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let group_heading = gtk::Label::new(Some("Group by"));
    group_heading.set_xalign(0.0);
    group_heading.add_css_class("heading");
    sort_box.append(&group_heading);

    let group_none = gtk::CheckButton::with_label("None");
    let group_day = gtk::CheckButton::with_label("Day");
    let group_year = gtk::CheckButton::with_label("Year");
    group_year.set_group(Some(&group_none));
    let group_month = gtk::CheckButton::with_label("Month");
    group_day.set_group(Some(&group_none));
    group_month.set_group(Some(&group_none));
    match group_mode.get() {
        grid::GroupMode::None
        | grid::GroupMode::Folder
        | grid::GroupMode::History
        | grid::GroupMode::Similar => {
            group_none.set_active(true)
        }
        grid::GroupMode::Day => group_day.set_active(true),
        grid::GroupMode::Month => group_month.set_active(true),
        grid::GroupMode::Year => group_year.set_active(true),
    }
    // Grouping belongs to the Library section, not to a particular sort field.
    // Date grouping will use Date Taken (or Date Added when that sort is active).
    // Albums and Folders keep the controls disabled.
    let group_buttons = Rc::new([
        (grid::GroupMode::None, group_none.clone()),
        (grid::GroupMode::Day, group_day.clone()),
        (grid::GroupMode::Month, group_month.clone()),
        (grid::GroupMode::Year, group_year.clone()),
    ]);
    let group_available = group_by_applies(filter.get());
    for (_, button) in group_buttons.iter() {
        button.set_sensitive(group_available);
    }
    sort_box.append(&group_none);
    sort_box.append(&group_day);
    sort_box.append(&group_month);
    sort_box.append(&group_year);

    let connect_sort_field = |button: &gtk::CheckButton, field: SortField| {
        let exit_browser = discard_date_browser.clone();
        let sort = sort.clone();
        let group_mode = group_mode.clone();
        let group_none = group_none.clone();
        let _group_day = group_day.clone();
        let _group_month = group_month.clone();
        let connection = connection.clone();
        let filter = filter.clone();
        let search = search_text.clone();
        let gallery = gallery.clone();
        let browser_active = date_browser_active.clone();
        let browser = date_browser_slot.clone();
        let sort_direction = sort.clone();
        let syncing = syncing_sort.clone();
        let viewer_follows = viewer_follows_gallery.clone();
        button.connect_toggled(move |button| {
            if !button.is_active() || syncing.get() {
                return;
            }
            if browser_active.get() && filter.get() == sidebar::SidebarFilter::All {
                if let Some(browser) = browser.borrow().as_ref().filter(|browser| browser.is_photo_view()) {
                    let value = PhotoSort { field, ..sort_direction.get() };
                    sort_direction.set(value);
                    photo_sort::save_sort(&connection.borrow(), filter.get(), value);
                    browser.set_photo_sort(field, value.direction == SortDirection::Descending);
                    viewer_follows();
                }
                return;
            }
            exit_browser();
            let (value, group) = photo_sort::choose_field(sort.get(), group_mode.get(), field);
            sort.set(value);
            if group != group_mode.get() {
                group_none.set_active(true);
            }
            apply_gallery_grouping(
                &gallery,
                filter.get(),
                value,
                group_mode.get(),
                search.borrow().is_empty(),
            );
            photo_sort::save_sort(&connection.borrow(), filter.get(), value);
            refresh_grid(&connection, filter.get(), &search.borrow(), value, &gallery);
            viewer_follows();
        });
    };
    connect_sort_field(&date_edited_sort, SortField::DateEdited);
    connect_sort_field(&date_taken_sort, SortField::DateTaken);
    connect_sort_field(&date_added_sort, SortField::DateAdded);
    connect_sort_field(&rating_sort, SortField::Rating);
    connect_sort_field(&name_sort, SortField::Name);
    connect_sort_field(&file_size_sort, SortField::FileSize);
    connect_sort_field(&dimensions_sort, SortField::Dimensions);

    let connect_sort_direction = |button: &gtk::CheckButton, direction: SortDirection| {
        let exit_browser = discard_date_browser.clone();
        let sort = sort.clone();
        let sort_icon = sort_icon.clone();
        let connection = connection.clone();
        let filter = filter.clone();
        let search = search_text.clone();
        let gallery = gallery.clone();
        let front = front.clone();
        let browser = date_browser_slot.clone();
        let syncing = syncing_sort.clone();
        let viewer_follows = viewer_follows_gallery.clone();
        button.connect_toggled(move |button| {
            if !button.is_active() || syncing.get() {
                return;
            }
            let value = PhotoSort {
                direction,
                ..sort.get()
            };
            sort.set(value);
            sort_icon.set_icon_name(match direction {
                SortDirection::Ascending => Some(icons::SORT_ASCENDING),
                SortDirection::Descending => Some(icons::SORT_DESCENDING),
            });
            photo_sort::save_sort(&connection.borrow(), filter.get(), value);
            let level = front.date_browser();
            if level != DateBrowserLevel::Off && filter.get() == sidebar::SidebarFilter::All {
                if let Some(browser) = browser.borrow().as_ref() {
                    if level == DateBrowserLevel::Overview {
                        browser.set_descending(direction == SortDirection::Descending);
                    } else {
                        browser.set_photo_sort(value.field, direction == SortDirection::Descending);
                        viewer_follows();
                    }
                }
                return;
            }
            exit_browser();
            refresh_grid(&connection, filter.get(), &search.borrow(), value, &gallery);
            viewer_follows();
        });
    };
    connect_sort_direction(&ascending_sort, SortDirection::Ascending);
    connect_sort_direction(&descending_sort, SortDirection::Descending);

    let connect_group_mode = |button: &gtk::CheckButton, mode: grid::GroupMode| {
        let syncing = syncing_sort.clone();
        let exit_browser = discard_date_browser.clone();
        let group_mode = group_mode.clone();
        let sort = sort.clone();
        let date_taken_sort = date_taken_sort.clone();
        let connection = connection.clone();
        let filter = filter.clone();
        let search = search_text.clone();
        let gallery = gallery.clone();
        button.connect_toggled(move |button| {
            if !button.is_active() || syncing.get() {
                return;
            }
            exit_browser();
            if !group_by_applies(filter.get()) {
                return;
            }
            // A chronological group under a non-date sort switches the sort
            // to Date taken instead of greying out Group by.
            if photo_sort::choose_group(sort.get(), mode).0 != sort.get() {
                date_taken_sort.set_active(true);
            }
            group_mode.set(mode);
            if let Err(error) = db::set_setting(
                &connection.borrow(),
                GROUP_MODE_SETTING_KEY,
                group_mode_key(mode),
            ) {
                eprintln!("Could not save photo group mode: {error}");
            }
            apply_gallery_grouping(
                &gallery,
                filter.get(),
                sort.get(),
                mode,
                search.borrow().is_empty(),
            );
        });
    };
    connect_group_mode(&group_none, grid::GroupMode::None);
    connect_group_mode(&group_day, grid::GroupMode::Day);
    connect_group_mode(&group_month, grid::GroupMode::Month);
    connect_group_mode(&group_year, grid::GroupMode::Year);

    sort_popover.set_child(Some(&sort_box));

    // The active sidebar destination can change after this popover is built.
    // Re-evaluate Group by every time it is opened so all Library destinations
    // stay enabled and Albums/Folders are visibly disabled.
    let filter_for_group_controls = filter.clone();
    let front_for_visibility = front.clone();
    let sort_heading_for_visibility = sort_heading.clone();
    let date_edited_for_visibility = date_edited_sort.clone();
    let date_taken_for_visibility = date_taken_sort.clone();
    let date_added_for_visibility = date_added_sort.clone();
    let rating_for_visibility = rating_sort.clone();
    let name_for_visibility = name_sort.clone();
    let size_for_visibility = file_size_sort.clone();
    let dimensions_for_visibility = dimensions_sort.clone();
    let group_heading_for_visibility = group_heading.clone();
    let group_none_for_visibility = group_none.clone();
    let group_day_for_visibility = group_day.clone();
    let group_year_for_visibility = group_year.clone();
    let group_month_for_visibility = group_month.clone();
    sort_popover.connect_visible_notify(move |popover| {
        if !popover.is_visible() {
            return;
        }
        let available = group_by_applies(filter_for_group_controls.get());
        group_none_for_visibility.set_sensitive(available);
        group_day_for_visibility.set_sensitive(available);
        group_month_for_visibility.set_sensitive(available);
        group_year_for_visibility.set_sensitive(available);
        let level = front_for_visibility.date_browser();
        let browsing = level != DateBrowserLevel::Off;
        let overview = level == DateBrowserLevel::Overview;
        for widget in [
            sort_heading_for_visibility.upcast_ref::<gtk::Widget>(),
            date_taken_for_visibility.upcast_ref(), date_added_for_visibility.upcast_ref(),
            rating_for_visibility.upcast_ref(), name_for_visibility.upcast_ref(),
            size_for_visibility.upcast_ref(), dimensions_for_visibility.upcast_ref(),
            group_heading_for_visibility.upcast_ref(), group_none_for_visibility.upcast_ref(),
            group_day_for_visibility.upcast_ref(), group_month_for_visibility.upcast_ref(),
        ] { widget.set_visible(!overview); }
        group_heading_for_visibility.set_visible(!browsing);
        group_none_for_visibility.set_visible(!browsing);
        group_day_for_visibility.set_visible(!browsing);
        group_month_for_visibility.set_visible(!browsing);
        group_year_for_visibility.set_visible(!browsing);
        date_edited_for_visibility.set_visible(
            !overview && photo_sort::offers(filter_for_group_controls.get(), SortField::DateEdited),
        );
    });

    sort_popover.set_parent(&sort_button);
    {
        let front = front.clone();
        let filter = filter.clone();
        let descending = descending_sort.clone();
        let ascending = ascending_sort.clone();
        let popover = sort_popover.clone();
        sort_button.connect_clicked(move |_| {
            if front.date_browser() == DateBrowserLevel::Overview
                && filter.get() == sidebar::SidebarFilter::All {
                if descending.is_active() { ascending.set_active(true); }
                else { descending.set_active(true); }
            } else if popover.is_visible() {
                popover.popdown();
            } else {
                popover.popup();
            }
        });
    }

    // Keep rating filtering independent from sorting. The filtered subset can
    // still be sorted by Date, Rating, Name, Size, or Dimensions.
    let rating_filter_button = gtk::MenuButton::new();
    rating_filter_button.set_icon_name(rating_filter.get().icon());
    // The sidebar rating destinations ignore this filter, so the button is
    // insensitive there and its tooltip says why.
    let sync_rating_filter_scope: Rc<dyn Fn()> = {
        let button = rating_filter_button.clone();
        let filter = filter.clone();
        let rating_filter = rating_filter.clone();
        Rc::new(move || {
            let collection = filter.get();
            button.set_sensitive(toolbar_rating_applies(collection));
            button.set_tooltip_text(Some(rating_filter_tooltip(collection, rating_filter.get())));
        })
    };
    // The Sort menu shows the destination's saved sort (History keeps its
    // own) and the Group by in use; the radios follow without counting as
    // the user's choice. Always all of them: after a library switch the
    // values are already the new ones while the menu still shows the old.
    let sync_view_sort: Rc<dyn Fn()> = {
        let filter = filter.clone();
        let connection = connection.clone();
        let sort = sort.clone();
        let sort_field_buttons = sort_field_buttons.clone();
        let ascending = ascending_sort.clone();
        let descending = descending_sort.clone();
        let sort_icon = sort_icon.clone();
        let syncing = syncing_sort.clone();
        let group_mode = group_mode.clone();
        let group_buttons = group_buttons.clone();
        Rc::new(move || {
            let saved = saved_sort(&connection.borrow(), filter.get());
            sort.set(saved);
            syncing.set(true);
            for (field, radio) in sort_field_buttons.iter() {
                if *field == saved.field {
                    radio.set_active(true);
                }
            }
            match saved.direction {
                SortDirection::Ascending => ascending.set_active(true),
                SortDirection::Descending => descending.set_active(true),
            }
            let grouped = group_by_applies(filter.get());
            for (mode, radio) in group_buttons.iter() {
                radio.set_sensitive(grouped);
                if *mode == group_mode.get() {
                    radio.set_active(true);
                }
            }
            syncing.set(false);
            sort_icon.set_icon_name(Some(match saved.direction {
                SortDirection::Ascending => icons::SORT_ASCENDING,
                SortDirection::Descending => icons::SORT_DESCENDING,
            }));
        })
    };
    sync_rating_filter_scope();
    toolbar_destination_slot.replace(Some(Rc::new(move || {
        sync_rating_filter_scope();
        sync_view_sort();
    })));

    let rating_filter_popover = gtk::Popover::new();
    let rating_filter_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    rating_filter_box.add_css_class("rating-filter-popover-content");
    rating_filter_box.set_margin_top(8);
    rating_filter_box.set_margin_bottom(8);
    rating_filter_box.set_margin_start(8);
    rating_filter_box.set_margin_end(8);

    let rating_filter_heading = gtk::Label::new(Some("Filter photos"));
    rating_filter_heading.set_xalign(0.0);
    rating_filter_heading.add_css_class("heading");
    rating_filter_box.append(&rating_filter_heading);

    // One check per menu entry; the Files entries come from their table.
    let rating_checks: Rc<Vec<(RatingFilter, gtk::CheckButton)>> = Rc::new(
        rating_menu()
            .into_iter()
            .map(|(value, label)| (value, gtk::CheckButton::with_label(label)))
            .collect(),
    );
    let rating_clear = rating_checks[0].1.clone();
    for (_, button) in rating_checks.iter().skip(1) {
        button.set_group(Some(&rating_clear));
    }
    if let Some((_, button)) = rating_checks.iter().find(|(value, _)| *value == rating_filter.get()) {
        button.set_active(true);
    }
    for (_, button) in rating_checks.iter() {
        rating_filter_box.append(button);
    }

    // What the open destination shows was narrowed or widened: the Albums
    // page counts again (on a worker), any other gallery is read again.
    let browse_changed: Rc<dyn Fn()> = {
        let connection = connection.clone();
        let filter = filter.clone();
        let search = search_text.clone();
        let sort = sort.clone();
        let gallery = gallery.clone();
        let album_list = album_list.clone();
        let viewer_follows = viewer_follows_gallery.clone();
        Rc::new(move || {
            if filter.get() == sidebar::SidebarFilter::Albums {
                album_list.changed(AlbumChange::BrowseChanged);
                return;
            }
            refresh_grid_preserving_folder_viewport(
                &connection,
                filter.get(),
                &search.borrow(),
                sort.get(),
                &gallery,
            );
            viewer_follows();
        })
    };
    let connect_rating_filter = |button: &gtk::CheckButton, value: RatingFilter| {
        let exit_browser = discard_date_browser.clone();
        let rating_filter = rating_filter.clone();
        let rating_filter_button = rating_filter_button.clone();
        let connection = connection.clone();
        let filter = filter.clone();
        let browse_changed = browse_changed.clone();
        button.connect_toggled(move |button| {
            if !button.is_active() {
                return;
            }
            exit_browser();
            rating_filter.set(value);
            rating_filter_button.set_icon_name(value.icon());
            rating_filter_button.set_tooltip_text(Some(rating_filter_tooltip(filter.get(), value)));
            if let Err(error) =
                db::set_setting(&connection.borrow(), RATING_FILTER_SETTING_KEY, value.key())
            {
                eprintln!("Could not save photo rating filter: {error}");
            }
            browse_changed();
        });
    };
    for (value, button) in rating_checks.iter() {
        connect_rating_filter(button, *value);
    }

    rating_filter_popover.set_child(Some(&rating_filter_box));
    rating_filter_button.set_popover(Some(&rating_filter_popover));

    let metadata_panel = metadata_panel::MetadataPanel::new(
        connection.clone(),
        {
            let connection = connection.clone();
            let filter = filter.clone();
            let search = search_text.clone();
            // The panel's facets and photo count browse what the grid shows.
            Rc::new(move || browse_scope(&connection.borrow(), filter.get(), &search.borrow()))
        },
        {
            let filter = filter.clone();
            let gallery = gallery.clone();
            let navigate = library_navigation_slot.clone();
            let browse_changed = browse_changed.clone();
            Rc::new(move || {
                gallery.folder_stream_event(StreamEvent::Reloaded);
                if matches!(
                    filter.get(),
                    sidebar::SidebarFilter::Library | sidebar::SidebarFilter::Collages
                ) {
                    if let Some(navigate) = navigate.borrow().as_ref() {
                        navigate(sidebar::SidebarFilter::All);
                    }
                } else {
                    browse_changed();
                }
            })
        },
        {
            // The panel picks a typed choice; every choice has a check.
            let rating_checks = rating_checks.clone();
            Rc::new(move |choice| {
                if let Some((_, check)) = rating_checks.iter().find(|(value, _)| *value == choice) {
                    check.set_active(true);
                }
            })
        },
    );
    // The header tools are toolbar actions like the bottom InfoBar's
    // (`crate::toolbar_action`): one geometry, one gap.
    let header_tools = crate::toolbar_action::row();
    header_tools.add_css_class("pic-header-tools");
    header_tools.set_margin_end(6);
    crate::toolbar_action::adopt(&sort_button, "Sort");
    crate::toolbar_action::adopt(&rating_filter_button, "Rating filter");
    // Focus mode: dims every photo but the one under the pointer or the
    // single selection. It belongs to All Photos, so it shares the date
    // browser's visibility gate (set wherever the view changes).
    let focus_mode_button = crate::toolbar_action::toggle(
        icons::FOCUS_MODE,
        "Focus mode",
        "Focus mode",
    );
    focus_mode_button.set_active(
        crate::settings::saved_bool(&connection.borrow(), db::FOCUS_MODE_SETTING_KEY)
            .unwrap_or(false),
    );
    focus_mode_button.set_visible(date_browser_button.get_visible());
    grid::set_focus_mode_enabled(focus_mode_button.is_active());
    grid::set_focus_mode_in_scope(date_browser_button.get_visible());
    {
        let focus_mode_button = focus_mode_button.downgrade();
        date_browser_button.connect_visible_notify(move |date_button| {
            let in_scope = date_button.get_visible();
            if let Some(button) = focus_mode_button.upgrade() {
                button.set_visible(in_scope);
            }
            grid::set_focus_mode_in_scope(in_scope);
        });
    }
    {
        let connection = connection.clone();
        let gallery = gallery.clone();
        focus_mode_button.connect_toggled(move |button| {
            let enabled = button.is_active();
            if enabled {
                // Start lit on the selected photo; with none, dimming waits
                // for the pointer.
                grid::set_focus_mode_lit(gallery.selected_photo_ids(None).first().copied());
            }
            grid::set_focus_mode_enabled(enabled);
            if let Err(error) = db::set_setting(
                &connection.borrow(),
                db::FOCUS_MODE_SETTING_KEY,
                if enabled { "true" } else { "false" },
            ) {
                eprintln!("Could not save focus mode setting: {error}");
            }
        });
    }
    header_tools.append(&focus_mode_button);
    header_tools.append(&date_browser_button);
    let date_sort_separator = gtk::Separator::new(gtk::Orientation::Vertical);
    date_sort_separator.add_css_class("infobar-group-separator");
    date_sort_separator.set_valign(gtk::Align::Center);
    date_sort_separator.set_height_request(24);
    header_tools.append(&date_sort_separator);
    header_tools.append(&sort_button);
    header_tools.append(&metadata_panel.button);
    header_tools.append(&rating_filter_button);
    let rating_view_separator = gtk::Separator::new(gtk::Orientation::Vertical);
    rating_view_separator.add_css_class("infobar-group-separator");
    rating_view_separator.set_valign(gtk::Align::Center);
    rating_view_separator.set_height_request(24);
    header_tools.append(&rating_view_separator);
    header_tools.append(&info.view_toggle);
    info.append_menu_action(&settings, "Appearance");
    let screensaver = gtk::Button::from_icon_name(icons::SCREENSAVER);
    screensaver.set_tooltip_text(Some("Screensaver"));
    screensaver.add_css_class("flat");
    info.append_utility(&screensaver, "Screensaver");
    let parent_for_screensaver = window.downgrade();
    let connection_for_screensaver = connection.clone();
    let gallery_for_screensaver = gallery.clone();
    let theme_for_screensaver = theme_engine.clone();
    screensaver.connect_clicked(move |_| {
        if let Some(window) = parent_for_screensaver.upgrade() {
            // Take a snapshot when Play is pressed, not when the toolbar is
            // created. Preserve the actual selection without silently adding
            // the most recently activated photo as a fallback.
            let ids = gallery_for_screensaver.selected_photo_ids(None);
            crate::screensaver::open(&window, connection_for_screensaver.clone(), ids, theme_for_screensaver.active_features().own_screensaver_style);
        }
    });
    right_header.pack_end(&header_tools);
    // Narrow windows: once the header bar reaches its minimum width, move
    // the header tools into a menu one at a time (least important first),
    // then let Search shrink, so the header never stops the window shrinking.
    // Each tool keeps its own handlers, popovers and Top-bar visibility.
    {
        let header_overflow =
            crate::toolbar_action::menu(icons::MORE, "More tools", "More tools");
        header_overflow.set_visible(false);
        let overflow_popover = gtk::Popover::new();
        overflow_popover.set_cascade_popdown(true);
        let overflow_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        overflow_box.set_margin_top(6);
        overflow_box.set_margin_bottom(6);
        overflow_box.set_margin_start(8);
        overflow_box.set_margin_end(8);
        overflow_popover.set_child(Some(&overflow_box));
        header_overflow.set_popover(Some(&overflow_popover));
        right_header.pack_end(&header_overflow);
        let immersive_tools_separator = gtk::Separator::new(gtk::Orientation::Vertical);
        immersive_tools_separator.add_css_class("infobar-group-separator");
        immersive_tools_separator.set_valign(gtk::Align::Center);
        immersive_tools_separator.set_height_request(24);
        right_header.pack_end(&immersive_tools_separator);
        // Header order, left to right.
        let tools: Vec<(gtk::Widget, gtk::Box)> = [
            (focus_mode_button.clone().upcast::<gtk::Widget>(), "Focus mode"),
            (date_browser_button.clone().upcast(), "Date browser"),
            (sort_button.clone().upcast(), "Sort photos"),
            (metadata_panel.button.clone().upcast(), "Photo filters"),
            (rating_filter_button.clone().upcast(), "Filter by rating"),
            (info.view_toggle.clone().upcast(), "Photo view"),
        ]
        .into_iter()
        .map(|(tool, title)| {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.set_height_request(34);
            let label = gtk::Label::new(Some(title));
            label.set_xalign(0.0);
            label.set_hexpand(true);
            row.append(&label);
            row.set_visible(false);
            overflow_box.append(&row);
            (tool, row)
        })
        .collect();
        // Least important first; Photo filters stays longest.
        const SQUEEZE_ORDER: [usize; 6] = [0, 1, 5, 2, 4, 3];
        const SPARE: i32 = 24;
        const SEARCH_WIDE: i32 = 180;
        const SEARCH_NARROW: i32 = 96;
        let squeezed = Cell::new(0usize);
        let search_narrow = Cell::new(false);
        let search_slot = search_entry_slot.clone();
        crate::frame_watch::watch(&right_header, move |header, _| {
            // Rows follow their tool's own visibility (Top-bar choices, the
            // date browser's filter gate) while the tool sits in the menu.
            for (tool, row) in &tools {
                let in_menu = tool.parent().as_ref() == Some(row.upcast_ref());
                row.set_visible(in_menu && tool.get_visible());
            }
            let in_bar = |tool: &gtk::Widget| {
                tool.get_visible()
                    && tool.parent().as_ref() == Some(header_tools.upcast_ref())
            };
            rating_view_separator.set_visible(in_bar(&tools[4].0) && in_bar(&tools[5].0));
            date_sort_separator.set_visible(
                in_bar(&tools[2].0) && (in_bar(&tools[0].0) || in_bar(&tools[1].0)),
            );
            immersive_tools_separator.set_visible(tools.iter().any(|(tool, _)| in_bar(tool)));
            let width = header.width();
            if width <= 0 || header_overflow.is_active() {
                return glib::ControlFlow::Continue;
            }
            let order = SQUEEZE_ORDER
                .iter()
                .copied()
                .filter(|&index| tools[index].0.get_visible())
                .collect::<Vec<_>>();
            let tool_width = |index: usize| {
                tools[index].0.measure(gtk::Orientation::Horizontal, -1).0 + crate::toolbar_action::SPACING
            };
            let mut count = squeezed.get().min(order.len());
            let mut narrow = search_narrow.get();
            let mut spare = width - header.measure(gtk::Orientation::Horizontal, -1).0;
            // The menu button itself costs about one tool once it appears.
            let menu_cost = if count == 0 { header_overflow.measure(gtk::Orientation::Horizontal, -1).0.max(34) } else { 0 };
            while spare < SPARE {
                if count < order.len() {
                    spare += tool_width(order[count]) - if count == 0 { menu_cost } else { 0 };
                    count += 1;
                } else if !narrow {
                    spare += SEARCH_WIDE - SEARCH_NARROW;
                    narrow = true;
                } else {
                    break;
                }
            }
            // Give space back in reverse: Search first, then the tools.
            loop {
                if narrow {
                    if spare < SEARCH_WIDE - SEARCH_NARROW + 2 * SPARE {
                        break;
                    }
                    spare -= SEARCH_WIDE - SEARCH_NARROW;
                    narrow = false;
                } else if count > 0 {
                    let refund = if count == 1 { menu_cost.max(34) } else { 0 };
                    let needed = tool_width(order[count - 1]) - refund;
                    if spare < needed + 2 * SPARE {
                        break;
                    }
                    spare -= needed;
                    count -= 1;
                } else {
                    break;
                }
            }
            if narrow != search_narrow.replace(narrow) {
                let request = if narrow { SEARCH_NARROW } else { SEARCH_WIDE };
                if let Some(search) = search_slot.borrow().as_ref() {
                    search.set_size_request(request, -1);
                    // width-chars, not the size request, sets the text's
                    // minimum; 18 chars alone hold Search at ~208 px.
                    search.set_width_chars(if narrow { 4 } else { 18 });
                    if let Some(area) = search.parent() {
                        area.set_size_request(request, -1);
                        if narrow {
                            area.add_css_class("search-narrow");
                        } else {
                            area.remove_css_class("search-narrow");
                        }
                    }
                }
            }
            if count != squeezed.replace(count) {
                let out = &order[..count];
                let mut previous: Option<gtk::Widget> = None;
                for (index, (tool, row)) in tools.iter().enumerate() {
                    let in_bar = tool.parent().as_ref() == Some(header_tools.upcast_ref());
                    if out.contains(&index) {
                        if in_bar {
                            header_tools.remove(tool);
                            row.append(tool);
                        }
                    } else {
                        if !in_bar {
                            row.remove(tool);
                            header_tools.insert_child_after(tool, previous.as_ref());
                        }
                        header_tools.reorder_child_after(tool, previous.as_ref());
                        previous = Some(tool.clone());
                    }
                }
                if in_bar(&tools[4].0) {
                    header_tools.reorder_child_after(&rating_view_separator, Some(&tools[4].0));
                }
                if in_bar(&tools[2].0) {
                    // Directly before Sort photos, whatever stays to its left.
                    let before_sort = tools[2]
                        .0
                        .prev_sibling()
                        .filter(|widget| widget != date_sort_separator.upcast_ref::<gtk::Widget>());
                    header_tools.reorder_child_after(&date_sort_separator, before_sort.as_ref());
                }
                header_overflow.set_visible(count > 0);
            }
            rating_view_separator.set_visible(in_bar(&tools[4].0) && in_bar(&tools[5].0));
            date_sort_separator.set_visible(
                in_bar(&tools[2].0) && (in_bar(&tools[0].0) || in_bar(&tools[1].0)),
            );
            immersive_tools_separator.set_visible(tools.iter().any(|(tool, _)| in_bar(tool)));
            glib::ControlFlow::Continue
        });
    }
    info.append_menu_action(&refresh, "Refresh library");
    let help = gtk::Button::builder()
        .icon_name(icons::HELP)
        .tooltip_text("Help")
        .action_name("win.getting-started")
        .build();
    help.update_property(&[gtk::accessible::Property::Label("Help")]);
    help.add_css_class("flat");
    info.append_menu_action(&help, "Help");
    // Libraries: one click lists every registered library and switches to
    // the chosen one through the same switcher as Settings → Database.
    let libraries = gtk::Button::from_icon_name(icons::LIBRARIES);
    libraries.set_tooltip_text(Some("Switch library"));
    libraries.update_property(&[gtk::accessible::Property::Label("Libraries")]);
    libraries.add_css_class("flat");
    info.append_bar_action(&libraries, "Libraries");
    {
        let info = info.clone();
        let window = window.downgrade();
        let switch_library_slot = switch_library_slot.clone();
        let present_settings = present_settings.clone();
        libraries.connect_clicked(move |button| {
            let button = button.clone();
            let info = info.clone();
            let window = window.clone();
            let switch_library_slot = switch_library_slot.clone();
            let present_settings = present_settings.clone();
            // Let the drawer finish closing before anchoring to it.
            glib::idle_add_local_once(move || {
                let anchor = info.action_anchor(&button);
                let popover = gtk::Popover::new();
                popover.add_css_class("library-switcher-popover");
                popover.set_position(gtk::PositionType::Top);
                let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
                list.set_margin_top(6);
                list.set_margin_bottom(6);
                list.set_margin_start(6);
                list.set_margin_end(6);
                let heading = gtk::Label::new(Some("Libraries"));
                heading.set_xalign(0.0);
                heading.set_margin_start(6);
                heading.set_margin_bottom(4);
                heading.add_css_class("heading");
                list.append(&heading);
                // A long registry scrolls: GTK closes a popover that cannot
                // get its minimum height above the InfoBar.
                let rows = gtk::Box::new(gtk::Orientation::Vertical, 2);
                let scroll = gtk::ScrolledWindow::new();
                scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
                scroll.set_propagate_natural_width(true);
                scroll.set_propagate_natural_height(true);
                scroll.set_max_content_height(360);
                scroll.set_child(Some(&rows));
                list.append(&scroll);
                let active_id = db::active_library().ok().map(|library| library.id);
                match db::known_libraries() {
                    Ok(known) => {
                        let known = crate::settings::library_manager::switcher_entries(
                            known,
                            active_id.as_deref(),
                        );
                        for library in known {
                            let current = active_id.as_deref() == Some(library.id.as_str());
                            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                            let check = gtk::Image::from_icon_name("object-select-symbolic");
                            check.set_opacity(if current { 1.0 } else { 0.0 });
                            row.append(&check);
                            let labels = gtk::Box::new(gtk::Orientation::Vertical, 0);
                            let name = gtk::Label::new(Some(&library.name));
                            name.set_xalign(0.0);
                            name.set_max_width_chars(36);
                            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                            labels.append(&name);
                            if !library.description.is_empty() {
                                let description = gtk::Label::new(Some(&library.description));
                                description.set_xalign(0.0);
                                description.set_max_width_chars(36);
                                description.set_ellipsize(gtk::pango::EllipsizeMode::End);
                                description.add_css_class("dim-label");
                                description.add_css_class("caption");
                                labels.append(&description);
                            }
                            row.append(&labels);
                            let entry = gtk::Button::new();
                            entry.set_has_frame(false);
                            entry.set_child(Some(&row));
                            entry.set_tooltip_text(Some(&library.path.display().to_string()));
                            if current {
                                entry.update_property(&[gtk::accessible::Property::Label(
                                    &format!("{} (current library)", library.name),
                                )]);
                            } else {
                                let id = library.id.clone();
                                let popover = popover.downgrade();
                                let window = window.clone();
                                let switch_library_slot = switch_library_slot.clone();
                                entry.connect_clicked(move |_| {
                                    if let Some(popover) = popover.upgrade() {
                                        popover.popdown();
                                    }
                                    let switch = switch_library_slot.borrow().clone();
                                    let result = match switch {
                                        Some(switch) => switch(&id),
                                        None => Err("library switcher is not ready".to_owned()),
                                    };
                                    if let Err(error) = result {
                                        if let Some(window) = window.upgrade() {
                                            show_error(
                                                window.upcast_ref(),
                                                "Could not switch library",
                                                &error,
                                            );
                                        }
                                    }
                                });
                            }
                            rows.append(&entry);
                        }
                    }
                    Err(error) => {
                        let label = gtk::Label::new(Some(&format!("Could not list libraries: {error:#}")));
                        label.set_wrap(true);
                        label.add_css_class("dim-label");
                        rows.append(&label);
                    }
                }
                list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                let manage = gtk::Button::with_label("Manage Libraries…");
                manage.set_has_frame(false);
                if let Some(label) = manage.child().and_downcast::<gtk::Label>() {
                    label.set_xalign(0.0);
                }
                {
                    let popover = popover.downgrade();
                    let present_settings = present_settings.clone();
                    manage.connect_clicked(move |_| {
                        if let Some(popover) = popover.upgrade() {
                            popover.popdown();
                        }
                        present_settings(Some("database"));
                    });
                }
                list.append(&manage);
                popover.set_child(Some(&list));
                popover.set_parent(&anchor);
                popover.connect_closed(|popover| {
                    let popover = popover.clone();
                    glib::idle_add_local_once(move || popover.unparent());
                });
                popover.popup();
            });
        });
    }
    for (id, title, widget) in [
        ("sort", "Sort photos", sort_button.clone().upcast::<gtk::Widget>()),
        ("metadata_filter", "Photo filters", metadata_panel.button.clone().upcast()),
        ("rating_filter", "Filter by rating", rating_filter_button.clone().upcast()),
        ("view", "Photo view", info.view_toggle.clone().upcast()),
    ] {
        menu_controls.register(&connection.borrow(), "Top bar", id, title, &widget);
    }
    // The Library home is an index page, not a photo browsing surface. Keep
    // its sort, filter and photo-layout controls out of the header and More
    // menu; MenuControls still enforces each user's visibility preference.
    let sync_photo_browsing_controls = {
        let front = front.clone();
        let controls = [
            rating_filter_button.clone().upcast::<gtk::Widget>().downgrade(),
            sort_button.clone().upcast::<gtk::Widget>().downgrade(),
            info.view_toggle.clone().upcast::<gtk::Widget>().downgrade(),
        ];
        Rc::new(move || {
            let shown = front.current() != Front::LibraryHome;
            for control in &controls {
                if let Some(control) = control.upgrade() {
                    control.set_visible(shown);
                }
            }
        })
    };
    sync_photo_browsing_controls();
    front.connect_changed(move |_| sync_photo_browsing_controls());

    for (id, title, widget) in [
        ("zoom", "Thumbnail zoom", info.grid_zoom.clone().upcast::<gtk::Widget>()),
        ("favorite", "Favourites", info.favorite.clone().upcast()),
        ("rating", "Photo rating", info.rating.clone().upcast()),
        ("edit", "Photo editor", info.edit.clone().upcast()),
        ("draw", "Draw", info.draw.clone().upcast()),
        ("collage", "Collage", info.collage.clone().upcast()),
        ("album", "Add to Album", info.add_to_album.clone().upcast()),
        ("actual_size", "100% zoom", info.one_to_one.clone().upcast()),
        ("rotate", "Rotate", info.rotate.clone().upcast()),
        ("export", "Export", info.export.clone().upcast()),
        ("import", "Import from camera or SD card", info.import_photos.clone().upcast()),
        ("print", "Print", info.print.clone().upcast()),
        ("screensaver", "Screensaver", screensaver.clone().upcast()),
        ("appearance", "Appearance", settings.clone().upcast()),
        ("refresh", "Refresh library", refresh.clone().upcast()),
        ("help", "Help", help.clone().upcast()),
        ("libraries", "Libraries", libraries.clone().upcast()),
    ] {
        menu_controls.register(&connection.borrow(), "Info card", id, title, &widget);
    }


    (refresh, metadata_panel)
}
