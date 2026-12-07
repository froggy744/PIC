//! Library Manager page (issue #284): the GTK adapter for
//! `settings::library_manager`.
//!
//! Three panels: a compact toolbar, a sortable library table, and a
//! collapsible inspector for the **selected** library. The decisions (status,
//! search, scope, order, which commands the selection allows) come from the
//! pure module; catalogue facts come from `db::library_stats` through one
//! background `StatsLoader`, so building or showing the page never opens a
//! database on the GTK thread and never opens more than one at a time.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4 as gtk;
use libadwaita as adw;
use libadwaita::prelude::*;

use super::library_manager::{
    command_label, commands, date_range_text, file_type_shares, visible_rows, LibraryRow,
    LibraryScope, LibraryStatus, SortColumn, StatsState, TableView,
};
use super::DatabaseManagement;
use crate::db::library_stats::{LibraryProbe, StatsLoader};
use crate::db::{LibraryAvailability, LibraryEntry, LibraryMark};

const COLUMNS: [(SortColumn, &str); 5] = [
    (SortColumn::Name, "Name"),
    (SortColumn::Description, "Description"),
    (SortColumn::Photos, "Photos"),
    (SortColumn::Folders, "Folders"),
    (SortColumn::Status, "Status"),
];

/// Keyboard shortcuts, also shown in tooltips and menus. Delete lives on the
/// table only, so deleting text in an entry never removes a library.
const PAGE_SHORTCUTS: [(&str, &str); 9] = [
    ("<Control>n", "libraries.new"),
    ("<Control>o", "libraries.add-existing"),
    ("<Control>b", "libraries.backup"),
    ("<Control>d", "libraries.favorite"),
    ("<Control>f", "libraries.focus-search"),
    ("F2", "libraries.rename"),
    ("F9", "libraries.toggle-inspector"),
    ("<Control>Return", "libraries.open"),
    ("<Control><Shift>c", "libraries.copy-path"),
];
const TABLE_SHORTCUTS: [(&str, &str); 1] = [("Delete", "libraries.remove")];

struct Manager {
    parent: adw::Window,
    management: DatabaseManagement,
    rows: RefCell<Vec<LibraryRow>>,
    view: RefCell<TableView>,
    selected: RefCell<Option<String>>,
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    table: gtk::ColumnView,
    columns: Vec<(SortColumn, gtk::ColumnViewColumn)>,
    scroller: gtk::ScrolledWindow,
    syncing: Cell<bool>,
    loader: StatsLoader,
    probes: RefCell<std::sync::mpsc::Receiver<LibraryProbe>>,
    awaiting: RefCell<HashSet<String>>,
    polling: Cell<bool>,
    backup_running: Cell<bool>,
    actions: gio::SimpleActionGroup,
    split: adw::OverlaySplitView,
    favourite_button: gtk::Button,
    archive_button: gtk::Button,
    context_menu: gtk::PopoverMenu,
    search: gtk::SearchEntry,
    status: gtk::Label,
    summary: gtk::Label,
    empty: adw::StatusPage,
    table_stack: gtk::Stack,
    inspector: Inspector,
}

