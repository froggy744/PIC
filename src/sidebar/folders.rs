//! The sidebar folder tree: folder and network share rows, branches and their
//! expansion, the folder context menu, and the folder scroll location.

use super::*;

/// Add the folder row immediately when an import starts. The normal refresh
/// remains responsible for counts and ordering once the import completes.
pub fn append_folder(
    scrolled: &gtk::ScrolledWindow,
    folder: &Folder,
    on_unavailable: Rc<dyn Fn()>,
) {
    let Some(state) = sidebar_state(scrolled) else {
        return;
    };
    if crate::db::is_remote_path(&folder.path) {
        let Some(list) = stored_widget::<gtk::ListBox>(scrolled, SHARE_LIST_KEY) else {
            return;
        };
        // Persist additions in the tree cache immediately; coalesce visible
        // rebuilding so a large directory batch produces one sidebar refresh.
        unsafe {
            if let Some(mut cache) = list.data::<Vec<Folder>>("picasa-folder-cache") {
                let folders = cache.as_mut();
                if let Some(existing) = folders.iter_mut().find(|item| item.id == folder.id) {
                    *existing = folder.clone();
                } else {
                    if let Some(parent) = folders
                        .iter_mut()
                        .find(|item| Some(item.id) == folder.parent_id)
                    {
                        parent.subfolder_count += 1;
                    }
                    folders.push(folder.clone());
                }
            } else {
                list.set_data("picasa-folder-cache", vec![folder.clone()]);
            }
            if list
                .data::<bool>("picasa-network-append-scheduled")
                .is_some_and(|flag| *flag.as_ref())
            {
                return;
            }
            list.set_data("picasa-network-append-scheduled", true);
        }
        let sidebar = scrolled.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
            let folders = unsafe {
                list.set_data("picasa-network-append-scheduled", false);
                list.data::<Vec<Folder>>("picasa-folder-cache")
                    .map(|cache| cache.as_ref().clone())
                    .unwrap_or_default()
            };
            refresh_network_shares(&sidebar, &folders, &state, &on_unavailable);
        });
        return;
    }
    let Some(list) = stored_widget::<gtk::ListBox>(scrolled, FOLDER_LIST_KEY) else {
        return;
    };

    // Avoid duplicates while a scan emits FolderStarted events.
    let mut row = list.first_child();
    while let Some(current) = row {
        if let Ok(existing) = current.clone().downcast::<gtk::ListBoxRow>() {
            if let Some(value) = unsafe { existing.data::<SidebarFilter>("picasa-filter") } {
                if unsafe { *value.as_ref() } == SidebarFilter::Folder(folder.id) {
                    return;
                }
            }
        }
        row = current.next_sibling();
    }

    // During progressive import we may not yet have all parent rows. Add the
    // new row as a top-level entry; the next normal refresh rebuilds the exact
    // path hierarchy.
    append_folder_row(&list, folder, 0, false, &state, &on_unavailable);
}

/// Visually track the folder represented by the leading visible photo in the grid.
///
/// This is deliberately separate from ListBox selection: the selected sidebar
/// row continues to describe the active filter (All, Favourites, Album, etc.),
/// while this marker answers "where is the photo I am looking at?".  Because it
/// never selects the row, it cannot trigger the sidebar navigation callback.
pub fn set_scroll_location(scrolled: &gtk::ScrolledWindow, folder_id: Option<i64>) {
    let folder_id = folder_id.filter(|id| *id > 0).unwrap_or_default();
    let previous = unsafe {
        scrolled
            .data::<i64>(SCROLL_LOCATION_FOLDER_KEY)
            .map(|value| *value.as_ref())
            .unwrap_or_default()
    };
    if previous == folder_id {
        return;
    }

    unsafe {
        scrolled.set_data(SCROLL_LOCATION_FOLDER_KEY, folder_id);
    }
    // Coalesce the scroll-follow update into a single idle pass. Rebuilding the
    // sidebar tree when a folder's ancestors expand measured 42-77 ms per folder
    // change, which stalled the scroll frame.
    if SCROLL_LOCATION_SCHEDULED.with(|scheduled| scheduled.replace(true)) {
        return;
    }
    let scrolled = scrolled.clone();
    glib::idle_add_local_once(move || {
        SCROLL_LOCATION_SCHEDULED.with(|scheduled| scheduled.set(false));
        apply_scroll_location(&scrolled);
    });
}

