//! Sidebar keyboard navigation: Up/Down between rows, Left/Right to collapse
//! and expand folder branches, Tab to the grid, Shift+Tab through the
//! sections, Tab from the grid back again, the focused row's menu and rename,
//! and F8 for the section dividers.

use super::folders::toggle_folder_branch;
use super::rows::{RowMenu, ROW_MENU_KEY};
use super::section_layout::{dividers, move_divider};
use super::*;

/// Set the widget that receives focus when Tab leaves the sidebar.
/// The resolver is called on each Tab so grouped views can target `folder_sectioned_root`
/// instead of the hidden GridView. Also installs the Tab handler that returns
/// focus from the grid into the sidebar — attach it to every grid root.
pub fn set_keyboard_grid_target(
    scrolled: &gtk::ScrolledWindow,
    target: Rc<dyn Fn() -> gtk::Widget>,
    grid_roots: &[gtk::Widget],
) {
    unsafe {
        scrolled.set_data(KEYBOARD_GRID_TARGET_KEY, target);
    }

    for grid in grid_roots {
        let sidebar_for_grid = scrolled.clone();
        let grid_keyboard = gtk::EventControllerKey::new();
        grid_keyboard.set_propagation_phase(gtk::PropagationPhase::Capture);
        grid_keyboard.connect_key_pressed(move |_, key, _, modifiers| {
            return_to_sidebar(&sidebar_for_grid, key, modifiers)
        });
        grid.add_controller(grid_keyboard);
    }
}

/// Whether `widget` is a sidebar made by [`build`] (the window's keys pass
/// it the plain arrows it moves between rows with).
pub(crate) fn is_sidebar(widget: &gtk::Widget) -> bool {
    widget
        .downcast_ref::<gtk::ScrolledWindow>()
        .is_some_and(|scrolled| sidebar_state(scrolled).is_some())
}

/// Whether `focus` is inside a menu opened from a sidebar row. The menu is a
/// child of the row, so the sidebar's and the window's keys would otherwise
/// act on its arrows, Space, Escape and digits.
pub(crate) fn focus_in_row_menu(focus: Option<gtk::Widget>) -> bool {
    let mut in_popover = false;
    std::iter::successors(focus, |widget| widget.parent()).any(|widget| {
        in_popover |= widget.is::<gtk::Popover>();
        in_popover && is_sidebar(&widget)
    })
}

/// Menu or Shift+F10 opens the focused row's menu, F2 renames its album.
fn handle_row_command(
    scrolled: &gtk::ScrolledWindow,
    key: gtk::gdk::Key,
    modifiers: gtk::gdk::ModifierType,
) -> Option<glib::Propagation> {
    let held = modifiers
        & (gtk::gdk::ModifierType::SHIFT_MASK
            | gtk::gdk::ModifierType::CONTROL_MASK
            | gtk::gdk::ModifierType::ALT_MASK
            | gtk::gdk::ModifierType::SUPER_MASK);
    let menu = (key == gtk::gdk::Key::Menu && held.is_empty())
        || (key == gtk::gdk::Key::F10 && held == gtk::gdk::ModifierType::SHIFT_MASK);
    let rename = key == gtk::gdk::Key::F2 && held.is_empty();
    if !menu && !rename {
        return None;
    }
    let row = focused_navigation_row(scrolled).filter(|row| row.is_ancestor(scrolled))?;
    // Rows without a menu (PIC's own albums) have no commands at all.
    let open = unsafe { row.data::<RowMenu>(ROW_MENU_KEY) }
        .map(|open| unsafe { open.as_ref() }.clone())?;
    if menu {
        open(None);
        return Some(glib::Propagation::Stop);
    }
    let filter = unsafe { row.data::<SidebarFilter>("picasa-filter") }
        .map(|filter| unsafe { *filter.as_ref() });
    let Some(SidebarFilter::Album(id)) = filter else {
        return None;
    };
    let _ = row.activate_action(RENAME_ALBUM_ACTION, Some(&id.to_variant()));
    Some(glib::Propagation::Stop)
}

/// How far an arrow key moves a divider, in pixels.
const DIVIDER_STEP: i32 = 10;