/// Build the page. `open_maintenance` shows Settings > Maintenance.
pub(super) fn page(
    parent: &adw::Window,
    management: DatabaseManagement,
    open_maintenance: Rc<dyn Fn()>,
) -> gtk::Widget {
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk::SingleSelection::new(Some(store.clone()));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);
    let table = gtk::ColumnView::new(Some(selection.clone()));
    table.add_css_class("data-table");
    table.add_css_class("library-manager-table");
    table.set_show_column_separators(false);
    table.set_show_row_separators(true);
    table.set_reorderable(false);
    table.set_hexpand(true);
    table.set_vexpand(true);
    table.update_property(&[gtk::accessible::Property::Label("Libraries")]);

    let scroller = gtk::ScrolledWindow::new();
    scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
    scroller.set_hexpand(true);
    scroller.set_vexpand(true);
    scroller.set_child(Some(&table));

    let empty = adw::StatusPage::new();
    empty.set_icon_name(Some("x-office-address-book-symbolic"));
    empty.add_css_class("compact");
    let table_stack = gtk::Stack::new();
    table_stack.add_named(&scroller, Some("table"));
    table_stack.add_named(&empty, Some("empty"));

    let (loader, probes) = StatsLoader::start(crate::db::library_stats::stats_cache_path());
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search libraries"));
    search.set_width_chars(18);
    let status = gtk::Label::new(None);
    status.set_xalign(1.0);
    status.set_hexpand(true);
    status.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    status.add_css_class("dim-label");
    let summary = gtk::Label::new(None);
    summary.set_xalign(0.0);

    let split = adw::OverlaySplitView::new();
    split.add_css_class("library-manager-split");
    split.set_sidebar_position(gtk::PackType::End);
    split.set_min_sidebar_width(300.0);
    split.set_max_sidebar_width(380.0);
    split.set_sidebar_width_fraction(0.34);
    split.set_show_sidebar(true);
    split.set_collapsed(false);

    let favourite = icon_button(
        "non-starred-symbolic",
        "libraries.favorite",
        "Favourite (Ctrl+D)",
    );
    let archive = icon_button(
        "package-x-generic-symbolic",
        "libraries.archive",
        "Archive or unarchive",
    );
    // The row context menu is built once with the page: a popover built at
    // right-click time measures itself before its actions resolve and, on
    // X11, never grows to show its last items.
    let context_model = gio::Menu::new();
    let open_section = gio::Menu::new();
    open_section.append(Some(command_label("open")), Some("libraries.open"));
    open_section.append(Some(command_label("rename")), Some("libraries.rename"));
    context_model.append_section(None, &open_section);
    let marks_section = gio::Menu::new();
    marks_section.append(Some(command_label("favorite")), Some("libraries.favorite"));
    marks_section.append(Some(command_label("archive")), Some("libraries.archive"));
    context_model.append_section(None, &marks_section);
    let files_section = gio::Menu::new();
    files_section.append(Some(command_label("backup")), Some("libraries.backup"));
    files_section.append(
        Some(command_label("show-in-files")),
        Some("libraries.show-in-files"),
    );
    files_section.append(
        Some(command_label("copy-path")),
        Some("libraries.copy-path"),
    );
    context_model.append_section(None, &files_section);
    let remove_section = gio::Menu::new();
    remove_section.append(Some(command_label("remove")), Some("libraries.remove"));
    context_model.append_section(None, &remove_section);
    let context_menu = gtk::PopoverMenu::from_model(Some(&context_model));
    context_menu.set_has_arrow(false);
    context_menu.set_position(gtk::PositionType::Bottom);
    context_menu.set_halign(gtk::Align::Start);
    context_menu.set_parent(&table_stack);
    {
        let context_menu = context_menu.clone();
        table_stack.connect_destroy(move |_| context_menu.unparent());
    }
    let manager = Rc::new_cyclic(|weak: &Weak<Manager>| {
        let columns = COLUMNS
            .iter()
            .map(|(column, title)| (*column, table_column(weak.clone(), *column, title)))
            .collect::<Vec<_>>();
        Manager {
            parent: parent.clone(),
            management,
            rows: RefCell::new(Vec::new()),
            view: RefCell::new(TableView::default()),
            selected: RefCell::new(None),
            store,
            selection,
            table: table.clone(),
            columns,
            scroller,
            syncing: Cell::new(false),
            loader,
            probes: RefCell::new(probes),
            awaiting: RefCell::new(HashSet::new()),
            polling: Cell::new(false),
            backup_running: Cell::new(false),
            actions: gio::SimpleActionGroup::new(),
            split: split.clone(),
            favourite_button: favourite.clone(),
            archive_button: archive.clone(),
            context_menu: context_menu.clone(),
            search: search.clone(),
            status: status.clone(),
            summary: summary.clone(),
            empty,
            table_stack: table_stack.clone(),
            inspector: Inspector::new(weak.clone(), open_maintenance),
        }
    });
    let star = favourite_column(Rc::downgrade(&manager));
    table.append_column(&star);
    for (_, column) in &manager.columns {
        table.append_column(column);
    }
    install_actions(&manager);

    // Toolbar.
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    toolbar.add_css_class("library-manager-toolbar");
    toolbar.add_css_class("toolbar");
    // New, with Add Existing and Restore in its drop-down.
    let new_content = adw::ButtonContent::new();
    new_content.set_icon_name("document-new-symbolic");
    new_content.set_label("New");
    let new_menu = gio::Menu::new();
    new_menu.append(Some(command_label("new")), Some("libraries.new"));
    new_menu.append(
        Some(command_label("add-existing")),
        Some("libraries.add-existing"),
    );
    new_menu.append(Some(command_label("restore")), Some("libraries.restore"));
    let new = adw::SplitButton::new();
    new.set_child(Some(&new_content));
    new.set_menu_model(Some(&new_menu));
    new.set_action_name(Some("libraries.new"));
    new.set_tooltip_text(Some("New library (Ctrl+N); add an existing one (Ctrl+O)"));
    new.set_dropdown_tooltip("Add an existing library or restore a backup");
    new.add_css_class("flat");
    let mut labelled = vec![(new_content.clone(), "New".to_owned())];
    let mut tool = |icon: &str, label: &str, action: &str, tooltip: &str| {
        let button = gtk::Button::new();
        let content = adw::ButtonContent::new();
        content.set_icon_name(icon);
        content.set_label(label);
        content.set_use_underline(false);
        button.set_child(Some(&content));
        button.add_css_class("flat");
        button.set_action_name(Some(action));
        button.set_tooltip_text(Some(tooltip));
        button.update_property(&[gtk::accessible::Property::Label(label)]);
        labelled.push((content, label.to_owned()));
        button
    };
    let open = tool(
        "folder-open-symbolic",
        "Open",
        "libraries.open",
        "Open the selected library (Enter or double-click)",
    );
    let rename = tool(
        "document-edit-symbolic",
        "Rename",
        "libraries.rename",
        "Rename or describe the selected library (F2)",
    );
    let remove = tool(
        "list-remove-symbolic",
        "Remove",
        "libraries.remove",
        "Remove the selected library from PIC; its database stays on disk (Delete)",
    );
    let backup = tool(
        "document-save-symbolic",
        "Back Up",
        "libraries.backup",
        "Back up the selected library (Ctrl+B)",
    );
    let more_menu = gio::Menu::new();
    let file_section = gio::Menu::new();
    file_section.append(
        Some(command_label("show-db-files")),
        Some("libraries.show-db-files"),
    );
    more_menu.append_section(None, &file_section);
    let selection_section = gio::Menu::new();
    selection_section.append(
        Some(command_label("show-in-files")),
        Some("libraries.show-in-files"),
    );
    selection_section.append(
        Some(command_label("copy-path")),
        Some("libraries.copy-path"),
    );
    more_menu.append_section(None, &selection_section);
    let tidy_section = gio::Menu::new();
    tidy_section.append(
        Some(command_label("remove-others")),
        Some("libraries.remove-others"),
    );
    tidy_section.append(
        Some(command_label("maintenance")),
        Some("libraries.maintenance"),
    );
    more_menu.append_section(None, &tidy_section);
    let more = gtk::MenuButton::new();
    more.set_icon_name("view-more-symbolic");
    more.set_menu_model(Some(&more_menu));
    more.set_tooltip_text(Some("More library actions"));
    more.add_css_class("flat");
    more.update_property(&[gtk::accessible::Property::Label("More library actions")]);

    let scope = gtk::DropDown::from_strings(&["All", "Favourites", "Archived"]);
    scope.set_tooltip_text(Some("Which libraries to list"));
    scope.update_property(&[gtk::accessible::Property::Label("Show")]);
    {
        let manager = Rc::downgrade(&manager);
        scope.connect_selected_notify(move |scope| {
            let Some(manager) = manager.upgrade() else {
                return;
            };
            manager.view.borrow_mut().scope = match scope.selected() {
                1 => LibraryScope::Favorites,
                2 => LibraryScope::Archived,
                _ => LibraryScope::Libraries,
            };
            manager.redraw();
        });
    }
    let inspector_toggle = gtk::ToggleButton::new();
    inspector_toggle.set_icon_name("sidebar-show-right-symbolic");
    inspector_toggle.add_css_class("flat");
    inspector_toggle.set_tooltip_text(Some("Show or hide the library details (F9)"));
    inspector_toggle.update_property(&[gtk::accessible::Property::Label("Library details")]);
    split
        .bind_property("show-sidebar", &inspector_toggle, "active")
        .bidirectional()
        .sync_create()
        .build();

    toolbar.append(&new);
    toolbar.append(&separator());
    toolbar.append(&open);
    toolbar.append(&rename);
    toolbar.append(&favourite);
    toolbar.append(&archive);
    toolbar.append(&remove);
    toolbar.append(&separator());
    toolbar.append(&backup);
    toolbar.append(&more);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    toolbar.append(&spacer);
    toolbar.append(&scope);
    toolbar.append(&search);
    toolbar.append(&inspector_toggle);

    {
        let manager = Rc::downgrade(&manager);
        search.connect_search_changed(move |entry| {
            if let Some(manager) = manager.upgrade() {
                manager.view.borrow_mut().search = entry.text().to_string();
                manager.redraw();
            }
        });
    }

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    footer.add_css_class("library-manager-footer");
    footer.append(&summary);
    footer.append(&status);

    let table_column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    table_column.append(&table_stack);
    table_column.append(&footer);
    split.set_content(Some(&table_column));
    split.set_sidebar(Some(&manager.inspector.root));

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_css_class("library-manager");
    root.append(&toolbar);
    root.append(&split);
    root.insert_action_group("libraries", Some(&manager.actions));
    add_shortcuts(&root, &PAGE_SHORTCUTS, gtk::ShortcutScope::Local);
    add_shortcuts(&table, &TABLE_SHORTCUTS, gtk::ShortcutScope::Local);

    // Narrow windows: the inspector floats over the table and toolbar
    // buttons drop their labels.
    let bin = adw::BreakpointBin::new();
    bin.set_size_request(480, 360);
    bin.set_child(Some(&root));
    let icons_only = adw::Breakpoint::new(
        adw::BreakpointCondition::parse("max-width: 1060sp").expect("valid breakpoint"),
    );
    icons_only.add_setter(&search, "width-chars", Some(&10.to_value()));
    for (content, _) in &labelled {
        icons_only.add_setter(content, "label", Some(&"".to_value()));
    }
    // Beside the inspector there is no room for every column; Description
    // is the one the inspector repeats, so Status stays visible.
    if let Some((_, description)) = manager
        .columns
        .iter()
        .find(|(sort, _)| *sort == SortColumn::Description)
    {
        icons_only.add_setter(description, "visible", Some(&false.to_value()));
    }
    bin.add_breakpoint(icons_only);
    let narrow = adw::Breakpoint::new(
        adw::BreakpointCondition::parse("max-width: 860sp").expect("valid breakpoint"),
    );
    narrow.add_setter(&search, "width-chars", Some(&10.to_value()));
    for (content, _) in &labelled {
        narrow.add_setter(content, "label", Some(&"".to_value()));
    }
    narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
    narrow.add_setter(&split, "show-sidebar", Some(&false.to_value()));
    bin.add_breakpoint(narrow);

    {
        let manager = Rc::downgrade(&manager);
        manager_selection_changed(&manager);
    }
    {
        let manager = Rc::downgrade(&manager);
        table.connect_activate(move |_, position| {
            if let Some(manager) = manager.upgrade() {
                manager.select_position(position);
                manager.activate("open");
            }
        });
    }
    {
        let manager = Rc::downgrade(&manager);
        if let Some(sorter) = table.sorter().and_downcast::<gtk::ColumnViewSorter>() {
            sorter.connect_changed(move |sorter, _| {
                if let Some(manager) = manager.upgrade() {
                    manager.sort_changed(sorter);
                }
            });
        }
    }
    // Every showing of the page re-probes status and stats: a drive may have
    // been plugged in. Unchanged libraries answer from the cache.
    {
        let manager = Rc::downgrade(&manager);
        bin.connect_map(move |_| {
            if let Some(manager) = manager.upgrade() {
                manager.reload();
            }
        });
    }
    manager.reload();
    if let Some(open) = manager.rows.borrow().iter().find(|row| row.open) {
        manager.selected.replace(Some(open.entry.id.clone()));
    }
    manager.sync_sort_indicator();
    manager.redraw();
    // Keep the manager alive as long as the page.
    unsafe {
        bin.set_data("library-manager", manager);
    }
    bin.upcast()
}

