//! Library Manager page (issue #284): the GTK adapter for
//! `settings::library_manager`.
//!
//! The open library as a compact Current library card, the other libraries
//! in a sortable list below it, and every fact about one library in an
//! on-demand Library properties dialog. The decisions (status,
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
    command_label, commands, date_range_text, file_type_shares, segment_spans, share_text, totals,
    visible_rows, LibraryRow, LibraryScope, LibraryStatus, SortColumn, StatsState, TableView,
    DESCRIPTION_COLUMN_SETTING_KEY, SORT_SETTING_KEY,
};
use super::library_manager::{parse_sort_setting, sort_setting};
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
    ("<Alt>Return", "libraries.properties"),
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
    export_running: Cell<bool>,
    actions: gio::SimpleActionGroup,
    /// Library properties, built once and presented on demand.
    dialog: adw::Dialog,
    /// The library the Properties dialog shows.
    properties_id: RefCell<Option<String>>,
    current: CurrentCard,
    /// Commands on the open library, for the Current library card's menu.
    current_actions: gio::SimpleActionGroup,
    context_menu: gtk::PopoverMenu,
    search: gtk::SearchEntry,
    status: gtk::Label,
    /// "N need attention" beside the Other libraries heading.
    attention: gtk::Label,
    empty: adw::StatusPage,
    table_stack: gtk::Stack,
    inspector: Inspector,
    /// The open library's settings table, for the saved view preferences.
    connection: Rc<RefCell<rusqlite::Connection>>,
    /// What the user chose; the narrow layouts hide on top of it.
    description_wanted: Cell<bool>,
    /// A responsive breakpoint is hiding the Description column.
    compact: Cell<bool>,
}

/// The open library, above the list: name, description, a line of facts.
struct CurrentCard {
    name: gtk::Label,
    description: gtk::Label,
    facts: gtk::Label,
}

