//! Sidebar rows and section headings: icon slots, count columns, filter and
//! album rows, the collapsible heading and its action buttons.

use super::*;

pub(super) fn sidebar_icon_slot(icon_name: &str) -> gtk::Box {
    sidebar_icon_slot_with_size(icon_name, SIDEBAR_NAVIGATION_GLYPH_SIZE)
}

fn sidebar_icon_slot_with_size(icon_name: &str, icon_size: i32) -> gtk::Box {
    let slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    slot.add_css_class("sidebar-icon-slot");
    slot.set_size_request(SIDEBAR_ICON_SIZE, SIDEBAR_ICON_SIZE);
    slot.set_halign(gtk::Align::Center);
    slot.set_valign(gtk::Align::Center);

    let icon = gtk::Image::from_icon_name(icon_name);
    icon.set_pixel_size(icon_size);
    icon.set_halign(gtk::Align::Start);
    icon.set_valign(gtk::Align::Center);
    icon.add_css_class("sidebar-navigation-icon");
    slot.append(&icon);
    slot
}

pub(super) fn sidebar_leading_slot() -> gtk::Box {
    let slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    slot.add_css_class("sidebar-leading-slot");
    slot.set_size_request(SIDEBAR_DISCLOSURE_SLOT, SIDEBAR_ICON_SIZE);
    slot.set_valign(gtk::Align::Center);
    slot
}

pub(super) fn sidebar_count_column(
    count: Option<i64>,
    warning: Option<gtk::Button>,
) -> (gtk::Box, Option<gtk::Label>) {
    let trailing = gtk::Box::new(gtk::Orientation::Horizontal, SIDEBAR_COUNT_WARNING_SPACING);
    trailing.set_valign(gtk::Align::Center);
    trailing.add_css_class("sidebar-row-trailing");
    // Warnings sit before the count so the numbers stay right-aligned.
    // Online folders and normal navigation rows need no warning slot.
    if let Some(warning) = warning {
        trailing.append(&warning);
    }

    let count_label = if let Some(count) = count {
        let count_label = gtk::Label::new(Some(&format_count(count)));
        count_label.set_width_request(SIDEBAR_COUNT_WIDTH);
        count_label.set_xalign(1.0);
        count_label.set_valign(gtk::Align::Center);
        count_label.add_css_class("dim-label");
        count_label.add_css_class("sidebar-count");
        trailing.append(&count_label);
        Some(count_label)
    } else {
        None
    };
    (trailing, count_label)
}

pub(super) fn append_filter(
    list: &gtk::ListBox,
    icon_name: &str,
    title: &str,
    subtitle: Option<&str>,
    count: Option<i64>,
    filter: SidebarFilter,
    offline: bool,
    on_unavailable: &Rc<dyn Fn()>,
) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.add_css_class("sidebar-navigation-row");
    row.set_margin_top(SIDEBAR_ROW_MARGIN_Y);
    row.set_margin_bottom(SIDEBAR_ROW_MARGIN_Y);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, SIDEBAR_ITEM_SPACING);
    content.add_css_class("sidebar-row-content");
    content.set_margin_top(SIDEBAR_ROW_PADDING_Y);
    content.set_margin_bottom(SIDEBAR_ROW_PADDING_Y);
    content.set_margin_start(SIDEBAR_ALIGNMENT_INSET);
    content.set_margin_end(SIDEBAR_CONTENT_INSET);
    content.append(&sidebar_icon_slot(icon_name));
    let labels = gtk::Box::new(gtk::Orientation::Vertical, 1);
    let title_label = gtk::Label::new(Some(title));
    title_label.set_xalign(0.0);
    title_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    labels.append(&title_label);
    if let Some(subtitle) = subtitle {
        let subtitle_label = gtk::Label::new(Some(subtitle));
        subtitle_label.set_xalign(0.0);
        subtitle_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        subtitle_label.add_css_class("dim-label");
        labels.append(&subtitle_label);
    }
    labels.set_hexpand(true);
    labels.set_valign(gtk::Align::Center);
    content.append(&labels);

    let warning = if offline {
        let warning = gtk::Button::with_label("!");
        warning.add_css_class("sidebar-offline-badge");
        warning.set_halign(gtk::Align::Center);
        warning.set_valign(gtk::Align::Center);
        warning.set_size_request(SIDEBAR_WARNING_WIDTH, SIDEBAR_WARNING_WIDTH);
        warning.set_tooltip_text(Some("Source folder unavailable"));
        let on_unavailable = on_unavailable.clone();
        warning.connect_clicked(move |_| (on_unavailable)());
        Some(warning)
    } else {
        None
    };
    if count.is_some() || warning.is_some() {
        let (trailing, count_label) = sidebar_count_column(count, warning);
        content.append(&trailing);
        if let Some(count_label) = count_label {
            unsafe {
                row.set_data(FILTER_COUNT_LABEL_KEY, count_label);
            }
        }
    }
    row.set_child(Some(&content));
    unsafe {
        row.set_data("picasa-filter", filter);
    }
    list.append(&row);
    row
}