pub(super) fn apply_scroll_location(scrolled: &gtk::ScrolledWindow) {
    let Some(list) = stored_widget::<gtk::ListBox>(scrolled, FOLDER_LIST_KEY) else {
        return;
    };

    clear_scroll_location_rows(&list);

    let folder_id = unsafe {
        scrolled
            .data::<i64>(SCROLL_LOCATION_FOLDER_KEY)
            .map(|value| *value.as_ref())
            .unwrap_or_default()
    };
    if folder_id <= 0 {
        return;
    }

    let folders = unsafe {
        list.data::<Vec<Folder>>("picasa-folder-cache")
            .map(|data| data.as_ref().clone())
            .unwrap_or_default()
    };
    if folders.is_empty() {
        return;
    }

    let Some(state) = sidebar_state(scrolled) else {
        return;
    };
    let mode = state.borrow().folder_display_mode;
    let display_id = match mode {
        FolderDisplayMode::Tree => {
            // Passive scroll-follow must never expand/rebuild the sidebar. If
            // the exact child row is hidden under a collapsed ancestor, mark
            // the nearest ancestor that is already rendered instead.
            if row_for_filter(&list, SidebarFilter::Folder(folder_id)).is_some() {
                Some(folder_id)
            } else {
                folder_ancestor_ids(&folders, folder_id)
                    .into_iter()
                    .find(|ancestor_id| {
                        row_for_filter(&list, SidebarFilter::Folder(*ancestor_id)).is_some()
                    })
            }
        }
        FolderDisplayMode::ImportedOnly => {
            Some(imported_root_for_folder(&folders, folder_id).unwrap_or(folder_id))
        }
    };

    let Some(display_id) = display_id else {
        return;
    };
    let Some(row) = row_for_filter(&list, SidebarFilter::Folder(display_id)) else {
        return;
    };
    row.add_css_class("sidebar-scroll-location");
    scroll_folder_row_into_view(scrolled, &row);
}

fn clear_scroll_location_rows(list: &gtk::ListBox) {
    let mut child = list.first_child();
    while let Some(widget) = child {
        let next = widget.next_sibling();
        if let Ok(row) = widget.downcast::<gtk::ListBoxRow>() {
            row.remove_css_class("sidebar-scroll-location");
        }
        child = next;
    }
}

fn imported_root_for_folder(folders: &[Folder], folder_id: i64) -> Option<i64> {
    let by_id: HashMap<i64, &Folder> = folders.iter().map(|folder| (folder.id, folder)).collect();
    let mut current = Some(folder_id);
    let mut visited = HashSet::new();
    while let Some(id) = current {
        if !visited.insert(id) {
            break;
        }
        let folder = by_id.get(&id)?;
        if folder.imported_root {
            return Some(folder.id);
        }
        current = folder.parent_id;
    }
    None
}

fn folder_ancestor_ids(folders: &[Folder], folder_id: i64) -> Vec<i64> {
    let by_id: HashMap<i64, &Folder> = folders.iter().map(|folder| (folder.id, folder)).collect();
    let mut result = Vec::new();
    let mut current = by_id.get(&folder_id).and_then(|folder| folder.parent_id);
    let mut visited = HashSet::new();
    while let Some(id) = current {
        if !visited.insert(id) {
            break;
        }
        result.push(id);
        current = by_id.get(&id).and_then(|folder| folder.parent_id);
    }
    result
}

fn scroll_folder_row_into_view(scrolled: &gtk::ScrolledWindow, row: &gtk::ListBoxRow) {
    let Some(folder_scroll) = stored_widget::<gtk::ScrolledWindow>(scrolled, FOLDER_SCROLL_KEY)
    else {
        return;
    };
    let row = row.clone();
    glib::idle_add_local_once(move || {
        // Bounds relative to the scroller (the folder list now sits below the
        // album section in the shared scroller, so allocation y is not enough).
        let Some(bounds) = row.compute_bounds(&folder_scroll) else {
            return;
        };
        let adjustment = folder_scroll.vadjustment();
        let page = adjustment.page_size();
        let row_top = bounds.y() as f64;
        let row_bottom = row_top + bounds.height() as f64;

        let target = if row_top < 0.0 {
            Some(adjustment.value() + row_top)
        } else if row_bottom > page {
            Some(adjustment.value() + row_bottom - page)
        } else {
            None
        };

        if let Some(target) = target {
            let upper = (adjustment.upper() - page).max(adjustment.lower());
            adjustment.set_value(target.clamp(adjustment.lower(), upper));
        }
    });
}

pub(super) fn folder_scroll_value(scrolled: &gtk::ScrolledWindow) -> Option<f64> {
    stored_widget::<gtk::ScrolledWindow>(scrolled, FOLDER_SCROLL_KEY)
        .map(|folder_scroll| folder_scroll.vadjustment().value())
}

pub(super) fn restore_folder_scroll(scrolled: &gtk::ScrolledWindow, value: Option<f64>) {
    let Some(value) = value else {
        return;
    };
    let scrolled = scrolled.clone();
    glib::idle_add_local_once(move || {
        let Some(folder_scroll) =
            stored_widget::<gtk::ScrolledWindow>(&scrolled, FOLDER_SCROLL_KEY)
        else {
            return;
        };
        let adjustment = folder_scroll.vadjustment();
        let max_value = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
        adjustment.set_value(value.clamp(adjustment.lower(), max_value));
    });
}