/// F8 goes to the first section divider, then to the next, and from the last
/// back to the rows. Up and Down move the divider it is on.
fn handle_divider_key(
    scrolled: &gtk::ScrolledWindow,
    key: gtk::gdk::Key,
    modifiers: gtk::gdk::ModifierType,
) -> Option<glib::Propagation> {
    use gtk::gdk::{Key, ModifierType};
    let held = ModifierType::SHIFT_MASK | ModifierType::CONTROL_MASK | ModifierType::ALT_MASK;
    if modifiers.intersects(held) {
        return None;
    }
    let dividers = dividers(scrolled);
    let current = dividers.iter().position(|(_, line)| line.is_focus());
    match (key, current) {
        (Key::F8, _) => {
            if let Some((_, line)) = dividers.get(current.map_or(0, |current| current + 1)) {
                focus_divider(line);
            } else {
                focus_rows(scrolled);
            }
        }
        (Key::Up | Key::KP_Up, Some(current)) => {
            move_divider(scrolled, dividers[current].0, -DIVIDER_STEP);
        }
        (Key::Down | Key::KP_Down, Some(current)) => {
            move_divider(scrolled, dividers[current].0, DIVIDER_STEP);
        }
        _ => return None,
    }
    Some(glib::Propagation::Stop)
}

/// A divider takes focus from F8 only, never from Tab or a click.
fn focus_divider(line: &gtk::Widget) {
    let Some(root) = line.root() else {
        return;
    };
    line.set_focusable(true);
    // Library's line is a GtkBox, whose grab_focus only looks for a child.
    gtk::prelude::RootExt::set_focus(&root, Some(line));
    // Not the line's own has-focus: that also ends with the window's.
    let handler = Rc::new(Cell::new(None));
    let id = root.connect_notify_local(Some("focus-widget"), {
        let (handler, line) = (handler.clone(), line.downgrade());
        move |root, _| {
            let line = line.upgrade();
            if line.as_ref().is_some_and(|line| line.is_focus()) {
                return;
            }
            if let Some(line) = line {
                line.set_focusable(false);
            }
            if let Some(id) = handler.take() {
                root.disconnect(id);
            }
        }
    });
    handler.set(Some(id));
}

/// Focus the row being browsed, or the first one.
fn focus_rows(scrolled: &gtk::ScrolledWindow) {
    let sections = navigation_sections(scrolled);
    let active = sections
        .iter()
        .find(|(list, rows)| list.selected_row().is_some_and(|row| rows.contains(&row)));
    if let Some((list, rows)) = active.or(sections.first()) {
        let row = list
            .selected_row()
            .filter(|row| rows.contains(row))
            .or_else(|| rows.first().cloned());
        if let Some(row) = row {
            focus_row(list, &row);
        }
    }
}