pub(super) fn append_album_filter(list: &gtk::ListBox, album: &Album, on_delete: &Rc<dyn Fn(i64)>) {
    let no_unavailable_action: Rc<dyn Fn()> = Rc::new(|| {});
    let row = append_filter(
        list,
        if album.is_smart() {
            smart_album_icon_name()
        } else {
            album_icon_name()
        },
        &album.name,
        None,
        Some(album.photo_count),
        SidebarFilter::Album(album.id),
        false,
        &no_unavailable_action,
    );
    if !album.is_smart() {
        unsafe { row.set_data(super::photo_drop::TAKES_PHOTOS_KEY, true) };
    }
    if album.is_smart() {
        row.add_css_class("smart-album-row");
        row.set_tooltip_text(Some("Smart Album"));
    }
    // PIC's own albums (Library Hero) cannot be deleted, so have no menu.
    if album.is_system() {
        row.set_tooltip_text(Some("Featured photos on Home"));
        return;
    }
    let album_id = album.id;
    let smart = album.is_smart();
    let on_delete = on_delete.clone();
    attach_row_menu(&row, move |popover| {
        let delete = gtk::Button::with_label("Delete Album");
        delete.add_css_class("flat");
        delete.add_css_class("destructive-action");
        let on_delete = on_delete.clone();
        let popover_for_delete = popover.clone();
        delete.connect_clicked(move |_| {
            popover_for_delete.popdown();
            on_delete(album_id);
        });
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let rename = gtk::Button::with_label("Rename Album…");
        rename.add_css_class("flat");
        rename.add_css_class("rename-album-action");
        let popover_for_rename = popover.clone();
        rename.connect_clicked(move |button| {
            // Activate before closing: a closed menu leaves the window.
            let _ = button.activate_action(RENAME_ALBUM_ACTION, Some(&album_id.to_variant()));
            popover_for_rename.popdown();
        });
        menu.append(&rename);
        if smart {
            let edit = gtk::Button::with_label("Edit Rules…");
            edit.add_css_class("flat");
            edit.add_css_class("edit-album-rules-action");
            edit.set_action_name(Some(EDIT_ALBUM_RULES_ACTION));
            edit.set_action_target_value(Some(&album_id.to_variant()));
            let popover_for_edit = popover.clone();
            edit.connect_clicked(move |_| popover_for_edit.popdown());
            menu.append(&edit);
        }
        let export = gtk::Button::with_label("Export Album…");
        export.add_css_class("flat");
        export.add_css_class("export-album-action");
        let popover_for_export = popover.clone();
        export.connect_clicked(move |button| {
            let _ = button.activate_action(EXPORT_ALBUM_ACTION, Some(&album_id.to_variant()));
            popover_for_export.popdown();
        });
        menu.append(&export);
        menu.append(&delete);
        if smart {
            let delete_all = gtk::Button::with_label("Delete Smart Albums…");
            delete_all.add_css_class("flat");
            delete_all.add_css_class("destructive-action");
            delete_all.add_css_class("delete-rule-albums-action");
            let popover_for_all = popover.clone();
            delete_all.connect_clicked(move |button| {
                let _ =
                    button.activate_action(DELETE_RULE_ALBUMS_ACTION, Some(&album_id.to_variant()));
                popover_for_all.popdown();
            });
            menu.append(&delete_all);
        }
        popover.set_child(Some(&menu));
    });
}