/// Reveal and scroll to an imported folder selected from search suggestions.
pub fn scroll_to_folder(scrolled: &gtk::ScrolledWindow, folder_id: i64) {
    let Some(state) = sidebar_state(scrolled) else {
        return;
    };
    let Some(list) = stored_widget::<gtk::ListBox>(scrolled, FOLDER_LIST_KEY) else {
        return;
    };

    // Rebuild synchronously if needed; focus and scrolling wait for allocation below.
    set_folder_display_mode(scrolled, FolderDisplayMode::Tree);
    state.borrow_mut().folders_expanded = true;
    sections_open_changed(scrolled);
    if let Some(paned) = stored_widget::<gtk::Paned>(scrolled, FOLDER_SHARE_PANED_KEY) {
        if paned.start_child().is_none() {
            if let Some(revealer) = stored_widget::<gtk::Revealer>(scrolled, FOLDER_REVEALER_KEY) {
                revealer.set_reveal_child(false);
                paned.set_start_child(Some(&revealer));
                paned.set_position(0);
            }
        }
        // Folders takes everything Shared does not keep.
        let target = section_positions(scrolled)
            .and_then(|positions| positions.folder_share)
            .unwrap_or_else(|| paned.max_position());
        paned.set_position(target);
    }
    schedule_section_heights(scrolled);
    if let Some(revealer) = stored_widget::<gtk::Revealer>(scrolled, FOLDER_REVEALER_KEY) {
        revealer.set_reveal_child(true);
    }
    if let Some(indicator) = stored_widget::<gtk::Button>(scrolled, FOLDER_INDICATOR_KEY) {
        set_sidebar_action_icon(&indicator, "pan-down-symbolic");
        indicator.set_tooltip_text(Some("Collapse"));
    }

    let folders = unsafe {
        list.data::<Vec<Folder>>("picasa-folder-cache")
            .map(|folders| folders.as_ref().clone())
            .unwrap_or_default()
    };
    let by_id: HashMap<i64, &Folder> = folders.iter().map(|folder| (folder.id, folder)).collect();
    let mut parent = by_id.get(&folder_id).and_then(|folder| folder.parent_id);
    let mut expanded = false;
    while let Some(parent_id) = parent {
        expanded |= state.borrow_mut().expanded_folders.insert(parent_id);
        parent = by_id.get(&parent_id).and_then(|folder| folder.parent_id);
    }
    if expanded {
        rebuild_folder_list_from_rows(&list, &state);
    }
    // This supersedes any earlier search reveal and runs after restoration,
    // section animation, pane growth, and the rebuilt rows' allocation.
    schedule_folder_layout(scrolled, Some(FolderReveal::Destination(folder_id)));
}

fn focus_folder_destination(sidebar: &gtk::ScrolledWindow, folder_id: i64) {
    let Some(list) = stored_widget::<gtk::ListBox>(sidebar, FOLDER_LIST_KEY) else {
        return;
    };
    let Some(row) = row_for_filter(&list, SidebarFilter::Folder(folder_id)) else {
        return;
    };
    let Some(scroll) = stored_widget::<gtk::ScrolledWindow>(sidebar, FOLDER_SCROLL_KEY) else {
        return;
    };
    let syncing = unsafe {
        sidebar
            .data::<Rc<Cell<bool>>>(FILTER_SYNCING_KEY)
            .map(|flag| flag.as_ref().clone())
    };
    if let Some(syncing) = &syncing {
        syncing.set(true);
    }
    list.select_row(Some(&row));
    // A delayed reveal may finish after the user has resumed typing. Keep
    // the destination selected and visible without interrupting an editor.
    let mut focus = sidebar.root().and_then(|root| root.focus());
    let mut editing = false;
    while let Some(widget) = focus {
        if widget.is::<gtk::Editable>() || widget.is::<gtk::TextView>() {
            editing = true;
            break;
        }
        focus = widget.parent();
    }
    if !editing {
        row.grab_focus();
    }
    if let Some(syncing) = syncing {
        syncing.set(false);
    }
    let adjustment = scroll.vadjustment();
    if let Some(bounds) = row.compute_bounds(&scroll) {
        let top = adjustment.value() + f64::from(bounds.y());
        let upper = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
        adjustment.set_value(top.clamp(adjustment.lower(), upper));
    }
}

pub(super) fn populate_folders(
    list: &gtk::ListBox,
    folders: &[Folder],
    state: &Rc<RefCell<SidebarState>>,
    on_unavailable: &Rc<dyn Fn()>,
) {
    // Filter for every rebuild path, not just refresh_folder_rows(): startup,
    // change-of-view and scan events all pass through this function. Network
    // share roots belong to the Network Shares section, never to Folders.
    let local_folders: Vec<Folder> = folders
        .iter()
        .filter(|folder| !crate::db::is_remote_path(&folder.path))
        .cloned()
        .collect();
    let folders = local_folders.as_slice();
    unsafe {
        list.set_data("picasa-folder-cache", folders.to_vec());
        list.set_data("picasa-folder-unavailable-callback", on_unavailable.clone());
    }

    if folders.is_empty() {
        return;
    }

    if state.borrow().folder_display_mode == FolderDisplayMode::ImportedOnly {
        let mut imported = folders
            .iter()
            .filter(|folder| folder.imported_root)
            .collect::<Vec<_>>();
        imported.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.path.to_lowercase().cmp(&right.path.to_lowercase()))
        });
        for folder in imported {
            // Flat/Picasa-style mode deliberately shows only the folder the
            // user explicitly imported. The row title is the basename (for
            // example "Pictures"), while the full path remains a tooltip.
            append_folder_row(list, folder, 0, false, state, on_unavailable);
        }
        return;
    }

    let visible_folders = folders
        .iter()
        .filter(|folder| folder.photo_count > 0)
        .collect::<Vec<_>>();
    let by_id: HashMap<i64, &Folder> = visible_folders
        .iter()
        .map(|folder| (folder.id, *folder))
        .collect();
    let mut children: HashMap<Option<i64>, Vec<i64>> = HashMap::new();
    for folder in visible_folders {
        // imported_root controls scan scope only. It must not flatten an
        // explicitly imported folder out of its visual hierarchy; otherwise
        // synthetic parents such as /mnt/steam cannot collapse their children.
        children
            .entry(folder.parent_id)
            .or_default()
            .push(folder.id);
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

    let roots = children.get(&None).cloned().unwrap_or_default();
    for id in roots {
        append_folder_branch(list, id, 0, &by_id, &children, state, on_unavailable);
    }
}