pub(super) fn handle_keyboard_navigation(
    scrolled: &gtk::ScrolledWindow,
    key: gtk::gdk::Key,
    modifiers: gtk::gdk::ModifierType,
) -> glib::Propagation {
    if focus_in_row_menu(scrolled.root().and_then(|root| root.focus())) {
        return glib::Propagation::Proceed;
    }
    if let Some(propagation) = handle_divider_key(scrolled, key, modifiers) {
        return propagation;
    }
    if let Some(propagation) = handle_row_command(scrolled, key, modifiers) {
        return propagation;
    }
    let sections = navigation_sections(scrolled);
    let focused = focused_navigation_row(scrolled);
    let selected = selected_navigation_row(&sections);
    let current_row = focused.or(selected);
    let current_section = current_row.as_ref().and_then(|row| {
        sections
            .iter()
            .position(|(_, rows)| rows.iter().any(|candidate| candidate == row))
    });

    match tab_key(key, modifiers) {
        // Tab: straight to the grid, whichever section has focus.
        Some(false) => {
            let target = unsafe {
                scrolled
                    .data::<Rc<dyn Fn() -> gtk::Widget>>(KEYBOARD_GRID_TARGET_KEY)
                    .map(|target| target.as_ref().clone())
            };
            if let Some(resolve) = target {
                let widget = resolve();
                if widget.is_visible() && widget.grab_focus() {
                    return glib::Propagation::Stop;
                }
            }
            return glib::Propagation::Proceed;
        }
        // Shift+Tab: the next section, wrapping, on its remembered row.
        // Focus only: nothing opens until Up/Down or Enter.
        Some(true) => {
            if sections.is_empty() {
                return glib::Propagation::Proceed;
            }
            let next = current_section.map_or(0, |index| (index + 1) % sections.len());
            let (list, rows) = &sections[next];
            focus_section_row(list, rows);
            return glib::Propagation::Stop;
        }
        None => {}
    }

    let all_rows = sections
        .iter()
        .flat_map(|(_, rows)| rows.iter().cloned())
        .collect::<Vec<_>>();
    if all_rows.is_empty() {
        return glib::Propagation::Proceed;
    }

    match key {
        gtk::gdk::Key::Up | gtk::gdk::Key::Down => {
            let current = current_row
                .as_ref()
                .and_then(|row| all_rows.iter().position(|candidate| candidate == row));
            let next = match (current, key == gtk::gdk::Key::Down) {
                (Some(index), true) => (index + 1).min(all_rows.len() - 1),
                (Some(index), false) => index.saturating_sub(1),
                (None, true) => 0,
                (None, false) => all_rows.len() - 1,
            };
            select_navigation_row(&sections, &all_rows[next]);
            glib::Propagation::Stop
        }
        gtk::gdk::Key::Left | gtk::gdk::Key::Right => {
            let Some((list, row)) = focused_or_selected_folder_navigation_row(scrolled) else {
                return glib::Propagation::Proceed;
            };
            let rows = folder_rows(&list);
            let folder = unsafe {
                row.data::<Folder>("picasa-folder-record")
                    .map(|folder| folder.as_ref().clone())
            };
            let Some(folder) = folder else {
                return glib::Propagation::Proceed;
            };
            let has_children = unsafe {
                row.data::<bool>("picasa-folder-has-children")
                    .is_some_and(|value| *value.as_ref())
            };
            let state = sidebar_state(scrolled);
            let Some(state) = state else {
                return glib::Propagation::Proceed;
            };
            let expanded = state.borrow().expanded_folders.contains(&folder.id);
            // Opening or closing a branch rebuilds the rows, dropping the
            // focused one: focus the folder's new row, so the next arrow
            // stays in the tree instead of going to the grid.
            let focus_folder = || {
                if let Some(row) = row_for_filter(&list, SidebarFilter::Folder(folder.id)) {
                    focus_row(&list, &row);
                }
            };

            if key == gtk::gdk::Key::Right {
                if has_children && !expanded {
                    toggle_folder_branch(&list, &state, folder.id);
                    set_active_filter(scrolled, SidebarFilter::Folder(folder.id));
                    focus_folder();
                } else if has_children {
                    let visible_rows = folder_rows(&list);
                    if let Some(child) = visible_rows
                        .iter()
                        .skip_while(|candidate| *candidate != &row)
                        .nth(1)
                    {
                        list.select_row(Some(child));
                        child.grab_focus();
                    }
                }
            } else if has_children && expanded {
                toggle_folder_branch(&list, &state, folder.id);
                set_active_filter(scrolled, SidebarFilter::Folder(folder.id));
                focus_folder();
            } else if let Some(parent_id) = folder.parent_id {
                if let Some(parent) = rows.iter().find(|candidate| unsafe {
                    candidate
                        .data::<Folder>("picasa-folder-record")
                        .is_some_and(|parent| parent.as_ref().id == parent_id)
                }) {
                    list.select_row(Some(parent));
                    parent.grab_focus();
                }
            }
            glib::Propagation::Stop
        }
        _ => glib::Propagation::Proceed,
    }
}

pub(super) fn folder_rows(list: &gtk::ListBox) -> Vec<gtk::ListBoxRow> {
    let mut rows = Vec::new();
    let mut child = list.first_child();
    while let Some(widget) = child {
        let next = widget.next_sibling();
        if let Ok(row) = widget.downcast::<gtk::ListBoxRow>() {
            if unsafe { row.data::<Folder>("picasa-folder-record") }.is_some() {
                rows.push(row);
            }
        }
        child = next;
    }
    rows
}

fn navigation_sections(
    scrolled: &gtk::ScrolledWindow,
) -> Vec<(gtk::ListBox, Vec<gtk::ListBoxRow>)> {
    [
        LIBRARY_LIST_KEY,
        ALBUM_LIST_KEY,
        FOLDER_LIST_KEY,
        SHARE_LIST_KEY,
    ]
    .into_iter()
    .filter_map(|key| {
        let list = stored_widget::<gtk::ListBox>(scrolled, key)?;
        // Hidden and collapsed sections are unmapped: keys skip them.
        if !list.is_mapped() {
            return None;
        }
        let mut rows = Vec::new();
        let mut child = list.first_child();
        while let Some(widget) = child {
            let next = widget.next_sibling();
            if let Ok(row) = widget.downcast::<gtk::ListBoxRow>() {
                let selectable = unsafe { row.data::<SidebarFilter>("picasa-filter") }.is_some();
                if selectable && row.is_mapped() {
                    rows.push(row);
                }
            }
            child = next;
        }
        (!rows.is_empty()).then_some((list, rows))
    })
    .collect()
}