/// Build the page. `open_maintenance` shows Settings > Maintenance.
pub(super) fn page(
    parent: &adw::Window,
    management: DatabaseManagement,
    open_maintenance: Rc<dyn Fn()>,
    connection: Rc<RefCell<rusqlite::Connection>>,
) -> gtk::Widget {
    let saved_bool = |key| super::saved_bool(&connection.borrow(), key);
    let description_wanted = saved_bool(DESCRIPTION_COLUMN_SETTING_KEY).unwrap_or(true);
    let saved_sort = crate::db::setting(&connection.borrow(), SORT_SETTING_KEY)
        .ok()
        .flatten()
        .and_then(|value| parse_sort_setting(&value));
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
    status.set_xalign(0.0);
    status.set_hexpand(true);
    status.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    status.add_css_class("dim-label");
    let attention = gtk::Label::new(None);
    attention.add_css_class("library-attention");
    attention.set_visible(false);
    let dialog = adw::Dialog::new();
    dialog.set_title("Library properties");
    dialog.set_content_width(400);
    dialog.set_content_height(620);
    dialog.add_css_class("library-properties");

    // The row context menu is built once with the page: a popover built at
    // right-click time measures itself before its actions resolve and, on
    // X11, never grows to show its last items.
    let context_model = gio::Menu::new();
    let open_section = gio::Menu::new();
    open_section.append(Some(command_label("open")), Some("libraries.open"));
    open_section.append(
        Some(command_label("properties")),
        Some("libraries.properties"),
    );
    open_section.append(Some(command_label("rename")), Some("libraries.rename"));
    context_model.append_section(None, &open_section);
    let marks_section = gio::Menu::new();
    marks_section.append(Some(command_label("favorite")), Some("libraries.favorite"));
    marks_section.append(Some(command_label("archive")), Some("libraries.archive"));
    context_model.append_section(None, &marks_section);
    let files_section = gio::Menu::new();
    files_section.append(Some(command_label("backup")), Some("libraries.backup"));
    files_section.append(
        Some(command_label("export-metadata")),
        Some("libraries.export-metadata"),
    );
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
    // Parented to a plain box around the table, never to the GtkStack: a
    // stack's dispose removes children only through its pages and spins
    // forever on a popover child. A box unparents it like any child.
    let table_area = gtk::Box::new(gtk::Orientation::Vertical, 0);
    table_area.set_vexpand(true);
    table_area.append(&table_stack);
    context_menu.set_parent(&table_area);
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
            export_running: Cell::new(false),
            actions: gio::SimpleActionGroup::new(),
            dialog: dialog.clone(),
            properties_id: RefCell::new(None),
            current: CurrentCard {
                name: gtk::Label::new(None),
                description: gtk::Label::new(None),
                facts: gtk::Label::new(None),
            },
            current_actions: gio::SimpleActionGroup::new(),
            context_menu: context_menu.clone(),
            search: search.clone(),
            status: status.clone(),
            attention: attention.clone(),
            empty,
            table_stack: table_stack.clone(),
            inspector: Inspector::new(weak.clone(), open_maintenance),
            connection: connection.clone(),
            description_wanted: Cell::new(description_wanted),
            compact: Cell::new(false),
        }
    });
    let star = favourite_column(Rc::downgrade(&manager));
    table.append_column(&star);
    for (_, column) in &manager.columns {
        table.append_column(column);
    }
    table.append_column(&more_column(Rc::downgrade(&manager)));
    install_actions(&manager);
    install_current_actions(&manager);

    // Library properties: the inspector's facts and edits in a dialog.
    let properties_view = adw::ToolbarView::new();
    properties_view.add_top_bar(&adw::HeaderBar::new());
    properties_view.set_content(Some(&manager.inspector.root));
    dialog.set_child(Some(&properties_view));
    {
        let manager = Rc::downgrade(&manager);
        dialog.connect_closed(move |_| {
            if let Some(manager) = manager.upgrade() {
                manager.inspector.finish_edits();
            }
        });
    }

    // Page heading: title, one line of purpose, and the primary action.
    let title = gtk::Label::new(Some("Libraries"));
    title.set_xalign(0.0);
    title.add_css_class("settings-page-title");
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    let subtitle = gtk::Label::new(Some(
        "Removing a library from PIC never touches its database or photos.",
    ));
    subtitle.set_xalign(0.0);
    subtitle.set_wrap(true);
    subtitle.add_css_class("dim-label");
    let heading = gtk::Box::new(gtk::Orientation::Vertical, 2);
    heading.set_hexpand(true);
    heading.append(&title);
    heading.append(&subtitle);
    // New Library, with Add Existing and Restore in its drop-down.
    let new_content = adw::ButtonContent::new();
    new_content.set_icon_name("list-add-symbolic");
    new_content.set_label("New library");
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
    new.set_tooltip_text(Some("New library (Ctrl+N)"));
    new.set_dropdown_tooltip("Add library (Ctrl+O) or restore backup");
    new.add_css_class("suggested-action");
    new.set_valign(gtk::Align::Center);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    header.add_css_class("library-manager-header");
    header.append(&heading);
    header.append(&new);

    // Current library: the open library, its key facts, Properties and a
    // menu of the commands that apply to it.
    let current_icon = gtk::Image::from_icon_name("x-office-address-book-symbolic");
    current_icon.set_pixel_size(32);
    current_icon.add_css_class("library-current-icon");
    current_icon.set_valign(gtk::Align::Center);
    let current_text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    current_text.set_hexpand(true);
    current_text.set_valign(gtk::Align::Center);
    let current = &manager.current;
    for label in [&current.name, &current.description, &current.facts] {
        label.set_xalign(0.0);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        current_text.append(label);
    }
    current.name.add_css_class("settings-section-title");
    current.description.add_css_class("dim-label");
    current.facts.add_css_class("dim-label");
    current.facts.add_css_class("dim-label");
    current.facts.add_css_class("numeric");
    let properties = gtk::Button::with_label(command_label("properties"));
    properties.set_action_name(Some("current.properties"));
    properties.set_valign(gtk::Align::Center);
    properties.set_tooltip_text(Some("Library properties"));
    let current_menu = gio::Menu::new();
    let current_marks = gio::Menu::new();
    current_marks.append(Some(command_label("rename")), Some("current.rename"));
    current_marks.append(Some(command_label("favorite")), Some("current.favorite"));
    current_menu.append_section(None, &current_marks);
    let current_files = gio::Menu::new();
    current_files.append(Some(command_label("backup")), Some("current.backup"));
    current_files.append(
        Some(command_label("export-metadata")),
        Some("current.export-metadata"),
    );
    current_files.append(
        Some(command_label("show-in-files")),
        Some("current.show-in-files"),
    );
    current_files.append(Some(command_label("copy-path")), Some("current.copy-path"));
    current_menu.append_section(None, &current_files);
    let current_more = gtk::MenuButton::new();
    current_more.set_icon_name("view-more-symbolic");
    current_more.set_menu_model(Some(&current_menu));
    current_more.add_css_class("flat");
    current_more.set_valign(gtk::Align::Center);
    current_more.set_tooltip_text(Some("Current library actions"));
    current_more.update_property(&[gtk::accessible::Property::Label(
        "Current library actions",
    )]);
    let current_card = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    current_card.add_css_class("card");
    current_card.add_css_class("library-current");
    current_card.append(&current_icon);
    current_card.append(&current_text);
    current_card.append(&properties);
    current_card.append(&current_more);
    let current_section = gtk::Box::new(gtk::Orientation::Vertical, 8);
    current_section.add_css_class("library-manager-section");
    current_section.append(&section_title("Current library"));
    current_section.append(&current_card);

    // Other libraries: heading, filter, search, Open Library and a list menu.
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    toolbar.add_css_class("library-manager-toolbar");
    toolbar.append(&section_title("Other libraries"));
    toolbar.append(&attention);
    let filter = gtk::DropDown::from_strings(&["All libraries", "Favourites", "Archived"]);
    filter.set_valign(gtk::Align::Center);
    filter.set_tooltip_text(Some("Filter libraries"));
    filter.update_property(&[gtk::accessible::Property::Label("Show")]);
    {
        let manager = Rc::downgrade(&manager);
        filter.connect_selected_notify(move |filter| {
            let Some(manager) = manager.upgrade() else {
                return;
            };
            manager.view.borrow_mut().scope = match filter.selected() {
                1 => LibraryScope::Favorites,
                2 => LibraryScope::Archived,
                _ => LibraryScope::Libraries,
            };
            manager.redraw();
        });
    }
    let open_content = adw::ButtonContent::new();
    open_content.set_icon_name("folder-open-symbolic");
    open_content.set_label(command_label("open"));
    let open = gtk::Button::new();
    open.set_child(Some(&open_content));
    open.set_action_name(Some("libraries.open"));
    open.set_valign(gtk::Align::Center);
    open.set_tooltip_text(Some("Open library (Enter or double-click)"));
    // The list's own menu: view options and commands on every library.
    let more_menu = gio::Menu::new();
    let view_section = gio::Menu::new();
    view_section.append(
        Some(command_label("show-description")),
        Some("libraries.show-description"),
    );
    more_menu.append_section(None, &view_section);
    let file_section = gio::Menu::new();
    file_section.append(
        Some(command_label("show-db-files")),
        Some("libraries.show-db-files"),
    );
    file_section.append(
        Some(command_label("maintenance")),
        Some("libraries.maintenance"),
    );
    more_menu.append_section(None, &file_section);
    let remove_section = gio::Menu::new();
    remove_section.append(
        Some(command_label("remove-others")),
        Some("libraries.remove-others"),
    );
    more_menu.append_section(None, &remove_section);
    let more = gtk::MenuButton::new();
    more.set_icon_name("view-more-symbolic");
    more.set_menu_model(Some(&more_menu));
    more.set_tooltip_text(Some("Library list options"));
    more.add_css_class("flat");
    more.set_valign(gtk::Align::Center);
    more.update_property(&[gtk::accessible::Property::Label("Library list options")]);

    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    toolbar.append(&spacer);
    toolbar.append(&filter);
    toolbar.append(&search);
    toolbar.append(&open);
    toolbar.append(&more);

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
    footer.append(&status);
    // Only messages use the footer; with none it takes no room.
    footer.set_visible(false);
    {
        // Weak: the footer owns the label, so a strong capture would keep
        // both alive after the page goes.
        let footer = footer.downgrade();
        status.connect_label_notify(move |status| {
            if let Some(footer) = footer.upgrade() {
                footer.set_visible(!status.label().is_empty());
            }
        });
    }

    table_area.add_css_class("library-manager-list");
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_css_class("library-manager");
    root.append(&header);
    root.append(&current_section);
    root.append(&toolbar);
    root.append(&table_area);
    root.append(&footer);
    root.insert_action_group("libraries", Some(&manager.actions));
    root.insert_action_group("current", Some(&manager.current_actions));
    add_shortcuts(&root, &PAGE_SHORTCUTS, gtk::ShortcutScope::Local);
    add_shortcuts(&table, &TABLE_SHORTCUTS, gtk::ShortcutScope::Local);

    // Narrower pages: Description, the optional column, steps aside so
    // Status stays visible; it comes back on its own when the page widens,
    // unless the user turned it off. The narrowest drop Folders and the
    // subtitle and shorten the search.
    let bin = adw::BreakpointBin::new();
    bin.set_size_request(480, 360);
    bin.set_child(Some(&root));
    let compact = adw::Breakpoint::new(
        adw::BreakpointCondition::parse("max-width: 900sp").expect("valid breakpoint"),
    );
    {
        let manager = Rc::downgrade(&manager);
        compact.connect_apply(move |_| {
            if let Some(manager) = manager.upgrade() {
                manager.compact.set(true);
                manager.place_description();
            }
        });
    }
    {
        let manager = Rc::downgrade(&manager);
        compact.connect_unapply(move |_| {
            if let Some(manager) = manager.upgrade() {
                manager.compact.set(false);
                manager.place_description();
            }
        });
    }
    bin.add_breakpoint(compact);
    let narrow = adw::Breakpoint::new(
        adw::BreakpointCondition::parse("max-width: 640sp").expect("valid breakpoint"),
    );
    narrow.add_setter(&search, "width-chars", Some(&8.to_value()));
    narrow.add_setter(&subtitle, "visible", Some(&false.to_value()));
    narrow.add_setter(&open_content, "label", Some(&"".to_value()));
    if let Some((_, folders)) = manager
        .columns
        .iter()
        .find(|(sort, _)| *sort == SortColumn::Folders)
    {
        narrow.add_setter(folders, "visible", Some(&false.to_value()));
    }
    narrow.add_setter(&attention, "visible", Some(&false.to_value()));
    // Only one breakpoint applies at a time: the narrow one hides
    // Description too.
    for (apply, compact) in [(true, true), (false, false)] {
        let manager = Rc::downgrade(&manager);
        let place = move |_: &adw::Breakpoint| {
            if let Some(manager) = manager.upgrade() {
                manager.compact.set(compact);
                manager.place_description();
            }
        };
        if apply {
            narrow.connect_apply(place);
        } else {
            narrow.connect_unapply(place);
        }
    }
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
    if let Some((sort, descending)) = saved_sort {
        let mut view = manager.view.borrow_mut();
        view.sort = sort;
        view.descending = descending;
    }
    if let Some(action) = manager
        .actions
        .lookup_action("show-description")
        .and_downcast::<gio::SimpleAction>()
    {
        action.set_state(&description_wanted.to_variant());
    }
    manager.place_description();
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