fn append_folder_branch(
    list: &gtk::ListBox,
    folder_id: i64,
    depth: usize,
    by_id: &HashMap<i64, &Folder>,
    children: &HashMap<Option<i64>, Vec<i64>>,
    state: &Rc<RefCell<SidebarState>>,
    on_unavailable: &Rc<dyn Fn()>,
) {
    let Some(folder) = by_id.get(&folder_id).copied() else {
        return;
    };
    let has_children = children
        .get(&Some(folder_id))
        .is_some_and(|items| !items.is_empty());

    append_folder_row(list, folder, depth, has_children, state, on_unavailable);

    if has_children && state.borrow().expanded_folders.contains(&folder_id) {
        if let Some(child_ids) = children.get(&Some(folder_id)) {
            for child_id in child_ids {
                append_folder_branch(
                    list,
                    *child_id,
                    depth + 1,
                    by_id,
                    children,
                    state,
                    on_unavailable,
                );
            }
        }
    }
}

/// Registered network shares (imported smb:// and nfs:// roots) and their
/// indexed descendants. Presented as a tree in their own sidebar section,
/// separate from local folders, and rebuilt by every folder refresh path.
pub(super) fn refresh_network_shares(
    scrolled: &gtk::ScrolledWindow,
    folders: &[Folder],
    state: &Rc<RefCell<SidebarState>>,
    on_unavailable: &Rc<dyn Fn()>,
) {
    let Some(list) = stored_widget::<gtk::ListBox>(scrolled, SHARE_LIST_KEY) else {
        return;
    };
    clear_list(&list);
    let roots = folders
        .iter()
        .filter(|folder| folder.imported_root && crate::db::is_remote_path(&folder.path))
        .cloned()
        .collect::<Vec<_>>();
    let shares_exist = !roots.is_empty();
    list.set_visible(shares_exist);
    let all_remote_folders = folders
        .iter()
        .filter(|folder| crate::db::is_remote_path(&folder.path))
        .cloned()
        .collect::<Vec<_>>();
    let remote_by_id: HashMap<i64, &Folder> = all_remote_folders
        .iter()
        .map(|folder| (folder.id, folder))
        .collect();
    let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
    for folder in &all_remote_folders {
        if let Some(parent) = folder
            .parent_id
            .filter(|parent| remote_by_id.contains_key(parent))
        {
            children.entry(parent).or_default().push(folder.id);
        }
    }
    let mut included = HashSet::new();
    let mut pending = roots.iter().map(|folder| folder.id).collect::<Vec<_>>();
    while let Some(id) = pending.pop() {
        if !included.insert(id) {
            continue;
        }
        if let Some(descendants) = children.get(&id) {
            pending.extend_from_slice(descendants);
        }
    }
    let remote_folders = all_remote_folders
        .into_iter()
        .filter(|folder| included.contains(&folder.id))
        .collect::<Vec<_>>();
    unsafe {
        list.set_data("picasa-network-share-tree", true);
        list.set_data("picasa-folder-unavailable-callback", on_unavailable.clone());
        list.set_data("picasa-folder-cache", remote_folders.clone());
    }
    if !shares_exist {
        return;
    }
    if state.borrow().network_tree_mode {
        populate_network_folder_tree(&list, &remote_folders, state, on_unavailable);
    } else {
        populate_network_share_roots(&list, &roots, state, on_unavailable);
    }
}

fn populate_network_share_roots(
    list: &gtk::ListBox,
    roots: &[Folder],
    state: &Rc<RefCell<SidebarState>>,
    on_unavailable: &Rc<dyn Fn()>,
) {
    let previous_mode = state.borrow().folder_display_mode;
    state.borrow_mut().folder_display_mode = FolderDisplayMode::ImportedOnly;
    let mut roots = roots.iter().collect::<Vec<_>>();
    roots.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.path.to_lowercase().cmp(&right.path.to_lowercase()))
    });
    for folder in roots {
        append_folder_row(list, folder, 0, false, state, on_unavailable);
    }
    state.borrow_mut().folder_display_mode = previous_mode;
}