fn manager_selection_changed(manager: &Weak<Manager>) {
    let Some(strong) = manager.upgrade() else {
        return;
    };
    let manager = manager.clone();
    strong.selection.connect_selected_notify(move |selection| {
        let Some(manager) = manager.upgrade() else {
            return;
        };
        if manager.syncing.get() {
            return;
        }
        let id = selection
            .selected_item()
            .and_downcast::<glib::BoxedAnyObject>()
            .map(|item| item.borrow::<String>().clone());
        manager.selected.replace(id);
        manager.selection_changed();
    });
}

fn separator() -> gtk::Separator {
    let separator = gtk::Separator::new(gtk::Orientation::Vertical);
    separator.set_margin_start(4);
    separator.set_margin_end(4);
    separator.set_margin_top(6);
    separator.set_margin_bottom(6);
    separator
}

fn icon_button(icon: &str, action: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.add_css_class("flat");
    button.set_action_name(Some(action));
    button.set_tooltip_text(Some(tooltip));
    button.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    button
}

fn add_shortcuts(widget: &impl IsA<gtk::Widget>, keys: &[(&str, &str)], scope: gtk::ShortcutScope) {
    let controller = gtk::ShortcutController::new();
    controller.set_scope(scope);
    for (trigger, action) in keys {
        controller.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string(trigger),
            Some(gtk::NamedAction::new(action)),
        ));
    }
    widget.add_controller(controller);
}

fn item_id(item: &glib::Object) -> Option<String> {
    item.downcast_ref::<gtk::ListItem>()?
        .item()
        .and_downcast::<glib::BoxedAnyObject>()
        .map(|boxed| boxed.borrow::<String>().clone())
}

/// A cell child that remembers which library it shows and opens the
/// context menu on right-click.
fn cell_box(manager: Weak<Manager>, orientation: gtk::Orientation) -> gtk::Box {
    let cell = gtk::Box::new(orientation, 8);
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_SECONDARY);
    let weak_cell = cell.downgrade();
    click.connect_pressed(move |gesture, _, x, y| {
        let (Some(manager), Some(cell)) = (manager.upgrade(), weak_cell.upgrade()) else {
            return;
        };
        let id = cell.widget_name().to_string();
        if id.is_empty() {
            return;
        }
        gesture.set_state(gtk::EventSequenceState::Claimed);
        manager.select_id(&id);
        let point = cell
            .compute_point(
                &manager.table_stack,
                &gtk::graphene::Point::new(x as f32, y as f32),
            )
            .unwrap_or_else(|| gtk::graphene::Point::new(x as f32, y as f32));
        manager.context_menu(point.x() as i32, point.y() as i32);
    });
    cell.add_controller(click);
    cell
}