/// A section heading above the Current library card and the list.
fn section_title(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.add_css_class("settings-section-title");
    label.set_accessible_role(gtk::AccessibleRole::Heading);
    label
}

/// Alternate row shading. Set per cell from the item's position, which a
/// recycled row widget does not keep.
fn stripe(item: &glib::Object, cell: &gtk::Box) {
    let odd = item
        .downcast_ref::<gtk::ListItem>()
        .is_some_and(|item| item.position() % 2 == 1);
    if let Some(cell) = cell.parent() {
        if odd {
            cell.add_css_class("odd");
        } else {
            cell.remove_css_class("odd");
        }
    }
}

/// Status as a small dot and text: dot and colour only for the open
/// library and for libraries that need attention.
fn set_status(dot: &gtk::Widget, label: &gtk::Label, container: &gtk::Box, status: LibraryStatus) {
    for class in [
        "library-status-open",
        "library-status-available",
        "library-status-checking",
        "library-status-error",
        "library-status-offline",
    ] {
        container.remove_css_class(class);
    }
    container.add_css_class(status.css_class());
    // Working states read as secondary text; only problems carry colour.
    if matches!(
        status,
        LibraryStatus::Open | LibraryStatus::Available | LibraryStatus::Checking
    ) {
        container.add_css_class("dim-label");
    } else {
        container.remove_css_class("dim-label");
    }
    dot.set_visible(!matches!(
        status,
        LibraryStatus::Available | LibraryStatus::Checking
    ));
    label.set_text(status.label());
}

fn status_box() -> gtk::Box {
    let status = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    status.add_css_class("library-status");
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("library-status-dot");
    dot.set_valign(gtk::Align::Center);
    status.append(&dot);
    status.append(&gtk::Label::new(None));
    status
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
                &manager
                    .context_menu
                    .parent()
                    .unwrap_or_else(|| manager.table_stack.clone().upcast()),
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
                    let status = status_box();
                    status.set_valign(gtk::Align::Center);
                    cell.append(&status);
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
        stripe(item, &cell);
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
                }
                // Archived libraries read as secondary text.
                if row.entry.archived && !row.open {
                    cell.add_css_class("dim-label");
                } else {
                    cell.remove_css_class("dim-label");
                }
            }
            SortColumn::Status => {
                if let Some(container) = cell.first_child().and_downcast::<gtk::Box>() {
                    if let (Some(dot), Some(label)) = (
                        container.first_child(),
                        container.last_child().and_downcast::<gtk::Label>(),
                    ) {
                        set_status(&dot, &label, &container, status);
                        // Working libraries read "Available"; only the brief check stays blank.
                        if matches!(status, LibraryStatus::Open | LibraryStatus::Checking) {
                            label.set_text("");
                        }
                    }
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
            view_column.set_fixed_width(170);
        }
        SortColumn::Description => view_column.set_expand(true),
        SortColumn::Photos => view_column.set_fixed_width(96),
        SortColumn::Folders => view_column.set_fixed_width(84),
        SortColumn::Status => view_column.set_fixed_width(110),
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
        stripe(item, &cell);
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
                "Remove from Favourites"
            } else {
                "Add to Favourites"
            };
            star.set_tooltip_text(Some(tip));
            star.update_property(&[gtk::accessible::Property::Label(tip)]);
        }
    });
    let column = gtk::ColumnViewColumn::new(None, Some(factory));
    column.set_fixed_width(44);
    column
}