fn populate_network_folder_tree(
    list: &gtk::ListBox,
    folders: &[Folder],
    state: &Rc<RefCell<SidebarState>>,
    on_unavailable: &Rc<dyn Fn()>,
) {
    let by_id: HashMap<i64, &Folder> = folders.iter().map(|folder| (folder.id, folder)).collect();
    let mut children: HashMap<Option<i64>, Vec<i64>> = HashMap::new();
    for folder in folders {
        let parent = folder.parent_id.filter(|parent| by_id.contains_key(parent));
        children.entry(parent).or_default().push(folder.id);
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
    for id in children.get(&None).cloned().unwrap_or_default() {
        append_folder_branch(list, id, 0, &by_id, &children, state, on_unavailable);
    }
}

fn append_folder_row(
    list: &gtk::ListBox,
    folder: &Folder,
    depth: usize,
    has_children: bool,
    state: &Rc<RefCell<SidebarState>>,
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

    let mut disclosure_slot = has_children.then(|| {
        let disclosure_slot = sidebar_leading_slot();
        let expanded = state.borrow().expanded_folders.contains(&folder.id);
        let disclosure = gtk::Image::from_icon_name(if expanded {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        });
        disclosure.add_css_class("folder-disclosure");
        disclosure.set_pixel_size(SIDEBAR_DISCLOSURE_SLOT);
        disclosure.set_halign(gtk::Align::Center);
        disclosure.set_valign(gtk::Align::Center);
        disclosure_slot.set_tooltip_text(Some(if expanded {
            "Collapse folder"
        } else {
            "Show subfolders"
        }));

        let folder_id = folder.id;
        let list_for_toggle = list.clone();
        let state_for_toggle = state.clone();
        let toggle = gtk::GestureClick::new();
        toggle.connect_pressed(move |gesture, _, _, _| {
            toggle_folder_branch(&list_for_toggle, &state_for_toggle, folder_id);
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
        disclosure_slot.add_controller(toggle);
        disclosure_slot.append(&disclosure);
        disclosure_slot
    });
    if depth > 0 {
        content.append(&disclosure_slot.take().unwrap_or_else(sidebar_leading_slot));
    }

    let icon_overlay = gtk::Overlay::new();
    icon_overlay.add_css_class("sidebar-icon-slot");
    icon_overlay.set_size_request(SIDEBAR_ICON_SIZE, SIDEBAR_ICON_SIZE);
    icon_overlay.set_halign(gtk::Align::Center);
    icon_overlay.set_valign(gtk::Align::Center);
    icon_overlay.set_hexpand(false);
    let is_shared_root = folder.imported_root && crate::db::is_remote_path(&folder.path);
    let icon = gtk::Image::from_icon_name(if is_shared_root {
        SHARED_ICON_NAME
    } else {
        "folder-symbolic"
    });
    icon.set_pixel_size(SIDEBAR_NAVIGATION_GLYPH_SIZE);
    icon.set_halign(gtk::Align::Start);
    icon.set_valign(gtk::Align::Center);
    icon.add_css_class("sidebar-navigation-icon");
    icon_overlay.set_child(Some(&icon));

    if folder.watched {
        // A small eye emblem makes watched folders visible at a glance while
        // preserving the normal folder icon and row alignment.
        let watch_badge = gtk::Image::from_icon_name("view-reveal-symbolic");
        watch_badge.set_pixel_size(10);
        watch_badge.set_halign(gtk::Align::End);
        watch_badge.set_valign(gtk::Align::End);
        watch_badge.set_tooltip_text(Some("Watched folder"));
        icon_overlay.add_overlay(&watch_badge);
        icon_overlay.set_tooltip_text(Some("Watched folder"));
    }

    content.append(&icon_overlay);

    let title_label = gtk::Label::new(Some(&folder.name));
    title_label.set_xalign(0.0);
    title_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title_label.set_hexpand(true);
    title_label.set_valign(gtk::Align::Center);
    content.append(&title_label);
    // A root's arrow stays clear of the shared icon and label alignment.
    if let Some(disclosure_slot) = disclosure_slot {
        content.append(&disclosure_slot);
    }

    let warning = if !folder.available {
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
    let (trailing, count_label) = sidebar_count_column(Some(folder.photo_count), warning);
    let count_label = count_label.expect("folder count column always has a count label");
    count_label.add_css_class("folder-count");
    content.append(&trailing);

    row.set_child(Some(&content));
    if has_children {
        let folder_id = folder.id;
        let list_for_double_click = list.clone();
        let state_for_double_click = state.clone();
        let double_click = gtk::GestureClick::new();
        double_click.set_button(1);
        double_click.connect_pressed(move |gesture, n_press, _, _| {
            if n_press == 2 {
                toggle_folder_branch(&list_for_double_click, &state_for_double_click, folder_id);
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        row.add_controller(double_click);
    }
    if folder.imported_root {
        row.set_tooltip_text(Some(&folder.path));
    }
    unsafe {
        row.set_data("picasa-filter", SidebarFilter::Folder(folder.id));
        row.set_data(FILTER_COUNT_LABEL_KEY, count_label);
        row.set_data("picasa-folder-record", folder.clone());
        row.set_data("picasa-folder-depth", depth);
        row.set_data("picasa-folder-has-children", has_children);
        row.set_data("picasa-folder-unavailable-callback", on_unavailable.clone());
    }
    list.append(&row);
    add_folder_context_menu(&list, &row, folder);
    row
}

fn add_folder_context_menu(list: &gtk::ListBox, row: &gtk::ListBoxRow, folder: &Folder) {
    let refresh = unsafe {
        list.data::<Rc<dyn Fn(String)>>(FOLDER_REFRESH_KEY)
            .map(|callback| callback.as_ref().clone())
    };
    let statistics = unsafe {
        list.data::<Rc<dyn Fn(Folder)>>(FOLDER_STATISTICS_KEY)
            .map(|callback| callback.as_ref().clone())
    };
    let remove = unsafe {
        list.data::<Rc<dyn Fn(Folder)>>(FOLDER_REMOVE_KEY)
            .map(|callback| callback.as_ref().clone())
    };
    let favorite = unsafe {
        list.data::<Rc<dyn Fn(Folder, bool)>>(FOLDER_FAVORITE_KEY)
            .map(|callback| callback.as_ref().clone())
    };
    let watch = unsafe {
        list.data::<Rc<dyn Fn(Folder, bool)>>(FOLDER_WATCH_KEY)
            .map(|callback| callback.as_ref().clone())
    };
    let Some(refresh) = refresh else {
        return;
    };
    let Some(statistics) = statistics else {
        return;
    };
    let Some(remove) = remove else {
        return;
    };
    let Some(favorite) = favorite else {
        return;
    };
    let Some(watch) = watch else {
        return;
    };

    let folder_for_menu = folder.clone();
    let row_for_menu = row.clone();
    let list_for_refresh_gate = list.downgrade();
    let right_click = gtk::GestureClick::new();
    right_click.set_button(3);
    right_click.connect_pressed(move |gesture, _, _, _| {
        let popover = gtk::Popover::new();
        popover.set_has_arrow(false);
        popover.set_parent(&row_for_menu);
        popover.add_css_class("album-context-menu");
        popover.add_css_class("pic-folder-context-menu");
        // Compact native menu, matching the photo context menu rather than
        // a large stack of centred GTK buttons.
        FOLDER_MENU_CSS_INSTALLED.with(|installed| {
            if installed.get() {
                return;
            }
            let css = gtk::CssProvider::new();
            css.load_from_string(
                "popover.pic-folder-context-menu > contents { padding: 4px; border-radius: 10px; }                  popover.pic-folder-context-menu button.folder-context-action {                  min-height: 28px; padding: 3px 10px; font-size: 12px;                  border-radius: 6px; font-weight: normal; }                  popover.pic-folder-context-menu button.folder-context-action label {                  font-size: 12px; font-weight: normal; }"
            );
            if let Some(display) = gtk::gdk::Display::default() {
                gtk::style_context_add_provider_for_display(
                    &display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION
                );
                installed.set(true);
            }
        });
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 1);
        menu.set_size_request(228, -1);
        menu.set_margin_top(2);
        menu.set_margin_bottom(2);
        menu.set_margin_start(2);
        menu.set_margin_end(2);
        let compact_item = |label: &str| {
            let button = gtk::Button::with_label(label);
            button.add_css_class("flat");
            button.add_css_class("folder-context-action");
            button.set_halign(gtk::Align::Fill);
            button.set_focus_on_click(false);
            if let Some(text) = button.child().and_then(|w| w.downcast::<gtk::Label>().ok()) {
                text.set_xalign(0.0);
                text.set_halign(gtk::Align::Start);
            }
            button
        };
        let separator = || {
            let line = gtk::Separator::new(gtk::Orientation::Horizontal);
            line.set_margin_top(3);
            line.set_margin_bottom(3);
            line
        };

        let refresh_item = compact_item("Refresh folder");
        refresh_item.add_css_class("flat");
        refresh_item.set_sensitive(folder_for_menu.imported_root);
        if folder_for_menu.imported_root {
            let gate = list_for_refresh_gate.upgrade().and_then(|list| unsafe {
                list.data::<glib::WeakRef<gtk::Button>>(REFRESH_GATE_KEY)
                    .and_then(|gate| gate.as_ref().upgrade())
            });
            if let Some(gate) = gate {
                gate.bind_property("sensitive", &refresh_item, "sensitive")
                    .sync_create()
                    .build();
            }
        }
        if !folder_for_menu.imported_root {
            refresh_item
                .set_tooltip_text(Some("Only explicitly imported folders can be refreshed"));
        }
        let path = folder_for_menu.path.clone();
        let popover_for_refresh = popover.clone();
        let refresh = refresh.clone();
        refresh_item.connect_clicked(move |_| {
            popover_for_refresh.popdown();
            refresh(path.clone());
        });
        menu.append(&refresh_item);

        let watch_item = compact_item(if folder_for_menu.watched {
            "Stop Watching Folder"
        } else {
            "Watch Folder"
        });
        watch_item.add_css_class("flat");
        let folder = folder_for_menu.clone();
        let watch = watch.clone();
        let watched = !folder_for_menu.watched;
        let popover_for_watch = popover.clone();
        watch_item.connect_clicked(move |_| {
            popover_for_watch.popdown();
            watch(folder.clone(), watched);
        });
        menu.append(&watch_item);

        let statistics_item = compact_item("Folder statistics");
        statistics_item.add_css_class("flat");
        let folder = folder_for_menu.clone();
        let statistics = statistics.clone();
        let popover_for_statistics = popover.clone();
        statistics_item.connect_clicked(move |_| {
            popover_for_statistics.popdown();
            statistics(folder.clone());
        });
        menu.append(&statistics_item);

        menu.append(&separator());

        let remove_item = compact_item("Remove from Library");
        remove_item.add_css_class("flat");
        remove_item.add_css_class("destructive-action");
        let folder = folder_for_menu.clone();
        let remove = remove.clone();
        let popover_for_remove = popover.clone();
        remove_item.connect_clicked(move |_| {
            popover_for_remove.popdown();
            remove(folder.clone());
        });
        menu.append(&remove_item);

        menu.append(&separator());

        let add_favorites = compact_item("Add all to Favourites");
        add_favorites.add_css_class("flat");
        let folder = folder_for_menu.clone();
        let favorite_for_add = favorite.clone();
        let popover_for_add = popover.clone();
        add_favorites.connect_clicked(move |_| {
            popover_for_add.popdown();
            favorite_for_add(folder.clone(), true);
        });
        menu.append(&add_favorites);

        let remove_favorites = compact_item("Remove all from Favourites");
        remove_favorites.add_css_class("flat");
        let folder = folder_for_menu.clone();
        let favorite = favorite.clone();
        let popover_for_remove = popover.clone();
        remove_favorites.connect_clicked(move |_| {
            popover_for_remove.popdown();
            favorite(folder.clone(), false);
        });
        menu.append(&remove_favorites);

        popover.set_child(Some(&menu));
        popover.popup();
        gesture.set_state(gtk::EventSequenceState::Claimed);
    });
    row.add_controller(right_click);
}

fn cancel_folder_expansion(sidebar: &gtk::ScrolledWindow) -> Option<(Rc<Cell<u64>>, u64)> {
    let generation = unsafe {
        sidebar
            .data::<Rc<Cell<u64>>>(FOLDER_LAYOUT_GENERATION_KEY)?
            .as_ref()
            .clone()
    };
    let next = generation.get().wrapping_add(1);
    generation.set(next);
    Some((generation, next))
}

enum FolderReveal {
    ExpandedBranch(i64),
    Destination(i64),
}

/// Wait for GTK allocation and any section reveal animation before growing.
/// A second frame places the branch using its new, allocated row bounds.
pub(super) fn schedule_folder_expansion(sidebar: &gtk::ScrolledWindow, branch: Option<i64>) {
    schedule_folder_layout(sidebar, branch.map(FolderReveal::ExpandedBranch));
}

fn schedule_folder_layout(sidebar: &gtk::ScrolledWindow, reveal: Option<FolderReveal>) {
    let Some(paned) = stored_widget::<gtk::Paned>(sidebar, FOLDER_SHARE_PANED_KEY) else {
        return;
    };
    let Some((generation, expected)) = cancel_folder_expansion(sidebar) else {
        return;
    };
    let Some(animating) = (unsafe {
        sidebar
            .data::<Rc<Cell<bool>>>(FOLDER_PANE_ANIMATING_KEY)
            .map(|flag| flag.as_ref().clone())
    }) else {
        return;
    };
    let sidebar = sidebar.downgrade();
    let positioned = Cell::new(false);
    paned.add_tick_callback(move |paned, _| {
        let Some(sidebar) = sidebar.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if generation.get() != expected
            || !paned.is_mapped()
            || !sidebar_state(&sidebar).is_some_and(|s| s.borrow().folders_expanded)
        {
            return glib::ControlFlow::Break;
        }
        let Some(revealer) = stored_widget::<gtk::Revealer>(&sidebar, FOLDER_REVEALER_KEY) else {
            return glib::ControlFlow::Break;
        };
        if animating.get() || !revealer.is_child_revealed() {
            return glib::ControlFlow::Continue;
        }
        // Folders already fills the space Albums and Shared leave, so a
        // branch never moves a divider (#296); wait one frame for the new
        // rows' allocation, then scroll them into view.
        if !positioned.replace(true) {
            return glib::ControlFlow::Continue;
        }
        match reveal {
            Some(FolderReveal::ExpandedBranch(id)) => reveal_expanded_branch(&sidebar, id),
            Some(FolderReveal::Destination(id)) => focus_folder_destination(&sidebar, id),
            None => {}
        }
        glib::ControlFlow::Break
    });
}

fn reveal_expanded_branch(sidebar: &gtk::ScrolledWindow, id: i64) {
    let Some(list) = stored_widget::<gtk::ListBox>(sidebar, FOLDER_LIST_KEY) else {
        return;
    };
    let Some(scroll) = stored_widget::<gtk::ScrolledWindow>(sidebar, FOLDER_SCROLL_KEY) else {
        return;
    };
    let Some(parent) = row_for_filter(&list, SidebarFilter::Folder(id)) else {
        return;
    };
    let Some(bounds) = parent.compute_bounds(&scroll) else {
        return;
    };
    let adjustment = scroll.vadjustment();
    let top = adjustment.value() + f64::from(bounds.y());
    let bottom = parent
        .next_sibling()
        .and_then(|child| child.compute_bounds(&scroll))
        .map(|bounds| adjustment.value() + f64::from(bounds.y() + bounds.height()))
        .unwrap_or(top + f64::from(bounds.height()));
    let page = adjustment.page_size();
    let value = if top < adjustment.value() {
        top
    } else if bottom > adjustment.value() + page {
        (bottom - page).min(top)
    } else {
        adjustment.value()
    };
    let upper = (adjustment.upper() - page).max(adjustment.lower());
    adjustment.set_value(value.clamp(adjustment.lower(), upper));
}

fn toggle_folder_branch(list: &gtk::ListBox, state: &Rc<RefCell<SidebarState>>, id: i64) {
    let expanded = {
        let mut state = state.borrow_mut();
        if state.expanded_folders.remove(&id) {
            false
        } else {
            state.expanded_folders.insert(id);
            true
        }
    };
    rebuild_folder_list_from_rows(list, state);
    let local = unsafe {
        !list
            .data::<bool>("picasa-network-share-tree")
            .is_some_and(|s| *s.as_ref())
    };
    if expanded && local {
        if let Some(sidebar) = list
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_then(|scroll| scroll.parent())
            .and_then(|parent| parent.ancestor(gtk::ScrolledWindow::static_type()))
            .and_then(|outer| outer.downcast::<gtk::ScrolledWindow>().ok())
        {
            schedule_folder_expansion(&sidebar, Some(id));
        }
    }
}

// Folder expansion must be immediate, but the public toggle callback does not
// have the original &[Folder]. Every visible row therefore keeps its Folder
// record. We collect the full currently-known set from visible rows plus hidden
// descendants cached on the ListBox itself when populate_folders() runs.
pub(super) fn rebuild_folder_list_from_rows(
    list: &gtk::ListBox,
    state: &Rc<RefCell<SidebarState>>,
) {
    let is_network_tree = unsafe {
        list.data::<bool>("picasa-network-share-tree")
            .is_some_and(|data| *data.as_ref())
    };
    let folder_scroll = list
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_then(|widget| widget.downcast::<gtk::ScrolledWindow>().ok());
    let outer = folder_scroll.as_ref().and_then(|folder_scroll| {
        folder_scroll
            .parent()
            .and_then(|parent| parent.ancestor(gtk::ScrolledWindow::static_type()))
            .and_then(|widget| widget.downcast::<gtk::ScrolledWindow>().ok())
    });
    let previous_rows = folder_rows(list).len();
    let list_scroll_value = folder_scroll
        .as_ref()
        .map(|scroll| scroll.vadjustment().value());
    let folder_scroll_value = (!is_network_tree)
        .then(|| outer.as_ref().and_then(|outer| folder_scroll_value(outer)))
        .flatten();
    let folders = unsafe {
        list.data::<Vec<Folder>>("picasa-folder-cache")
            .map(|data| data.as_ref().clone())
            .unwrap_or_default()
    };
    let callback = unsafe {
        list.data::<Rc<dyn Fn()>>("picasa-folder-unavailable-callback")
            .map(|data| data.as_ref().clone())
            .unwrap_or_else(|| Rc::new(|| {}))
    };
    if folders.is_empty() {
        return;
    }
    clear_list(list);
    if is_network_tree {
        populate_network_folder_tree(list, &folders, state, &callback);
    } else {
        populate_folders(list, &folders, state, &callback);
    }
    if let Some(outer) = outer {
        if !is_network_tree {
            cancel_folder_expansion(&outer);
            if folder_rows(list).len() > previous_rows {
                schedule_folder_expansion(&outer, None);
            }
        }
        if let Some(filter) = current_filter(&outer) {
            sync_filter_selection(&outer, filter);
        }
        if is_network_tree {
            if let (Some(scroll), Some(value)) = (folder_scroll, list_scroll_value) {
                let adjustment = scroll.vadjustment();
                glib::idle_add_local_once(move || {
                    let upper =
                        (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
                    adjustment.set_value(value.clamp(adjustment.lower(), upper));
                });
            }
        } else {
            restore_folder_scroll(&outer, folder_scroll_value);
        }
        let outer_for_location = outer.clone();
        glib::idle_add_local_once(move || apply_scroll_location(&outer_for_location));
    }
}

/// Folder ids that have at least one child, computed from the cached folder
/// list; these are the nested branches the Reveal All action acts on.
pub(super) fn folder_ids_with_children(folders: &[Folder]) -> Vec<i64> {
    let mut parents: Vec<i64> = folders
        .iter()
        .filter_map(|folder| folder.parent_id)
        .collect();
    parents.sort_unstable();
    parents.dedup();
    parents
}