fn table_column(manager: Weak<Manager>, column: SortColumn, title: &str) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    {
        let manager = manager.clone();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
            let cell = cell_box(manager.clone(), gtk::Orientation::Horizontal);
            match column {
                SortColumn::Name => {
                    cell.append(&gtk::Image::from_icon_name(
                        "x-office-address-book-symbolic",
                    ));
                    let name = gtk::Label::new(None);
                    name.set_xalign(0.0);
                    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    name.set_hexpand(true);
                    cell.append(&name);
                }
                SortColumn::Status => {
                    let pill = gtk::Label::new(None);
                    pill.add_css_class("library-status");
                    pill.set_halign(gtk::Align::Start);
                    pill.set_valign(gtk::Align::Center);
                    cell.append(&pill);
                }
                _ => {
                    let label = gtk::Label::new(None);
                    label.set_hexpand(true);
                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    if matches!(column, SortColumn::Photos | SortColumn::Folders) {
                        label.set_xalign(1.0);
                        label.add_css_class("numeric");
                    } else {
                        label.set_xalign(0.0);
                        label.add_css_class("dim-label");
                    }
                    cell.append(&label);
                }
            }
            item.set_child(Some(&cell));
        });
    }
    factory.connect_bind(move |_, item| {
        let Some(manager) = manager.upgrade() else {
            return;
        };
        let Some(id) = item_id(item) else {
            return;
        };
        let Some(cell) = item
            .downcast_ref::<gtk::ListItem>()
            .and_then(|item| item.child())
            .and_downcast::<gtk::Box>()
        else {
            return;
        };
        cell.set_widget_name(&id);
        let rows = manager.rows.borrow();
        let Some(row) = rows.iter().find(|row| row.entry.id == id) else {
            return;
        };
        let status = row.status();
        cell.set_tooltip_text(Some(&format!(
            "{}\n{}",
            row.entry.path.display(),
            status.explanation()
        )));
        match column {
            SortColumn::Name => {
                let name = cell.first_child().and_then(|icon| icon.next_sibling());
                if let Some(name) = name.and_downcast::<gtk::Label>() {
                    name.set_text(&row.entry.name);
                    if row.open {
                        name.add_css_class("heading");
                    } else {
                        name.remove_css_class("heading");
                    }
                }
                cell.set_opacity(if row.entry.archived && !row.open {
                    0.6
                } else {
                    1.0
                });
            }
            SortColumn::Status => {
                if let Some(pill) = cell.first_child().and_downcast::<gtk::Label>() {
                    for class in [
                        "library-status-open",
                        "library-status-available",
                        "library-status-checking",
                        "library-status-error",
                        "library-status-offline",
                    ] {
                        pill.remove_css_class(class);
                    }
                    pill.add_css_class(status.css_class());
                    pill.set_text(status.label());
                }
            }
            SortColumn::Description => {
                if let Some(label) = cell.first_child().and_downcast::<gtk::Label>() {
                    label.set_text(&row.entry.description);
                }
            }
            SortColumn::Photos | SortColumn::Folders => {
                let value = if column == SortColumn::Photos {
                    row.photos()
                } else {
                    row.folders()
                };
                let text = match (&row.stats, value) {
                    (_, Some(value)) => super::format_count(value),
                    (StatsState::Loading, None) => "…".to_owned(),
                    _ => "—".to_owned(),
                };
                if let Some(label) = cell.first_child().and_downcast::<gtk::Label>() {
                    label.set_text(&text);
                }
            }
        }
    });
    let view_column = gtk::ColumnViewColumn::new(Some(title), Some(factory));
    // A sorter only makes the header clickable; the order itself comes from
    // `library_manager::visible_rows`.
    view_column.set_sorter(Some(&gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal)));
    match column {
        SortColumn::Name => {
            view_column.set_expand(true);
            view_column.set_fixed_width(220);
        }
        SortColumn::Description => view_column.set_expand(true),
        SortColumn::Photos => view_column.set_fixed_width(96),
        SortColumn::Folders => view_column.set_fixed_width(84),
        SortColumn::Status => view_column.set_fixed_width(124),
    }
    view_column.set_resizable(true);
    view_column
}

fn favourite_column(manager: Weak<Manager>) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    {
        let manager = manager.clone();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
            let cell = cell_box(manager.clone(), gtk::Orientation::Horizontal);
            let star = gtk::Button::from_icon_name("non-starred-symbolic");
            star.add_css_class("flat");
            star.add_css_class("circular");
            star.add_css_class("library-favourite-star");
            star.set_valign(gtk::Align::Center);
            let manager = manager.clone();
            let weak_cell = cell.downgrade();
            star.connect_clicked(move |_| {
                let (Some(manager), Some(cell)) = (manager.upgrade(), weak_cell.upgrade()) else {
                    return;
                };
                let id = cell.widget_name().to_string();
                manager.select_id(&id);
                manager.toggle_favourite(&id);
            });
            cell.append(&star);
            item.set_child(Some(&cell));
        });
    }
    factory.connect_bind(move |_, item| {
        let Some(manager) = manager.upgrade() else {
            return;
        };
        let (Some(id), Some(cell)) = (
            item_id(item),
            item.downcast_ref::<gtk::ListItem>()
                .and_then(|item| item.child())
                .and_downcast::<gtk::Box>(),
        ) else {
            return;
        };
        cell.set_widget_name(&id);
        let favourite = manager
            .rows
            .borrow()
            .iter()
            .any(|row| row.entry.id == id && row.entry.favorite);
        if let Some(star) = cell.first_child().and_downcast::<gtk::Button>() {
            star.set_icon_name(if favourite {
                "starred-symbolic"
            } else {
                "non-starred-symbolic"
            });
            if favourite {
                star.add_css_class("is-favourite");
            } else {
                star.remove_css_class("is-favourite");
            }
            let tip = if favourite {
                "Remove from favourites"
            } else {
                "Add to favourites"
            };
            star.set_tooltip_text(Some(tip));
            star.update_property(&[gtk::accessible::Property::Label(tip)]);
        }
    });
    let column = gtk::ColumnViewColumn::new(None, Some(factory));
    column.set_fixed_width(44);
    column
}

fn install_actions(manager: &Rc<Manager>) {
    let names = [
        "new",
        "add-existing",
        "open",
        "rename",
        "favorite",
        "archive",
        "remove",
        "backup",
        "restore",
        "show-in-files",
        "copy-path",
        "show-db-files",
        "remove-others",
        "maintenance",
        "focus-search",
        "toggle-inspector",
    ];
    for name in names {
        // Favourite and Archive carry the selected library's mark as their
        // state, so menus show it as a check.
        let action = if matches!(name, "favorite" | "archive") {
            gio::SimpleAction::new_stateful(name, None, &false.to_variant())
        } else {
            gio::SimpleAction::new(name, None)
        };
        let weak = Rc::downgrade(manager);
        action.connect_activate(move |_, _| {
            if let Some(manager) = weak.upgrade() {
                manager.run(name);
            }
        });
        manager.actions.add_action(&action);
    }
}

impl Manager {
    fn activate(&self, name: &str) {
        gio::prelude::ActionGroupExt::activate_action(&self.actions, name, None);
    }