/// The row's ⋯ button: the same menu as a right-click, for that row.
fn more_column(manager: Weak<Manager>) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    {
        let manager = manager.clone();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
            let cell = cell_box(manager.clone(), gtk::Orientation::Horizontal);
            let button = gtk::Button::from_icon_name("view-more-symbolic");
            button.add_css_class("flat");
            button.add_css_class("circular");
            button.set_valign(gtk::Align::Center);
            // The overlay scrollbar is drawn over the row's right edge and
            // takes the clicks there.
            button.set_margin_end(16);
            button.set_tooltip_text(Some("Library actions"));
            button.update_property(&[gtk::accessible::Property::Label("Library actions")]);
            let manager = manager.clone();
            let weak_cell = cell.downgrade();
            button.connect_clicked(move |button| {
                let (Some(manager), Some(cell)) = (manager.upgrade(), weak_cell.upgrade()) else {
                    return;
                };
                manager.select_id(&cell.widget_name());
                let Some(target) = manager.context_menu.parent() else {
                    return;
                };
                let point = button
                    .compute_point(
                        &target,
                        &gtk::graphene::Point::new(0.0, button.height() as f32),
                    )
                    .unwrap_or_else(|| gtk::graphene::Point::new(0.0, 0.0));
                manager.context_menu(point.x() as i32, point.y() as i32);
            });
            cell.append(&button);
            item.set_child(Some(&cell));
        });
    }
    factory.connect_bind(move |_, item| {
        let (Some(id), Some(cell)) = (
            item_id(item),
            item.downcast_ref::<gtk::ListItem>()
                .and_then(|item| item.child())
                .and_downcast::<gtk::Box>(),
        ) else {
            return;
        };
        cell.set_widget_name(&id);
        stripe(item, &cell);
    });
    let column = gtk::ColumnViewColumn::new(None, Some(factory));
    column.set_fixed_width(76);
    column
}