fn selected_navigation_row(
    sections: &[(gtk::ListBox, Vec<gtk::ListBoxRow>)],
) -> Option<gtk::ListBoxRow> {
    sections.iter().find_map(|(list, _)| list.selected_row())
}

pub(super) fn focused_navigation_row(scrolled: &gtk::ScrolledWindow) -> Option<gtk::ListBoxRow> {
    let root = scrolled.root()?;
    let mut focus = root.focus();
    while let Some(widget) = focus {
        if let Ok(row) = widget.clone().downcast::<gtk::ListBoxRow>() {
            return Some(row);
        }
        focus = widget.parent();
    }
    None
}

fn focused_or_selected_folder_navigation_row(
    scrolled: &gtk::ScrolledWindow,
) -> Option<(gtk::ListBox, gtk::ListBoxRow)> {
    let lists = [FOLDER_LIST_KEY, SHARE_LIST_KEY]
        .map(|key| stored_widget::<gtk::ListBox>(scrolled, key))
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    if let Some(row) = focused_navigation_row(scrolled) {
        if let Some(list) = lists.iter().find(|list| folder_rows(list).contains(&row)) {
            return Some((list.clone(), row));
        }
    }
    lists
        .into_iter()
        .find_map(|list| Some((list.clone(), list.selected_row()?)))
}

/// `Some(false)` for Tab, `Some(true)` for Shift+Tab; `None` for anything
/// else, including Ctrl/Alt+Tab, which GTK keeps for its own focus moves.
fn tab_key(key: gtk::gdk::Key, modifiers: gtk::gdk::ModifierType) -> Option<bool> {
    let other = gtk::gdk::ModifierType::CONTROL_MASK
        | gtk::gdk::ModifierType::ALT_MASK
        | gtk::gdk::ModifierType::SUPER_MASK;
    if modifiers.intersects(other) {
        return None;
    }
    match key {
        gtk::gdk::Key::ISO_Left_Tab => Some(true),
        gtk::gdk::Key::Tab => Some(modifiers.contains(gtk::gdk::ModifierType::SHIFT_MASK)),
        _ => None,
    }
}

/// Focus the row a section remembers (last focused or selected), else its
/// selected row, else its first. Focus never selects, so nothing loads.
fn focus_section_row(list: &gtk::ListBox, rows: &[gtk::ListBoxRow]) -> bool {
    let remembered = unsafe {
        list.data::<glib::WeakRef<gtk::ListBoxRow>>(LAST_FOCUSED_ROW_KEY)
            .and_then(|row| row.as_ref().upgrade())
    };
    let row = remembered
        .filter(|row| rows.contains(row))
        .or_else(|| list.selected_row().filter(|row| rows.contains(row)))
        .or_else(|| rows.first().cloned());
    row.is_some_and(|row| focus_row(list, &row))
}

pub(super) fn focus_row(list: &gtk::ListBox, row: &gtk::ListBoxRow) -> bool {
    remember_row(list, row);
    row.grab_focus()
}

pub(super) fn remember_row(list: &gtk::ListBox, row: &gtk::ListBoxRow) {
    unsafe {
        list.set_data(LAST_FOCUSED_ROW_KEY, row.downgrade());
    }
}

/// Tab or Shift+Tab in the grid: back to the sidebar on the destination
/// being browsed, without reloading it, leaving the grid's selection and
/// scroll as they are. With no section to land in, the grid keeps focus.
pub(super) fn return_to_sidebar(
    sidebar: &gtk::ScrolledWindow,
    key: gtk::gdk::Key,
    modifiers: gtk::gdk::ModifierType,
) -> glib::Propagation {
    if tab_key(key, modifiers).is_none() {
        return glib::Propagation::Proceed;
    }
    focus_rows(sidebar);
    glib::Propagation::Stop
}

fn select_navigation_row(sections: &[(gtk::ListBox, Vec<gtk::ListBoxRow>)], row: &gtk::ListBoxRow) {
    for (list, rows) in sections {
        if rows.iter().any(|candidate| candidate == row) {
            list.select_row(Some(row));
            focus_row(list, row);
            break;
        }
    }
}