    fn set_enabled(&self, name: &str, enabled: bool) {
        if let Some(action) = self
            .actions
            .lookup_action(name)
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(enabled);
        }
    }

    fn selected_row(&self) -> Option<LibraryRow> {
        let selected = self.selected.borrow();
        let id = selected.as_deref()?;
        self.rows
            .borrow()
            .iter()
            .find(|row| row.entry.id == id)
            .cloned()
    }

    fn refresh_fn(self: &Rc<Self>) -> Rc<dyn Fn()> {
        let weak = Rc::downgrade(self);
        Rc::new(move || {
            if let Some(manager) = weak.upgrade() {
                manager.reload();
            }
        })
    }

    /// Re-read the registry (cheap, one JSON file) and queue every library
    /// for a status and stats probe on the worker.
    fn reload(self: &Rc<Self>) {
        let open_id = crate::db::active_library().ok().map(|library| library.id);
        let libraries = match crate::db::known_libraries() {
            Ok(libraries) => libraries,
            Err(error) => {
                self.status
                    .set_text(&format!("Could not read the library list: {error:#}"));
                Vec::new()
            }
        };
        let previous = self.rows.take();
        let rows: Vec<LibraryRow> = libraries
            .into_iter()
            .map(|entry| {
                let open = open_id.as_deref() == Some(entry.id.as_str());
                match previous.iter().find(|row| row.entry.id == entry.id) {
                    Some(old) => LibraryRow {
                        entry,
                        open,
                        ..old.clone()
                    },
                    None => LibraryRow::new(entry, open),
                }
            })
            .collect();
        let requests: Vec<(String, std::path::PathBuf)> = rows
            .iter()
            .map(|row| (row.entry.id.clone(), row.entry.path.clone()))
            .collect();
        self.rows.replace(rows);
        {
            let mut awaiting = self.awaiting.borrow_mut();
            awaiting.extend(requests.iter().map(|(id, _)| id.clone()));
        }
        if let Some(row) = self.selected_row() {
            self.loader.prioritise(&row.entry.id, &row.entry.path);
        }
        self.loader.request(requests);
        self.ensure_polling();
        self.redraw();
    }

    /// Collect worker results while probes are outstanding; stop when none
    /// are left so an idle page costs nothing.
    fn ensure_polling(self: &Rc<Self>) {
        if self.polling.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(60), move || {
            let Some(manager) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let mut changed = false;
            loop {
                let probe = manager.probes.borrow().try_recv();
                match probe {
                    Ok(probe) => {
                        manager.apply_probe(probe);
                        changed = true;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        manager.awaiting.borrow_mut().clear();
                        break;
                    }
                }
            }
            if changed {
                manager.redraw_values();
            }
            if manager.awaiting.borrow().is_empty() {
                manager.polling.set(false);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn apply_probe(&self, probe: LibraryProbe) {
        self.awaiting.borrow_mut().remove(&probe.id);
        let mut rows = self.rows.borrow_mut();
        let Some(row) = rows.iter_mut().find(|row| row.entry.id == probe.id) else {
            return;
        };
        row.availability = Some(probe.availability);
        row.stats = match probe.stats {
            None => StatsState::Unavailable,
            Some(Ok(stats)) => StatsState::Ready(stats),
            Some(Err(error)) => StatsState::Failed(error),
        };
    }

    /// New values for existing rows: re-sort only when the order depends on
    /// them, otherwise rebind the cells in place (selection and scroll stay).
    fn redraw_values(&self) {
        if matches!(
            self.view.borrow().sort,
            SortColumn::Photos | SortColumn::Folders | SortColumn::Status
        ) {
            self.redraw();
            return;
        }
        let count = self.store.n_items();
        self.syncing.set(true);
        self.store.items_changed(0, count, count);
        self.restore_selection();
        self.syncing.set(false);
        self.update_summary();
        self.selection_changed();
    }

    /// Rebuild the table order from the pure decisions, keeping the selected
    /// library selected and the scroll position.
    fn redraw(&self) {
        let rows = self.rows.borrow();
        let view = self.view.borrow().clone();
        let order = visible_rows(&rows, &view);
        let items: Vec<glib::BoxedAnyObject> = order
            .iter()
            .map(|&index| glib::BoxedAnyObject::new(rows[index].entry.id.clone()))
            .collect();
        drop(rows);
        let scroll = self.scroller.vadjustment().value();
        self.syncing.set(true);
        self.store.splice(0, self.store.n_items(), &items);
        self.restore_selection();
        self.syncing.set(false);
        self.scroller.vadjustment().set_value(scroll);
        if items.is_empty() {
            let (title, description) = if !view.search.trim().is_empty() {
                ("No Matching Libraries", "Try a different search.")
            } else {
                match view.scope {
                    LibraryScope::Favorites => (
                        "No Favourites",
                        "Star a library to keep it at the top of the library switcher.",
                    ),
                    LibraryScope::Archived => (
                        "No Archived Libraries",
                        "Archive libraries you rarely use to keep the list short.",
                    ),
                    LibraryScope::Libraries => (
                        "No Libraries",
                        "Create a library or add an existing database.",
                    ),
                }
            };
            self.empty.set_title(title);
            self.empty.set_description(Some(description));
            self.table_stack.set_visible_child_name("empty");
        } else {
            self.table_stack.set_visible_child_name("table");
        }
        self.update_summary();
        self.selection_changed();
    }

    fn restore_selection(&self) {
        let selected = self.selected.borrow().clone();
        let position = selected.and_then(|id| {
            (0..self.store.n_items()).find(|&position| {
                self.store
                    .item(position)
                    .and_downcast::<glib::BoxedAnyObject>()
                    .is_some_and(|item| *item.borrow::<String>() == id)
            })
        });
        self.selection
            .set_selected(position.unwrap_or(gtk::INVALID_LIST_POSITION));
        // A library the search or view hides is no longer the selection:
        // the toolbar must never act on a row the user cannot see.
        if position.is_none() {
            self.selected.replace(None);
        }
    }

    fn select_position(&self, position: u32) {
        if self.selection.selected() != position {
            self.selection.set_selected(position);
        }
    }

    fn select_id(&self, id: &str) {
        let position = (0..self.store.n_items()).find(|&position| {
            self.store
                .item(position)
                .and_downcast::<glib::BoxedAnyObject>()
                .is_some_and(|item| *item.borrow::<String>() == id)
        });
        if let Some(position) = position {
            self.select_position(position);
        }
    }

    fn update_summary(&self) {
        let rows = self.rows.borrow();
        let favourites = rows.iter().filter(|row| row.entry.favorite).count();
        let archived = rows.iter().filter(|row| row.entry.archived).count();
        let shown = self.store.n_items() as usize;
        let mut parts = vec![if shown == rows.len() {
            format!(
                "{} librar{}",
                rows.len(),
                if rows.len() == 1 { "y" } else { "ies" }
            )
        } else {
            format!("{shown} of {} libraries", rows.len())
        }];
        if favourites > 0 {
            parts.push(format!("{favourites} favourite{}", plural(favourites)));
        }
        if archived > 0 {
            parts.push(format!("{archived} archived"));
        }
        if let Some(open) = rows.iter().find(|row| row.open) {
            parts.push(format!("Open: {}", open.entry.name));
        }
        self.summary.set_text(&parts.join("  ·  "));
    }

    fn selection_changed(&self) {
        let row = self.selected_row();
        if let Some(row) = row.as_ref() {
            self.loader.prioritise(&row.entry.id, &row.entry.path);
        }
        let allowed = commands(row.as_ref());
        self.set_enabled("open", allowed.open);
        self.set_enabled("rename", allowed.rename);
        self.set_enabled("remove", allowed.remove);
        self.set_enabled("backup", allowed.backup && !self.backup_running.get());
        self.set_enabled("show-in-files", allowed.show_in_files);
        self.set_enabled("copy-path", row.is_some());
        self.set_enabled("favorite", allowed.favorite);
        self.set_enabled("archive", allowed.archive);
        let favourite = row.as_ref().is_some_and(|row| row.entry.favorite);
        let archived_mark = row.as_ref().is_some_and(|row| row.entry.archived);
        for (name, value) in [("favorite", favourite), ("archive", archived_mark)] {
            if let Some(action) = self
                .actions
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_state(&value.to_variant());
            }
        }
        self.favourite_button.set_icon_name(if favourite {
            "starred-symbolic"
        } else {
            "non-starred-symbolic"
        });
        let tip = if favourite {
            "Remove from favourites (Ctrl+D)"
        } else {
            "Add to favourites (Ctrl+D)"
        };
        self.favourite_button.set_tooltip_text(Some(tip));
        self.favourite_button
            .update_property(&[gtk::accessible::Property::Label(tip)]);
        let archived = row.as_ref().is_some_and(|row| row.entry.archived);
        let tip = if archived {
            "Unarchive: list this library again"
        } else {
            "Archive: hide this library from the list and the switcher"
        };
        self.archive_button.set_tooltip_text(Some(tip));
        self.archive_button
            .update_property(&[gtk::accessible::Property::Label(tip)]);
        let others = self.rows.borrow().iter().filter(|row| !row.open).count();
        self.set_enabled("remove-others", others > 0);
        self.inspector.show(row.as_ref());
    }

    fn sort_changed(&self, sorter: &gtk::ColumnViewSorter) {
        if self.syncing.get() {
            return;
        }
        let clicked = sorter.primary_sort_column().and_then(|column| {
            self.columns
                .iter()
                .find(|(_, candidate)| *candidate == column)
                .map(|(sort, _)| *sort)
        });
        let Some(clicked) = clicked else {
            return;
        };
        {
            let mut view = self.view.borrow_mut();
            if view.sort == clicked {
                view.descending = sorter.primary_sort_order() == gtk::SortType::Descending;
            } else {
                view.sort_by(clicked);
            }
        }
        self.sync_sort_indicator();
        self.redraw();
    }

    /// Show the pure module's sort on the column header arrows.
    fn sync_sort_indicator(&self) {
        let view = self.view.borrow().clone();
        let Some((_, column)) = self.columns.iter().find(|(sort, _)| *sort == view.sort) else {
            return;
        };
        self.syncing.set(true);
        self.table.sort_by_column(
            Some(column),
            if view.descending {
                gtk::SortType::Descending
            } else {
                gtk::SortType::Ascending
            },
        );
        self.syncing.set(false);
    }

    fn context_menu(&self, x: i32, y: i32) {
        self.context_menu
            .set_pointing_to(Some(&gtk::gdk::Rectangle::new(x, y, 1, 1)));
        self.context_menu.popup();
    }

    fn run(self: &Rc<Self>, name: &str) {
        let refresh = self.refresh_fn();
        let status = self.status.clone();
        match name {
            "new" => super::database::create_dialog(
                &self.parent,
                status,
                refresh,
                self.management.clone(),
            ),
            "add-existing" => super::database::add_existing_dialog(
                &self.parent,
                status,
                refresh,
                self.management.clone(),
            ),
            "restore" => super::database::restore_dialog(
                &self.parent,
                status,
                refresh,
                self.management.clone(),
            ),
            "show-db-files" => match crate::db::default_library_database_files() {
                Ok(files) => super::database::show_default_database_files(
                    &self.parent,
                    files,
                    self.management.clone(),
                    status,
                    refresh,
                ),
                Err(error) => status.set_text(&format!(
                    "Could not list database files in PIC’s default data folder: {error:#}"
                )),
            },
            "remove-others" => {
                super::database::remove_other_libraries(&self.parent, status, refresh)
            }
            "maintenance" => (self.inspector.open_maintenance)(),
            "focus-search" => {
                self.search.grab_focus();
            }
            "toggle-inspector" => self.split.set_show_sidebar(!self.split.shows_sidebar()),
            _ => {
                if let Some(row) = self.selected_row() {
                    self.run_on_selected(name, row);
                }
            }
        }
    }

    fn run_on_selected(self: &Rc<Self>, name: &str, row: LibraryRow) {
        let allowed = commands(Some(&row));
        match name {
            "open" if allowed.open => self.open_library(&row.entry),
            "rename" => {
                self.split.set_show_sidebar(true);
                self.inspector.focus_name();
            }
            "favorite" => self.toggle_favourite(&row.entry.id),
            "archive" if allowed.archive => {
                let archived = !row.entry.archived;
                match crate::db::mark_library(&row.entry.id, LibraryMark::Archived(archived)) {
                    Ok(entry) => {
                        self.status.set_text(&if archived {
                            format!(
                                "Archived {}. Choose Archived in the list filter to see it.",
                                entry.name
                            )
                        } else {
                            format!("{} is back in the library list.", entry.name)
                        });
                        self.reload();
                    }
                    Err(error) => self
                        .status
                        .set_text(&format!("Could not change the archive mark: {error:#}")),
                }
            }
            "remove" if allowed.remove => self.confirm_remove(row.entry),
            "backup" if allowed.backup => self.backup(row.entry),
            "show-in-files" if allowed.show_in_files => {
                let target = if row.entry.path.is_file() {
                    gio::File::for_path(&row.entry.path)
                } else {
                    match row.entry.path.parent() {
                        Some(folder) => gio::File::for_path(folder),
                        None => return,
                    }
                };
                let launcher = gtk::FileLauncher::new(Some(&target));
                let status = self.status.clone();
                let reveal = row.entry.path.is_file();
                let done = move |result: Result<(), glib::Error>| {
                    if let Err(error) = result {
                        status.set_text(&format!("Could not show the database: {error}"));
                    }
                };
                if reveal {
                    launcher.open_containing_folder(
                        Some(&self.parent),
                        None::<&gio::Cancellable>,
                        done,
                    );
                } else {
                    launcher.launch(Some(&self.parent), None::<&gio::Cancellable>, done);
                }
            }
            "copy-path" => {
                self.parent
                    .clipboard()
                    .set_text(&row.entry.path.display().to_string());
                self.status.set_text("Database path copied.");
            }
            _ => {}
        }
    }

    fn open_library(&self, entry: &LibraryEntry) {
        match (self.management.switch_library)(&entry.id) {
            // The main window resets Settings after a switch; nothing to
            // update here.
            Ok(()) => {}
            Err(error) => super::database::show_library_error(
                &self.parent,
                &self.status,
                "Could not open library",
                &if entry.path.is_file() {
                    error
                } else {
                    format!(
                        "{} could not be found at:\n{}\n\nIf it was moved, use Add Existing to select its new location.",
                        entry.name,
                        entry.path.display()
                    )
                },
            ),
        }
    }

    fn toggle_favourite(self: &Rc<Self>, id: &str) {
        let Some(row) = self
            .rows
            .borrow()
            .iter()
            .find(|row| row.entry.id == id)
            .cloned()
        else {
            return;
        };
        match crate::db::mark_library(id, LibraryMark::Favorite(!row.entry.favorite)) {
            Ok(entry) => {
                self.status.set_text(&if entry.favorite {
                    format!("{} added to favourites.", entry.name)
                } else {
                    format!("{} removed from favourites.", entry.name)
                });
                self.reload();
            }
            Err(error) => self
                .status
                .set_text(&format!("Could not change the favourite mark: {error:#}")),
        }
    }

    fn save_details(self: &Rc<Self>, name: &str, description: &str) {
        let Some(row) = self.selected_row() else {
            return;
        };
        match crate::db::update_library_details(&row.entry.id, name, description) {
            Ok(entry) => {
                self.status.set_text(&format!("Saved {}.", entry.name));
                self.reload();
            }
            Err(error) => {
                self.status
                    .set_text(&format!("Could not save library details: {error:#}"));
                self.inspector.show(Some(&row));
            }
        }
    }

    fn confirm_remove(self: &Rc<Self>, entry: LibraryEntry) {
        let dialog = adw::AlertDialog::new(
            Some(&format!("Remove “{}” from PIC?", entry.name)),
            Some(&format!(
                "The library leaves PIC’s list. Its database stays on disk at\n{}\nand none of its photos are touched. Add it again at any time with Add Existing.",
                entry.path.display()
            )),
        );
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("remove", "Remove Library");
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        dialog.connect_response(Some("remove"), move |_, _| {
            let Some(manager) = weak.upgrade() else {
                return;
            };
            match crate::db::remove_library_from_registry(&entry.id) {
                Ok(removed) => {
                    manager.status.set_text(&format!(
                        "Removed {} from PIC. Its database remains on disk.",
                        removed.name
                    ));
                    manager.selected.replace(None);
                    manager.reload();
                }
                Err(error) => manager
                    .status
                    .set_text(&format!("Could not remove the library: {error:#}")),
            }
        });
        dialog.present(Some(&self.parent));
    }

    fn backup(self: &Rc<Self>, entry: LibraryEntry) {
        let weak = Rc::downgrade(self);
        super::database::backup_dialog(
            &self.parent,
            entry,
            self.status.clone(),
            Rc::new(move |running| {
                if let Some(manager) = weak.upgrade() {
                    manager.backup_running.set(running);
                    manager.selection_changed();
                }
            }),
        );
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

/// The collapsible details panel for the selected library.
struct Inspector {
    root: gtk::Widget,
    stack: gtk::Stack,
    title: gtk::Label,
    path: gtk::Label,
    badges: gtk::Box,
    name: adw::EntryRow,
    description: adw::EntryRow,
    tiles: Vec<(gtk::Label, gtk::Label)>,
    date_range: gtk::Label,
    photo_size: gtk::Label,
    types: gtk::Box,
    types_note: gtk::Label,
    location: gtk::Label,
    database_size: gtk::Label,
    last_backup: gtk::Label,
    cache_location: gtk::Label,
    open_button: gtk::Button,
    filling: Rc<Cell<bool>>,
    open_maintenance: Rc<dyn Fn()>,
}

impl Inspector {
    fn new(manager: Weak<Manager>, open_maintenance: Rc<dyn Fn()>) -> Self {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 18);
        body.add_css_class("library-inspector-body");

        // Header: icon, name, path, badges.
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let icon = gtk::Image::from_icon_name("x-office-address-book-symbolic");
        icon.set_pixel_size(40);
        icon.add_css_class("library-inspector-icon");
        icon.set_valign(gtk::Align::Start);
        header.append(&icon);
        let heading = gtk::Box::new(gtk::Orientation::Vertical, 4);
        heading.set_hexpand(true);
        let title = gtk::Label::new(None);
        title.set_xalign(0.0);
        title.set_wrap(true);
        title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        title.add_css_class("title-3");
        heading.append(&title);
        let badges = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        heading.append(&badges);
        header.append(&heading);
        body.append(&header);

        let path = gtk::Label::new(None);
        path.set_visible(false);

        // Details: name and description, saved with the apply button.
        let details = adw::PreferencesGroup::new();
        details.set_title("Details");
        let name = adw::EntryRow::new();
        name.set_title("Name");
        name.set_show_apply_button(true);
        let description = adw::EntryRow::new();
        description.set_title("Description");
        description.set_show_apply_button(true);
        details.add(&name);
        details.add(&description);
        body.append(&details);

        // Statistics tiles.
        let stats = adw::PreferencesGroup::new();
        stats.set_title("Statistics");
        let grid = gtk::Grid::new();
        grid.set_column_spacing(8);
        grid.set_row_spacing(8);
        grid.set_column_homogeneous(true);
        let mut tiles = Vec::new();
        for (index, caption) in [
            "Photos",
            "Folders",
            "Albums",
            "Favourites",
            "Edited",
            "In Trash",
        ]
        .iter()
        .enumerate()
        {
            let tile = gtk::Box::new(gtk::Orientation::Vertical, 2);
            tile.add_css_class("library-stat-tile");
            let value = gtk::Label::new(Some("…"));
            value.set_xalign(0.0);
            value.add_css_class("library-stat-value");
            value.add_css_class("numeric");
            let label = gtk::Label::new(Some(caption));
            label.set_xalign(0.0);
            label.add_css_class("caption");
            label.add_css_class("dim-label");
            tile.append(&value);
            tile.append(&label);
            grid.attach(&tile, (index % 3) as i32, (index / 3) as i32, 1, 1);
            tiles.push((value, label));
        }
        stats.add(&grid);
        let facts = gtk::Grid::new();
        facts.set_column_spacing(12);
        facts.set_row_spacing(4);
        facts.set_margin_top(10);
        let photo_size = fact_row(&facts, 0, "Photo files");
        let date_range = fact_row(&facts, 1, "Taken");
        stats.add(&facts);
        body.append(&stats);

        // File types.
        let types_group = adw::PreferencesGroup::new();
        types_group.set_title("File Types");
        let types = gtk::Box::new(gtk::Orientation::Vertical, 8);
        types_group.add(&types);
        let types_note = gtk::Label::new(None);
        types_note.set_xalign(0.0);
        types_note.set_wrap(true);
        types_note.add_css_class("dim-label");
        types_group.add(&types_note);
        body.append(&types_group);

        // Storage: database location, size, backups, cache.
        let storage = adw::PreferencesGroup::new();
        storage.set_title("Storage");
        let storage_grid = gtk::Grid::new();
        storage_grid.set_column_spacing(12);
        storage_grid.set_row_spacing(6);
        let location = fact_row(&storage_grid, 0, "Database");
        location.set_selectable(true);
        location.set_wrap(true);
        location.set_wrap_mode(gtk::pango::WrapMode::Char);
        location.set_ellipsize(gtk::pango::EllipsizeMode::None);
        let database_size = fact_row(&storage_grid, 1, "Size");
        let last_backup = fact_row(&storage_grid, 2, "Auto backup");
        let cache_location = fact_row(&storage_grid, 3, "Thumbnails");
        cache_location.set_wrap(true);
        cache_location.set_wrap_mode(gtk::pango::WrapMode::Char);
        cache_location.set_ellipsize(gtk::pango::EllipsizeMode::None);
        storage.add(&storage_grid);
        let storage_actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        storage_actions.set_margin_top(10);
        for (label, action) in [
            ("Show in Files", "libraries.show-in-files"),
            ("Copy Path", "libraries.copy-path"),
            ("Maintenance…", "libraries.maintenance"),
        ] {
            let button = gtk::Button::with_label(label);
            button.set_action_name(Some(action));
            button.add_css_class("flat");
            storage_actions.append(&button);
        }
        storage.add(&storage_actions);
        body.append(&storage);

        // Commands for the selected library.
        let commands_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        commands_box.set_homogeneous(true);
        let open_button = gtk::Button::with_label(command_label("open"));
        open_button.set_action_name(Some("libraries.open"));
        open_button.add_css_class("suggested-action");
        let backup = gtk::Button::with_label(command_label("backup"));
        backup.set_action_name(Some("libraries.backup"));
        commands_box.append(&open_button);
        commands_box.append(&backup);
        body.append(&commands_box);
        let remove = gtk::Button::with_label(command_label("remove"));
        remove.set_action_name(Some("libraries.remove"));
        remove.add_css_class("destructive-action");
        remove.set_tooltip_text(Some(
            "Remove from PIC’s list. The database file and the photos stay on disk.",
        ));
        body.append(&remove);

        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&body));

        let placeholder = adw::StatusPage::new();
        placeholder.set_icon_name(Some("x-office-address-book-symbolic"));
        placeholder.set_title("No Library Selected");
        placeholder.set_description(Some("Select a library to see its details."));
        placeholder.add_css_class("compact");

        let stack = gtk::Stack::new();
        stack.add_named(&scroll, Some("details"));
        stack.add_named(&placeholder, Some("empty"));
        stack.add_css_class("library-inspector");
        stack.set_size_request(280, -1);

        let filling = Rc::new(Cell::new(false));
        for entry in [&name, &description] {
            let manager = manager.clone();
            let name = name.clone();
            let description = description.clone();
            let filling = filling.clone();
            entry.connect_apply(move |_| {
                if filling.get() {
                    return;
                }
                if let Some(manager) = manager.upgrade() {
                    manager.save_details(&name.text(), &description.text());
                }
            });
        }

        Self {
            root: stack.clone().upcast(),
            stack,
            title,
            path,
            badges,
            name,
            description,
            tiles,
            date_range,
            photo_size,
            types,
            types_note,
            location,
            database_size,
            last_backup,
            cache_location,
            open_button,
            filling,
            open_maintenance,
        }
    }

    fn focus_name(&self) {
        self.name.grab_focus();
    }

    fn show(&self, row: Option<&LibraryRow>) {
        let Some(row) = row else {
            self.stack.set_visible_child_name("empty");
            return;
        };
        self.stack.set_visible_child_name("details");
        let entry = &row.entry;
        self.title.set_text(&entry.name);
        self.path.set_text(&entry.path.display().to_string());

        while let Some(child) = self.badges.first_child() {
            self.badges.remove(&child);
        }
        let status = row.status();
        let pill = gtk::Label::new(Some(status.label()));
        pill.add_css_class("library-status");
        pill.add_css_class(status.css_class());
        pill.set_tooltip_text(Some(status.explanation()));
        self.badges.append(&pill);
        if entry.favorite {
            let star = gtk::Image::from_icon_name("starred-symbolic");
            star.add_css_class("library-favourite-mark");
            star.set_tooltip_text(Some("Favourite"));
            self.badges.append(&star);
        }
        if entry.archived {
            let archived = gtk::Label::new(Some("Archived"));
            archived.add_css_class("library-status");
            archived.add_css_class("library-status-checking");
            self.badges.append(&archived);
        }

        // Only rewrite the entries when another library is shown, so a
        // stats update never discards text being typed.
        if self.name.widget_name() != entry.id.as_str()
            || (!self.name.has_focus() && !self.description.has_focus())
        {
            self.filling.set(true);
            self.name.set_text(&entry.name);
            self.description.set_text(&entry.description);
            self.name.set_widget_name(&entry.id);
            self.filling.set(false);
        }

        let stats = row.stats();
        let values = stats.map(|stats| {
            [
                stats.photos,
                stats.folders,
                stats.albums,
                stats.favorites,
                stats.edited,
                stats.trashed,
            ]
        });
        let placeholder = match &row.stats {
            StatsState::Loading => "…",
            _ => "—",
        };
        for (index, (value, _)) in self.tiles.iter().enumerate() {
            value.set_text(
                &values
                    .map(|values| super::format_count(values[index]))
                    .unwrap_or_else(|| placeholder.to_owned()),
            );
        }
        self.photo_size.set_text(
            &stats
                .map(|stats| super::format_bytes(stats.photo_bytes))
                .unwrap_or_else(|| placeholder.to_owned()),
        );
        self.date_range.set_text(
            &stats
                .and_then(|stats| {
                    date_range_text(stats.first_taken.as_deref(), stats.last_taken.as_deref())
                })
                .unwrap_or_else(|| {
                    if stats.is_some() {
                        "No dates recorded".to_owned()
                    } else {
                        placeholder.to_owned()
                    }
                }),
        );

        while let Some(child) = self.types.first_child() {
            self.types.remove(&child);
        }
        let shares = stats
            .map(|stats| file_type_shares(&stats.file_types, 5))
            .unwrap_or_default();
        for (name, count, share) in &shares {
            let line = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let labels = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let kind = gtk::Label::new(Some(name));
            kind.set_xalign(0.0);
            kind.set_hexpand(true);
            let amount = gtk::Label::new(Some(&format!(
                "{}  ·  {:.0}%",
                super::format_count(*count),
                share * 100.0
            )));
            amount.add_css_class("dim-label");
            amount.add_css_class("numeric");
            labels.append(&kind);
            labels.append(&amount);
            let bar = gtk::LevelBar::new();
            bar.set_min_value(0.0);
            bar.set_max_value(1.0);
            bar.set_value(*share);
            bar.add_css_class("library-type-bar");
            bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_LOW));
            bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_HIGH));
            bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_FULL));
            line.append(&labels);
            line.append(&bar);
            self.types.append(&line);
        }
        self.types_note.set_visible(shares.is_empty());
        self.types_note.set_text(match &row.stats {
            StatsState::Loading => "Reading the catalogue…",
            StatsState::Ready(_) => "This library has no photos yet.",
            StatsState::Failed(_) => "The database could not be read.",
            StatsState::Unavailable => "Connect the library’s drive to see its contents.",
        });

        self.location.set_text(&entry.path.display().to_string());
        self.database_size.set_text(
            &stats
                .map(|stats| super::format_bytes(stats.database_bytes))
                .unwrap_or_else(|| match row.availability {
                    Some(LibraryAvailability::Present) | None => placeholder.to_owned(),
                    Some(_) => status.label().to_owned(),
                }),
        );
        self.last_backup.set_text(
            &entry
                .last_automatic_backup
                .map(|time| {
                    time.with_timezone(&chrono::Local)
                        .format("%-d %b %Y, %H:%M")
                        .to_string()
                })
                .unwrap_or_else(|| "Not yet".to_owned()),
        );
        self.cache_location.set_text(
            &crate::thumbnail::cache_dir()
                .map(|dir| format!("Shared by all libraries\n{}", dir.display()))
                .unwrap_or_else(|_| "Shared by all libraries".to_owned()),
        );
        self.open_button.set_label(if row.open {
            "Open Now"
        } else {
            command_label("open")
        });
        if status == LibraryStatus::Open {
            self.open_button
                .set_tooltip_text(Some("PIC is browsing this library now"));
        } else {
            self.open_button.set_tooltip_text(None);
        }
    }
}

fn fact_row(grid: &gtk::Grid, row: i32, caption: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(caption));
    label.set_xalign(0.0);
    label.set_yalign(0.0);
    label.add_css_class("dim-label");
    let value = gtk::Label::new(Some("…"));
    value.set_xalign(0.0);
    value.set_hexpand(true);
    value.set_ellipsize(gtk::pango::EllipsizeMode::End);
    grid.attach(&label, 0, row, 1, 1);
    grid.attach(&value, 1, row, 1, 1);
    value
}