/// The Current library card's commands: the same as the list's, on the
/// open library.
fn install_current_actions(manager: &Rc<Manager>) {
    for name in [
        "properties",
        "rename",
        "favorite",
        "backup",
        "export-metadata",
        "show-in-files",
        "copy-path",
    ] {
        let action = if name == "favorite" {
            gio::SimpleAction::new_stateful(name, None, &false.to_variant())
        } else {
            gio::SimpleAction::new(name, None)
        };
        let weak = Rc::downgrade(manager);
        action.connect_activate(move |_, _| {
            if let Some(manager) = weak.upgrade() {
                // Bind first: a borrow in the `if let` scrutinee would stay
                // alive through the command, whose reload borrows rows mutably.
                let open = manager.rows.borrow().iter().find(|row| row.open).cloned();
                if let Some(row) = open {
                    manager.run_on_selected(name, row);
                }
            }
        });
        manager.current_actions.add_action(&action);
    }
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
        "export-metadata",
        "restore",
        "show-in-files",
        "copy-path",
        "show-db-files",
        "remove-others",
        "maintenance",
        "focus-search",
        "properties",
        "show-description",
    ];
    for name in names {
        // Favourite and Archive carry the selected library's mark as their
        // state, so menus show it as a check.
        let action = if matches!(name, "favorite" | "archive") {
            gio::SimpleAction::new_stateful(name, None, &false.to_variant())
        } else if name == "show-description" {
            gio::SimpleAction::new_stateful(name, None, &true.to_variant())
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
        self.update_current();
        self.selection_changed();
    }

    /// Rebuild the table order from the pure decisions, keeping the selected
    /// library selected and the scroll position.
    fn redraw(&self) {
        let rows = self.rows.borrow();
        let view = self.view.borrow().clone();
        // The open library has its own card above the list.
        let order: Vec<usize> = visible_rows(&rows, &view)
            .into_iter()
            .filter(|&index| !rows[index].open)
            .collect();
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
                ("No matching libraries", "Try a different search.")
            } else {
                match view.scope {
                    LibraryScope::Favorites => (
                        "No favourites",
                        "Star a library to keep it at the top of the library switcher.",
                    ),
                    LibraryScope::Archived => (
                        "No archived libraries",
                        "Archive libraries you rarely use to keep the list short.",
                    ),
                    LibraryScope::Libraries => (
                        "No other libraries",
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
        self.update_current();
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

    /// The Current library card, and how many libraries need attention.
    fn update_current(&self) {
        let rows = self.rows.borrow();
        let attention = totals(&rows).attention;
        self.attention.set_text(&format!(
            "{} need attention",
            super::format_count(attention as u64)
        ));
        self.attention.set_visible(attention > 0);
        let Some(row) = rows.iter().find(|row| row.open) else {
            self.current.name.set_text("No library open");
            self.current.description.set_visible(false);
            self.current.facts.set_text("");
            return;
        };
        self.current.name.set_text(&row.entry.name);
        self.current.description.set_text(&row.entry.description);
        self.current
            .description
            .set_visible(!row.entry.description.trim().is_empty());
        let facts = match (row.stats(), &row.stats) {
            (Some(stats), _) => format!(
                "{} photos · {} folders · {} albums · {}",
                super::format_count(stats.photos),
                super::format_count(stats.folders),
                super::format_count(stats.albums),
                super::format_bytes(stats.photo_bytes)
            ),
            (None, StatsState::Loading) => "Counting…".to_owned(),
            (None, _) => row.status().explanation().to_owned(),
        };
        self.current.facts.set_text(&facts);
        let favourite = row.entry.favorite;
        drop(rows);
        if let Some(action) = self
            .current_actions
            .lookup_action("favorite")
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_state(&favourite.to_variant());
        }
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
        self.set_enabled(
            "export-metadata",
            allowed.export_metadata && !self.export_running.get(),
        );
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
        let others = self.rows.borrow().iter().filter(|row| !row.open).count();
        self.set_enabled("remove-others", others > 0);
        self.show_properties_row();
    }

    /// Fill the Properties dialog for its library (it may be closed).
    fn show_properties_row(&self) {
        let id = self.properties_id.borrow().clone();
        let row = id.and_then(|id| {
            self.rows
                .borrow()
                .iter()
                .find(|row| row.entry.id == id)
                .cloned()
        });
        self.inspector.show(row.as_ref());
    }

    fn present_properties(&self, id: &str) {
        self.properties_id.replace(Some(id.to_owned()));
        self.show_properties_row();
        if self.dialog.parent().is_none() {
            self.dialog.present(Some(&self.parent));
        }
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
        let value = sort_setting(&self.view.borrow());
        self.save(SORT_SETTING_KEY, &value);
    }

    /// Save a view preference; a busy or closed connection skips it.
    fn save(&self, key: &str, value: &str) {
        if let Ok(connection) = self.connection.try_borrow() {
            if let Err(error) = crate::db::set_setting(&connection, key, value) {
                crate::window::debug_log(&format!(
                    "LIBRARY MANAGER: could not save {key}: {error:#}"
                ));
            }
        }
    }

    /// Description shows when the user wants it and the page has room.
    fn place_description(&self) {
        if let Some((_, column)) = self
            .columns
            .iter()
            .find(|(sort, _)| *sort == SortColumn::Description)
        {
            column.set_visible(self.description_wanted.get() && !self.compact.get());
        }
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
            "show-description" => {
                let Some(action) = self
                    .actions
                    .lookup_action(name)
                    .and_downcast::<gio::SimpleAction>()
                else {
                    return;
                };
                let shown = !self.description_wanted.get();
                self.description_wanted.set(shown);
                action.set_state(&shown.to_variant());
                self.save(
                    DESCRIPTION_COLUMN_SETTING_KEY,
                    if shown { "true" } else { "false" },
                );
                self.place_description();
            }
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
            "properties" => self.present_properties(&row.entry.id),
            "rename" => {
                self.present_properties(&row.entry.id);
                self.inspector.begin_rename(&row.entry.id);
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
            "export-metadata" if allowed.export_metadata => {
                if self.export_running.get() {
                    self.status
                        .set_text("A metadata export is already running.");
                } else {
                    self.export_metadata(row.entry);
                }
            }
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

    /// Save an inline edit for library `id` (captured when editing began,
    /// so a selection change during the edit cannot redirect it). `None`
    /// keeps that field as it is.
    fn save_details(self: &Rc<Self>, id: &str, name: Option<&str>, description: Option<&str>) {
        let Some(row) = self
            .rows
            .borrow()
            .iter()
            .find(|row| row.entry.id == id)
            .cloned()
        else {
            return;
        };
        let name = name.unwrap_or(&row.entry.name);
        let description = description.unwrap_or(&row.entry.description);
        if name == row.entry.name && description == row.entry.description {
            return;
        }
        match crate::db::update_library_details(&row.entry.id, name, description) {
            Ok(entry) => {
                self.status.set_text(&format!("Saved {}.", entry.name));
                self.reload();
            }
            Err(error) => {
                self.status
                    .set_text(&format!("Could not save library details: {error:#}"));
                self.selection_changed();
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
        dialog.add_response("remove", "Remove library");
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

    fn export_metadata(self: &Rc<Self>, entry: LibraryEntry) {
        let weak = Rc::downgrade(self);
        super::database::export_metadata_dialog(
            &self.parent,
            entry,
            self.status.clone(),
            Rc::new(move |running| {
                if let Some(manager) = weak.upgrade() {
                    manager.export_running.set(running);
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

/// A label that becomes an entry in place: Enter or leaving the entry
/// saves, Escape cancels. The library being edited is captured when editing
/// begins, so a selection change mid-edit saves to the right library.
struct InlineEdit {
    stack: gtk::Stack,
    label: gtk::Label,
    entry: gtk::Entry,
    placeholder: &'static str,
    editing: Rc<RefCell<Option<String>>>,
}

impl InlineEdit {
    fn new(placeholder: &'static str, commit: Rc<dyn Fn(String, String)>) -> Rc<Self> {
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some(placeholder));
        let stack = gtk::Stack::new();
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);
        stack.set_hexpand(true);
        stack.add_named(&label, Some("show"));
        stack.add_named(&entry, Some("edit"));
        let edit = Rc::new(Self {
            stack,
            label,
            entry,
            placeholder,
            editing: Rc::new(RefCell::new(None)),
        });
        {
            let weak = Rc::downgrade(&edit);
            let commit = commit.clone();
            edit.entry.connect_activate(move |_| {
                if let Some(edit) = weak.upgrade() {
                    edit.finish(true, &commit);
                }
            });
        }
        // Escape cancels: a shortcut local to the entry.
        let escape = gtk::ShortcutController::new();
        {
            let weak = Rc::downgrade(&edit);
            let commit = commit.clone();
            escape.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string("Escape"),
                Some(gtk::CallbackAction::new(move |_, _| {
                    if let Some(edit) = weak.upgrade() {
                        edit.finish(false, &commit);
                    }
                    glib::Propagation::Stop
                })),
            ));
        }
        edit.entry.add_controller(escape);
        let focus = gtk::EventControllerFocus::new();
        {
            let weak = Rc::downgrade(&edit);
            focus.connect_leave(move |_| {
                if let Some(edit) = weak.upgrade() {
                    edit.finish(true, &commit);
                }
            });
        }
        edit.entry.add_controller(focus);
        edit
    }

    /// Centre the text, for the inspector's Get Info header.
    fn centre(&self) {
        self.stack.set_hexpand(false);
        self.stack.set_halign(gtk::Align::Center);
        self.label.set_xalign(0.5);
        self.label.set_justify(gtk::Justification::Center);
        gtk::prelude::EntryExt::set_alignment(&self.entry, 0.5);
        self.entry.set_width_chars(22);
    }

    fn set_text(&self, text: &str) {
        if self.editing.borrow().is_some() {
            return; // never discard text being typed
        }
        self.entry.set_text(text);
        if text.is_empty() {
            self.label.set_text(self.placeholder);
            self.label.add_css_class("dim-label");
        } else {
            self.label.set_text(text);
            self.label.remove_css_class("dim-label");
        }
    }

    fn begin(&self, id: &str) {
        self.editing.replace(Some(id.to_owned()));
        self.stack.set_visible_child_name("edit");
        self.entry.grab_focus();
    }

    /// End editing; with `save`, hand the text to `commit` on idle so the
    /// save's reload never runs inside a selection or focus handler.
    fn finish(&self, save: bool, commit: &Rc<dyn Fn(String, String)>) {
        let Some(id) = self.editing.take() else {
            return;
        };
        self.stack.set_visible_child_name("show");
        if save {
            let text = self.entry.text().to_string();
            let commit = commit.clone();
            glib::idle_add_local_once(move || commit(id, text));
        }
    }
}

/// The collapsible details panel for the selected library: the essentials
/// in view, everything else in Advanced properties.
struct Inspector {
    root: gtk::Widget,
    stack: gtk::Stack,
    shown: RefCell<String>,
    name: Rc<InlineEdit>,
    name_commit: Rc<dyn Fn(String, String)>,
    description: Rc<InlineEdit>,
    description_commit: Rc<dyn Fn(String, String)>,
    status: gtk::Box,
    favourite: gtk::Image,
    archived: gtk::Label,
    primary: Vec<gtk::Label>,
    photo_size: gtk::Label,
    date_range: gtk::Label,
    last_backup: gtk::Label,
    types_bar: gtk::Grid,
    types_legend: gtk::FlowBox,
    types_note: gtk::Label,
    secondary: Vec<gtk::Label>,
    database_size: gtk::Label,
    location: gtk::Label,
    cache_location: gtk::Label,
    open_maintenance: Rc<dyn Fn()>,
}

/// Grid columns of the file-type bar; each type spans its share of them.
const TYPE_BAR_COLUMNS: u32 = 100;

impl Inspector {
    fn new(manager: Weak<Manager>, open_maintenance: Rc<dyn Fn()>) -> Self {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.add_css_class("library-inspector-body");

        let name_commit: Rc<dyn Fn(String, String)> = {
            let manager = manager.clone();
            Rc::new(move |id, text| {
                if let Some(manager) = manager.upgrade() {
                    manager.save_details(&id, Some(text.trim()), None);
                }
            })
        };
        let description_commit: Rc<dyn Fn(String, String)> = {
            let manager = manager.clone();
            Rc::new(move |id, text| {
                if let Some(manager) = manager.upgrade() {
                    manager.save_details(&id, None, Some(text.trim()));
                }
            })
        };

        // Get Info header, centred: icon, name, status, description.
        let header = gtk::Box::new(gtk::Orientation::Vertical, 4);
        header.add_css_class("library-inspector-header");
        let icon = gtk::Image::from_icon_name("x-office-address-book-symbolic");
        icon.set_pixel_size(40);
        icon.add_css_class("library-inspector-icon");
        header.append(&icon);
        let name = InlineEdit::new("Library name", name_commit.clone());
        name.centre();
        name.label.add_css_class("settings-section-title");
        header.append(&name.stack);
        let status_line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        status_line.set_halign(gtk::Align::Center);
        let status = status_box();
        status_line.append(&status);
        let favourite = gtk::Image::from_icon_name("starred-symbolic");
        favourite.add_css_class("library-favourite-mark");
        favourite.set_tooltip_text(Some("Favourite"));
        favourite.update_property(&[gtk::accessible::Property::Label("Favourite")]);
        status_line.append(&favourite);
        let archived = gtk::Label::new(Some("Archived"));
        archived.add_css_class("dim-label");
        archived.add_css_class("dim-label");
        status_line.append(&archived);
        header.append(&status_line);
        let description_line = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        description_line.set_halign(gtk::Align::Center);
        description_line.add_css_class("library-inspector-description");
        let description = InlineEdit::new("Add a description", description_commit.clone());
        description.centre();
        description_line.append(&description.stack);
        let edit = gtk::Button::from_icon_name("document-edit-symbolic");
        edit.add_css_class("flat");
        edit.add_css_class("circular");
        edit.add_css_class("library-inspector-edit");
        edit.set_valign(gtk::Align::Center);
        edit.set_tooltip_text(Some("Edit description"));
        edit.update_property(&[gtk::accessible::Property::Label("Edit description")]);
        description_line.append(&edit);
        header.append(&description_line);
        body.append(&header);
        body.append(&rule());

        // Photos, Folders, Albums.
        let stats = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        stats.set_homogeneous(true);
        stats.add_css_class("library-inspector-stats");
        let mut primary = Vec::new();
        for caption in ["Photos", "Folders", "Albums"] {
            let stat = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let value = gtk::Label::new(Some("…"));
            value.add_css_class("numeric");
            let label = gtk::Label::new(Some(caption));
            label.add_css_class("dim-label");
            label.add_css_class("dim-label");
            stat.append(&value);
            stat.append(&label);
            stats.append(&stat);
            primary.push(value);
        }
        body.append(&stats);
        body.append(&rule());
        body.append(&section_heading("General"));

        let facts = fact_grid("library-inspector-facts");
        let photo_size = fact_row(&facts, 0, "Photo storage");
        let date_range = fact_row(&facts, 1, "Date range");
        let last_backup = fact_row(&facts, 2, "Last backup");
        body.append(&facts);
        body.append(&rule());

        // File types: one segmented bar and a wrapping legend.
        let types = gtk::Box::new(gtk::Orientation::Vertical, 8);
        types.add_css_class("library-inspector-types");
        types.append(&section_heading("File types"));
        let types_bar = gtk::Grid::new();
        types_bar.set_column_homogeneous(true);
        types_bar.add_css_class("library-type-bar");
        types.append(&types_bar);
        let types_legend = gtk::FlowBox::new();
        types_legend.set_selection_mode(gtk::SelectionMode::None);
        types_legend.set_homogeneous(false);
        types_legend.set_min_children_per_line(1);
        types_legend.set_max_children_per_line(6);
        types_legend.set_column_spacing(12);
        types_legend.set_row_spacing(2);
        types_legend.set_can_focus(false);
        types_legend.add_css_class("library-type-legend");
        types.append(&types_legend);
        let types_note = gtk::Label::new(None);
        types_note.set_xalign(0.0);
        types_note.set_wrap(true);
        types_note.add_css_class("dim-label");
        types.append(&types_note);
        body.append(&types);
        body.append(&rule());

        // Advanced properties: the remaining counts, storage paths, the
        // shared cache and maintenance, collapsed until asked for.
        let advanced = gtk::Expander::new(Some("Advanced properties"));
        advanced.add_css_class("library-inspector-advanced");
        let advanced_body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        advanced_body.set_margin_top(8);
        let more = fact_grid("library-inspector-facts");
        let mut secondary = Vec::new();
        for (index, caption) in ["Favourites", "Edited", "In trash"].iter().enumerate() {
            secondary.push(fact_row(&more, index as i32, caption));
        }
        let database_size = fact_row(&more, 3, "Database size");
        advanced_body.append(&more);
        let location = path_fact(&advanced_body, "Database");
        let cache_location = path_fact(&advanced_body, "Thumbnail cache");
        let maintenance = gtk::Button::with_label(command_label("maintenance"));
        maintenance.set_action_name(Some("libraries.maintenance"));
        maintenance.add_css_class("flat");
        maintenance.set_halign(gtk::Align::Start);
        maintenance.add_css_class("library-inspector-link");
        advanced_body.append(&maintenance);
        advanced.set_child(Some(&advanced_body));
        body.append(&advanced);

        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&body));

        let placeholder = adw::StatusPage::new();
        placeholder.set_icon_name(Some("x-office-address-book-symbolic"));
        placeholder.set_title("No library selected");
        placeholder.set_description(Some("Select a library to see its details."));
        placeholder.add_css_class("compact");

        let stack = gtk::Stack::new();
        stack.add_named(&scroll, Some("details"));
        stack.add_named(&placeholder, Some("empty"));
        stack.add_css_class("library-inspector");
        stack.set_size_request(280, -1);

        let inspector = Self {
            root: stack.clone().upcast(),
            stack,
            shown: RefCell::new(String::new()),
            name,
            name_commit,
            description,
            description_commit,
            status,
            favourite,
            archived,
            primary,
            photo_size,
            date_range,
            last_backup,
            types_bar,
            types_legend,
            types_note,
            secondary,
            database_size,
            location,
            cache_location,
            open_maintenance,
        };
        {
            let description = inspector.description.clone();
            let shown = manager;
            edit.connect_clicked(move |_| {
                let Some(manager) = shown.upgrade() else {
                    return;
                };
                let id = manager.inspector.shown.borrow().clone();
                if !id.is_empty() {
                    description.begin(&id);
                }
            });
        }
        inspector
    }

    fn begin_rename(&self, id: &str) {
        if *self.shown.borrow() == id {
            self.name.begin(id);
        }
    }

    fn show(&self, row: Option<&LibraryRow>) {
        let Some(row) = row else {
            self.finish_edits();
            self.shown.replace(String::new());
            self.stack.set_visible_child_name("empty");
            return;
        };
        let entry = &row.entry;
        if *self.shown.borrow() != entry.id {
            // Another library: save any edit for the previous one first.
            self.finish_edits();
            self.shown.replace(entry.id.clone());
        }
        self.stack.set_visible_child_name("details");
        self.name.set_text(&entry.name);
        self.description.set_text(&entry.description);

        let status = row.status();
        if let (Some(dot), Some(label)) = (
            self.status.first_child(),
            self.status.last_child().and_downcast::<gtk::Label>(),
        ) {
            set_status(&dot, &label, &self.status, status);
        }
        self.status.set_tooltip_text(Some(status.explanation()));
        self.favourite.set_visible(entry.favorite);
        self.archived.set_visible(entry.archived);

        let stats = row.stats();
        let placeholder = match &row.stats {
            StatsState::Loading => "…",
            _ => "—",
        };
        let count = |value: Option<u64>| {
            value
                .map(super::format_count)
                .unwrap_or_else(|| placeholder.to_owned())
        };
        let primary = [
            stats.map(|stats| stats.photos),
            stats.map(|stats| stats.folders),
            stats.map(|stats| stats.albums),
        ];
        for (label, value) in self.primary.iter().zip(primary) {
            label.set_text(&count(value));
        }
        let secondary = [
            stats.map(|stats| stats.favorites),
            stats.map(|stats| stats.edited),
            stats.map(|stats| stats.trashed),
        ];
        for (label, value) in self.secondary.iter().zip(secondary) {
            label.set_text(&count(value));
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

        self.show_types(row);

        self.location.set_text(&entry.path.display().to_string());
        self.database_size.set_text(
            &stats
                .map(|stats| super::format_bytes(stats.database_bytes))
                .unwrap_or_else(|| match row.availability {
                    Some(LibraryAvailability::Present) | None => placeholder.to_owned(),
                    Some(_) => status.label().to_owned(),
                }),
        );
        self.cache_location.set_text(
            &crate::thumbnail::cache_dir()
                .map(|dir| format!("Shared by all libraries\n{}", dir.display()))
                .unwrap_or_else(|_| "Shared by all libraries".to_owned()),
        );
    }

    fn finish_edits(&self) {
        self.name.finish(true, &self.name_commit);
        self.description.finish(true, &self.description_commit);
    }

    /// The segmented file-type bar, its legend, or a note when there is
    /// nothing to draw.
    fn show_types(&self, row: &LibraryRow) {
        while let Some(child) = self.types_bar.first_child() {
            self.types_bar.remove(&child);
        }
        self.types_legend.remove_all();
        let shares = row
            .stats()
            .map(|stats| file_type_shares(&stats.file_types, 5))
            .unwrap_or_default();
        let spans = segment_spans(&shares, TYPE_BAR_COLUMNS);
        let mut column = 0;
        let mut summary = Vec::new();
        for (index, ((name, count, share), span)) in shares.iter().zip(&spans).enumerate() {
            let class = format!("library-type-{}", index + 1);
            let tip = format!(
                "{name}: {} photo{} ({})",
                super::format_count(*count),
                plural(*count as usize),
                share_text(*share)
            );
            let segment = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            segment.add_css_class("library-type-segment");
            segment.add_css_class(&class);
            if index == 0 {
                segment.add_css_class("first");
            }
            if index + 1 == shares.len() {
                segment.add_css_class("last");
            }
            segment.set_tooltip_text(Some(&tip));
            self.types_bar.attach(&segment, column, 0, *span as i32, 1);
            column += *span as i32;

            let item = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            item.set_tooltip_text(Some(&tip));
            let swatch = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            swatch.add_css_class("library-type-swatch");
            swatch.add_css_class(&class);
            swatch.set_valign(gtk::Align::Center);
            let label = gtk::Label::new(Some(name));
            let amount = gtk::Label::new(Some(&share_text(*share)));
            amount.add_css_class("dim-label");
            amount.add_css_class("numeric");
            item.append(&swatch);
            item.append(&label);
            item.append(&amount);
            self.types_legend.append(&item);
            summary.push(format!("{name} {}", share_text(*share)));
        }
        self.types_bar.set_visible(!shares.is_empty());
        self.types_legend.set_visible(!shares.is_empty());
        self.types_bar
            .update_property(&[gtk::accessible::Property::Label(&format!(
                "File types: {}",
                summary.join(", ")
            ))]);
        self.types_note.set_visible(shares.is_empty());
        self.types_note.set_text(match &row.stats {
            StatsState::Loading => "Reading the catalogue…",
            StatsState::Ready(_) => "This library has no photos yet.",
            StatsState::Failed(_) => "The database could not be read.",
            StatsState::Unavailable => "Connect the library’s drive to see its contents.",
        });
    }
}

/// A thin rule between inspector sections.
fn rule() -> gtk::Separator {
    let rule = gtk::Separator::new(gtk::Orientation::Horizontal);
    rule.add_css_class("library-inspector-rule");
    rule
}

fn section_heading(text: &str) -> gtk::Label {
    let heading = gtk::Label::new(Some(text));
    heading.set_xalign(0.0);
    heading.add_css_class("settings-section-title");
    heading
}

fn fact_grid(class: &str) -> gtk::Grid {
    let grid = gtk::Grid::new();
    grid.set_column_spacing(12);
    grid.set_row_spacing(4);
    grid.add_css_class(class);
    grid
}

/// A caption and a right-aligned value on one line.
fn fact_row(grid: &gtk::Grid, row: i32, caption: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(caption));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.add_css_class("dim-label");
    let value = gtk::Label::new(Some("…"));
    value.set_xalign(1.0);
    value.set_ellipsize(gtk::pango::EllipsizeMode::End);
    value.add_css_class("numeric");
    grid.attach(&label, 0, row, 1, 1);
    grid.attach(&value, 1, row, 1, 1);
    value
}

/// A caption over a selectable, wrapping path.
fn path_fact(parent: &gtk::Box, caption: &str) -> gtk::Label {
    let group = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let label = gtk::Label::new(Some(caption));
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    let value = gtk::Label::new(None);
    value.set_xalign(0.0);
    value.set_selectable(true);
    value.set_wrap(true);
    value.set_wrap_mode(gtk::pango::WrapMode::Char);
    value.add_css_class("dim-label");
    group.append(&label);
    group.append(&value);
    parent.append(&group);
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manager_of(page: &gtk::Widget) -> Rc<Manager> {
        unsafe {
            page.data::<Rc<Manager>>("library-manager")
                .expect("page keeps its manager")
                .as_ref()
                .clone()
        }
    }

    fn saved(connection: &Rc<RefCell<rusqlite::Connection>>, key: &str) -> Option<String> {
        crate::db::setting(&connection.borrow(), key).unwrap()
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn view_preferences_persist_and_responsive_hiding_never_overwrites_them() {
        let home = std::env::temp_dir().join(format!("pic-library-manager-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let saved_env = ["HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"]
            .map(|key| (key, std::env::var_os(key)));
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_DATA_HOME", home.join("data"));
        std::env::set_var("XDG_CONFIG_HOME", home.join("config"));
        std::env::set_var("XDG_CACHE_HOME", home.join("cache"));

        gtk::init().unwrap();
        adw::init().unwrap();
        let connection = Rc::new(RefCell::new(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        connection
            .borrow()
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let build = || {
            let parent = adw::Window::new();
            let management = DatabaseManagement {
                switch_library: Rc::new(|_| Ok(())),
            };
            page(&parent, management, Rc::new(|| {}), connection.clone())
        };
        let description_visible = |manager: &Manager| {
            manager
                .columns
                .iter()
                .find(|(sort, _)| *sort == SortColumn::Description)
                .map(|(_, column)| column.is_visible())
                .unwrap()
        };

        let manager = manager_of(&build());
        assert!(
            description_visible(&manager),
            "Description shows by default"
        );
        // Properties opens on demand for the library asked about.
        manager.present_properties("missing-library");
        assert_eq!(
            manager.properties_id.borrow().as_deref(),
            Some("missing-library")
        );
        manager.dialog.close();

        // The user hides Description: hidden and saved.
        manager.activate("show-description");
        assert!(!description_visible(&manager));
        assert_eq!(
            saved(&connection, DESCRIPTION_COLUMN_SETTING_KEY).as_deref(),
            Some("false")
        );
        // A compact page hides it whatever the choice, and saves nothing.
        manager.activate("show-description");
        manager.compact.set(true);
        manager.place_description();
        assert!(!description_visible(&manager));
        assert_eq!(
            saved(&connection, DESCRIPTION_COLUMN_SETTING_KEY).as_deref(),
            Some("true")
        );
        // Room again: it comes back.
        manager.compact.set(false);
        manager.place_description();
        assert!(description_visible(&manager));

        // A sort chosen by the user survives a rebuild, as do the others.
        manager.view.borrow_mut().sort_by(SortColumn::Photos);
        manager.save(SORT_SETTING_KEY, &sort_setting(&manager.view.borrow()));
        let rebuilt = manager_of(&build());
        assert_eq!(rebuilt.view.borrow().sort, SortColumn::Photos);
        assert!(rebuilt.view.borrow().descending);
        assert!(description_visible(&rebuilt));

        // Dropping the page frees the manager (Settings drops its pages after
        // a library switch): no reference cycle keeps it, and disposing
        // the table never spins on the context menu.
        let weak = Rc::downgrade(&rebuilt);
        drop(rebuilt);
        drop(manager);
        let window = adw::Window::new();
        window.set_content(Some(&build()));
        let latest = Rc::downgrade(&manager_of(&window.content().unwrap()));
        window.set_content(None::<&gtk::Widget>);
        window.destroy();
        drop(window);
        let context = glib::MainContext::default();
        for _ in 0..50 {
            context.iteration(false);
        }
        assert!(latest.upgrade().is_none(), "the page's manager was freed");
        assert!(
            weak.upgrade().is_none(),
            "an earlier page's manager was freed"
        );

        for (key, value) in saved_env {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn the_row_menu_button_stays_clear_of_the_scrollbar() {
        let home = std::env::temp_dir().join(format!("pic-library-more-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        for key in ["HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"] {
            std::env::set_var(key, &home);
        }
        gtk::init().unwrap();
        adw::init().unwrap();
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("../css/components/settings.css"));
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().unwrap(),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let connection = Rc::new(RefCell::new(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        connection
            .borrow()
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let window = adw::Window::new();
        window.add_css_class("settings-window");
        window.set_default_size(1000, 600);
        let management = DatabaseManagement {
            switch_library: Rc::new(|_| Ok(())),
        };
        let page = page(&window, management, Rc::new(|| {}), connection);
        let manager = manager_of(&page);
        window.set_content(Some(&page));
        window.present();
        let settle = || {
            let until = std::time::Instant::now() + Duration::from_millis(400);
            while std::time::Instant::now() < until {
                glib::MainContext::default().iteration(false);
            }
        };
        settle();
        *manager.rows.borrow_mut() = (0..40)
            .map(|index| {
                let entry = LibraryEntry {
                    id: format!("library-{index}"),
                    name: format!("Library {index}"),
                    description: String::new(),
                    path: home.join(format!("{index}.db")),
                    last_automatic_backup: None,
                    last_backup_signature: None,
                    favorite: false,
                    archived: false,
                };
                LibraryRow::new(entry, false)
            })
            .collect();
        manager.redraw();
        settle();

        fn row_menu(widget: &gtk::Widget) -> Option<gtk::Button> {
            if let Some(button) = widget.downcast_ref::<gtk::Button>() {
                if button.tooltip_text().as_deref() == Some("Library actions") {
                    return Some(button.clone());
                }
            }
            let mut child = widget.first_child();
            while let Some(current) = child {
                if let Some(found) = row_menu(&current) {
                    return Some(found);
                }
                child = current.next_sibling();
            }
            None
        }
        let button = row_menu(manager.table.upcast_ref()).expect("a row's menu button");
        let bounds = button.compute_bounds(&manager.scroller).unwrap();
        let right_edge = bounds.x() + bounds.width();
        // As wide as it gets: under the pointer.
        let scrollbar = manager.scroller.vscrollbar();
        scrollbar.add_css_class("hovering");
        let (_, scrollbar_width, _, _) = scrollbar.measure(gtk::Orientation::Horizontal, -1);
        let clear = manager.scroller.width() as f32 - right_edge;
        let scroll = manager.scroller.vadjustment();
        assert!(scroll.upper() > scroll.page_size(), "the list scrolls");
        assert!(
            clear >= scrollbar_width as f32,
            "{clear} px right of the button, the scrollbar takes {scrollbar_width} px"
        );
        window.destroy();
        let _ = std::fs::remove_dir_all(&home);
    }
}