/// Opens a row's menu: at a point of the row, or under it for the keyboard.
pub(super) type RowMenu = Rc<dyn Fn(Option<(f64, f64)>)>;
pub(super) const ROW_MENU_KEY: &str = "picasa-row-menu";

/// Give a sidebar row its menu, built by `fill` each time it opens: right
/// click opens it at the pointer, Menu or Shift+F10 on the focused row.
pub(super) fn attach_row_menu(row: &gtk::ListBoxRow, fill: impl Fn(&gtk::Popover) + 'static) {
    let weak = row.downgrade();
    let open: RowMenu = Rc::new(move |point| {
        let Some(row) = weak.upgrade() else {
            return;
        };
        let popover = gtk::Popover::new();
        popover.set_has_arrow(false);
        fill(&popover);
        popover.set_parent(&row);
        if let Some((x, y)) = point {
            popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        }
        let row = row.downgrade();
        popover.connect_closed(move |popover| {
            // Back to the row a keyboard user opened it from, before any
            // dialog the chosen item opens takes the focus.
            if let Some(row) = row
                .upgrade()
                .filter(|row| point.is_none() && row.is_mapped())
            {
                row.grab_focus();
            }
            crate::closed_popover::free(popover);
        });
        popover.popup();
    });
    let right_click = gtk::GestureClick::new();
    right_click.set_button(3);
    right_click.connect_pressed({
        let open = open.clone();
        move |gesture, _, x, y| {
            open(Some((x, y)));
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    row.add_controller(right_click);
    unsafe { row.set_data(ROW_MENU_KEY, open) };
}

pub(super) fn set_folder_mode_toggle_presentation(button: &gtk::Button, mode: FolderDisplayMode) {
    match mode {
        FolderDisplayMode::Tree => {
            set_sidebar_action_icon(button, "folder-symbolic");
            button.set_tooltip_text(Some("Show imported folders only"));
        }
        FolderDisplayMode::ImportedOnly => {
            set_sidebar_action_icon(button, "view-list-symbolic");
            button.set_tooltip_text(Some("Show folder tree"));
        }
    }
}

pub(super) fn set_share_mode_toggle_presentation(button: &gtk::Button, tree_mode: bool) {
    if tree_mode {
        set_sidebar_action_icon(button, "folder-symbolic");
        button.set_tooltip_text(Some("Show imported shares only"));
    } else {
        set_sidebar_action_icon(button, "view-list-symbolic");
        button.set_tooltip_text(Some("Show network folder tree"));
    }
}

pub(super) fn collapsible_heading(
    text: &str,
    action: Option<Rc<dyn Fn()>>,
    action_tooltip: &str,
    expanded: bool,
    title_action: Option<Rc<dyn Fn()>>,
) -> (gtk::Box, gtk::Button) {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, SIDEBAR_HEADING_SPACING);
    content.add_css_class("sidebar-section-heading");
    content.set_hexpand(true);
    content.set_margin_start(SIDEBAR_ALIGNMENT_INSET);
    content.set_margin_end(SIDEBAR_CONTENT_INSET);
    content.set_margin_top(SIDEBAR_HEADER_MARGIN_TOP);
    content.set_margin_bottom(SIDEBAR_HEADER_MARGIN_BOTTOM);

    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.add_css_class("sidebar-section-heading-title");
    label.set_valign(gtk::Align::Center);
    if let Some(title_action) = title_action {
        let click = gtk::GestureClick::new();
        // Left button only: the section heading itself carries a right-click
        // Reveal All menu, which must not be swallowed here.
        click.set_button(1);
        click.connect_pressed(move |gesture, _, _, _| {
            title_action();
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
        label.add_controller(click);
    }
    content.append(&label);

    // Keep the disclosure control rightmost. Any section-specific action sits
    // before it, so headings read consistently as: action / + / collapse.
    if let Some(action) = action {
        let add = sidebar_action_button("list-add-symbolic", Some(action_tooltip));
        add.set_focusable(true);
        add.connect_clicked(move |_| action());
        content.append(&add);
    }

    let indicator = sidebar_action_button(
        if expanded {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        },
        Some(if expanded { "Collapse" } else { "Expand" }),
    );
    // Screen readers: "ALBUMS, expanded" instead of an unnamed button.
    indicator.update_property(&[gtk::accessible::Property::Label(text)]);
    set_expanded_state(&indicator, expanded);
    content.append(&indicator);

    (content, indicator)
}

pub(crate) fn sidebar_action_button(icon_name: &str, tooltip: Option<&str>) -> gtk::Button {
    let button = gtk::Button::new();
    let image = gtk::Image::from_icon_name(icon_name);
    image.set_pixel_size(SIDEBAR_ACTION_ICON_SIZE);
    button.set_child(Some(&image));
    button.add_css_class("flat");
    button.add_css_class("sidebar-section-action");
    button.set_valign(gtk::Align::Center);
    button.set_focusable(false);
    button.set_size_request(SIDEBAR_CONTROL_SIZE, SIDEBAR_CONTROL_SIZE);
    button.set_tooltip_text(tooltip);
    button
}

/// Tell screen readers whether a section, or a folder's branch, is open.
pub(super) fn set_expanded_state(widget: &impl IsA<gtk::Accessible>, expanded: bool) {
    widget.update_state(&[gtk::accessible::State::Expanded(Some(expanded))]);
}

/// The disclosure arrows also carry the open or closed state.
pub(super) fn set_sidebar_action_icon(button: &gtk::Button, icon_name: &str) {
    match icon_name {
        "pan-down-symbolic" => set_expanded_state(button, true),
        "pan-end-symbolic" => set_expanded_state(button, false),
        _ => {}
    }
    if let Some(image) = button
        .child()
        .and_then(|child| child.downcast::<gtk::Image>().ok())
    {
        image.set_icon_name(Some(icon_name));
        image.set_pixel_size(SIDEBAR_ACTION_ICON_SIZE);
    }
}

/// Right-click context menu on a section heading: always offer Reveal All.
/// Uses the same Popover + flat-button construction as the folder context menu.
/// Closes on item activation or on any click outside; left-click behaviour is untouched.
pub(super) fn attach_section_context_menu(heading: &gtk::Box, on_reveal: Rc<dyn Fn()>) {
    let heading = heading.clone();
    let heading_for_controller = heading.clone();
    let right_click = gtk::GestureClick::new();
    right_click.set_button(3);
    right_click.connect_pressed(move |gesture, _, x, y| {
        let popover = gtk::Popover::new();
        popover.set_has_arrow(false);
        // Keep the same compact presentation as the disclosure button's tooltip.
        popover.add_css_class("sidebar-section-tooltip-menu");
        popover.set_parent(&heading);
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 6);

        let item = gtk::Button::with_label("Reveal All");
        item.add_css_class("flat");
        item.add_css_class("sidebar-section-tooltip-item");
        let popover_for_reveal = popover.clone();
        let reveal = on_reveal.clone();
        item.connect_clicked(move |_| {
            popover_for_reveal.popdown();
            reveal();
        });
        menu.append(&item);

        popover.set_child(Some(&menu));
        popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.popup();
        gesture.set_state(gtk::EventSequenceState::Claimed);
    });
    heading_for_controller.add_controller(right_click);
}

pub(super) fn format_count(value: i64) -> String {
    let negative = value < 0;
    let digits = value.unsigned_abs().to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    if negative {
        format!("-{grouped}")
    } else {
        grouped
    }
}
