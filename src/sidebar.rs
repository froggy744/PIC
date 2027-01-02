use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

use crate::db::{Album, Folder, SidebarCounts};
use crate::right_click_menu::RightClickMenu;
use crate::row_glide::RowGlide;

mod folders;
mod keyboard;
mod photo_drop;
mod rebuild;
mod rows;
mod library_rows;
mod section_heights;
mod section_layout;
mod sliding_rows;
pub use folders::{append_folder, scroll_to_folder, set_scroll_location, update_folder_counts};
use folders::{
    folder_scroll_value, open_all_branches, populate_folders, rebuild_folder_list_from_rows,
    refresh_network_shares, restore_folder_scroll, schedule_all_folder_rows,
};
pub use keyboard::set_keyboard_grid_target;
pub(crate) use keyboard::{focus_in_row_menu, is_sidebar};
use keyboard::{folder_rows, handle_keyboard_navigation, remember_row};
pub use photo_drop::connect_photo_drop;
use library_rows::{library_divider, SectionRoom};
use rebuild::replace_rows;
pub(crate) use rows::sidebar_action_button;
use rows::{
    append_album_filter, append_filter, attach_row_menu, attach_section_context_menu,
    collapsible_heading, format_count, set_expanded_state, set_folder_mode_toggle_presentation,
    set_share_mode_toggle_presentation, set_sidebar_action_icon, sidebar_count_column,
    sidebar_icon_slot, sidebar_leading_slot,
};
pub(crate) use section_heights::SectionHeights;
pub(crate) use section_heights::SectionsOpen;
use section_heights::{Divider, PaneSpace, SharedNow};
use section_layout::{
    after_section_animation, animate_sidebar_pane_position, install_divider_recorder, reveal_rows,
    schedule_section_heights, section_positions, sections_open_changed, size_shared, slide_shared,
    SectionHeightsSlot, SectionSetters, SharedUse,
};
pub(crate) use section_layout::{
    connect_section_heights_changed, connect_sections_open_changed, set_section_heights,
    set_sections_open,
};
use sliding_rows::SlidingRows;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarFilter {
    Library,
    All,
    Favorites,
    Ratings,
    Rating(u8),
    RecentlyAdded,
    History,
    /// Saved collages: a page of its own, no photo grid.
    Collages,
    /// Every video.
    Videos,
    Albums,
    Folder(i64),
    Album(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderDisplayMode {
    Tree,
    ImportedOnly,
}

impl FolderDisplayMode {
    pub fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("imported-only") => Self::ImportedOnly,
            _ => Self::Tree,
        }
    }

    pub fn setting_value(self) -> &'static str {
        match self {
            Self::Tree => "tree",
            Self::ImportedOnly => "imported-only",
        }
    }
}

pub const FOLDER_DISPLAY_MODE_SETTING_KEY: &str = "folder-display-mode";
pub const LIBRARY_VISIBLE_SETTING_KEY: &str = "sidebar-library-visible";
pub const ALBUMS_VISIBLE_SETTING_KEY: &str = "sidebar-albums-visible";
pub const FOLDERS_VISIBLE_SETTING_KEY: &str = "sidebar-folders-visible";
pub const NETWORK_SHARES_VISIBLE_SETTING_KEY: &str = "sidebar-network-shares-visible";
pub const ALL_PHOTOS_VISIBLE_SETTING_KEY: &str = "sidebar-all-photos-visible";
pub const FAVOURITES_VISIBLE_SETTING_KEY: &str = "sidebar-favourites-visible";
pub const RATINGS_VISIBLE_SETTING_KEY: &str = "sidebar-ratings-visible";
pub const RECENTLY_ADDED_VISIBLE_SETTING_KEY: &str = "sidebar-recently-added-visible";
pub const HISTORY_VISIBLE_SETTING_KEY: &str = "sidebar-history-visible";
pub const COLLAGES_VISIBLE_SETTING_KEY: &str = "sidebar-collages-visible";
pub const VIDEOS_VISIBLE_SETTING_KEY: &str = "sidebar-videos-visible";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidebarVisibility {
    pub library: bool,
    pub albums: bool,
    pub folders: bool,
    pub network_shares: bool,
    pub all_photos: bool,
    pub favourites: bool,
    pub ratings: bool,
    pub recently_added: bool,
    pub history: bool,
    pub collages: bool,
    pub videos: bool,
}

impl Default for SidebarVisibility {
    fn default() -> Self {
        Self {
            library: true,
            albums: true,
            folders: true,
            network_shares: true,
            all_photos: true,
            favourites: true,
            ratings: true,
            recently_added: true,
            history: true,
            collages: true,
            videos: true,
        }
    }
}

impl SidebarVisibility {
    pub fn from_connection(connection: &rusqlite::Connection) -> Self {
        fn visible(connection: &rusqlite::Connection, key: &str) -> bool {
            crate::db::setting(connection, key)
                .ok()
                .flatten()
                .as_deref()
                != Some("false")
        }

        Self {
            library: visible(connection, LIBRARY_VISIBLE_SETTING_KEY),
            albums: visible(connection, ALBUMS_VISIBLE_SETTING_KEY),
            folders: visible(connection, FOLDERS_VISIBLE_SETTING_KEY),
            network_shares: visible(connection, NETWORK_SHARES_VISIBLE_SETTING_KEY),
            all_photos: visible(connection, ALL_PHOTOS_VISIBLE_SETTING_KEY),
            favourites: visible(connection, FAVOURITES_VISIBLE_SETTING_KEY),
            ratings: visible(connection, RATINGS_VISIBLE_SETTING_KEY),
            recently_added: visible(connection, RECENTLY_ADDED_VISIBLE_SETTING_KEY),
            history: visible(connection, HISTORY_VISIBLE_SETTING_KEY),
            collages: visible(connection, COLLAGES_VISIBLE_SETTING_KEY),
            videos: visible(connection, VIDEOS_VISIBLE_SETTING_KEY),
        }
    }
}

#[derive(Debug)]
struct SidebarState {
    library_expanded: bool,
    albums_expanded: bool,
    folders_expanded: bool,
    expanded_folders: HashSet<i64>,
    folder_display_mode: FolderDisplayMode,
    network_tree_mode: bool,
    pinned: Cell<bool>,
    hover_open: Cell<bool>,
}

impl Default for SidebarState {
    fn default() -> Self {
        Self {
            library_expanded: true,
            albums_expanded: true,
            folders_expanded: true,
            expanded_folders: HashSet::new(),
            folder_display_mode: FolderDisplayMode::Tree,
            network_tree_mode: true,
            pinned: Cell::new(true),
            hover_open: Cell::new(false),
        }
    }
}

const STATE_KEY: &str = "picasa-sidebar-state";
const LIBRARY_LIST_KEY: &str = "picasa-sidebar-library-list";
const RATING_EXPANDED_KEY: &str = "picasa-sidebar-rating-expanded";
const RATING_HEADER_KEY: &str = "picasa-sidebar-rating-header";
const RATING_INDICATOR_KEY: &str = "picasa-sidebar-rating-indicator";
const HISTORY_CLEAR_CALLBACK_KEY: &str = "picasa-sidebar-history-clear-callback";
const LIBRARY_HEADING_KEY: &str = "picasa-sidebar-library-heading";
const LIBRARY_REVEALER_KEY: &str = "picasa-sidebar-library-revealer";
const LIBRARY_SCROLL_KEY: &str = "picasa-sidebar-library-scroll";
const LIBRARY_LINE_KEY: &str = "picasa-sidebar-library-line";
const ROW_ACTIVATED_KEY: &str = "picasa-sidebar-row-activated";
const LIBRARY_INDICATOR_KEY: &str = "picasa-sidebar-library-indicator";
const ALBUM_LIST_KEY: &str = "picasa-sidebar-album-list";
const ALBUM_HEADING_KEY: &str = "picasa-sidebar-album-heading";
const ALBUM_REVEALER_KEY: &str = "picasa-sidebar-album-revealer";
const ALBUM_INDICATOR_KEY: &str = "picasa-sidebar-album-indicator";
const FOLDER_LIST_KEY: &str = "picasa-sidebar-folder-list";
const FOLDER_HEADING_KEY: &str = "picasa-sidebar-folder-heading";
const FOLDER_SCROLL_KEY: &str = "picasa-sidebar-folder-scroll";
const FOLDER_REVEALER_KEY: &str = "picasa-sidebar-folder-revealer";
const FOLDER_INDICATOR_KEY: &str = "picasa-sidebar-folder-indicator";
const CURRENT_FILTER_KEY: &str = "picasa-sidebar-current-filter";
const VISIBILITY_KEY: &str = "picasa-sidebar-visibility";
/// Whether the library has a collage and a video ([`LibraryHas`]); without
/// one its row is hidden.
const LIBRARY_HAS_KEY: &str = "pic-sidebar-library-has";
const LIBRARY_HAS_CHANGED_KEY: &str = "pic-sidebar-library-has-changed";
const SECTION_PANED_KEY: &str = "picasa-sidebar-section-paned";
const FOLDER_SECTION_KEY: &str = "picasa-sidebar-folder-section";
const SHARE_SECTION_KEY: &str = "picasa-sidebar-share-section";
const FILTER_SYNCING_KEY: &str = "picasa-sidebar-filter-syncing";
const FILTER_COUNT_LABEL_KEY: &str = "picasa-sidebar-filter-count-label";
const FOLDER_REFRESH_KEY: &str = "picasa-sidebar-folder-refresh";
const REFRESH_GATE_KEY: &str = "picasa-sidebar-refresh-gate";
// Every section and divider moves at this pace (owner: 250 felt too fast).
const ALBUM_PANE_ANIMATION_MS: u32 = 400;
const STARTUP_VISIBLE_ALBUM_ROWS: usize = 5;
// Shared opens at up to this many rows until the user drags its divider.
const STARTUP_VISIBLE_SHARE_ROWS: usize = 3;
// Folders takes the space left over, but keeps room for two rows before
// GTK squeezes Shared and then Albums (#296).
const FOLDER_MIN_ROWS_HEIGHT: i32 = 2 * (SIDEBAR_CONTROL_SIZE + 2 * SIDEBAR_ROW_MARGIN_Y);
pub(crate) const SIDEBAR_ROOT_INSET: i32 = 10;
pub(crate) const SIDEBAR_CONTENT_INSET: i32 = 10;
// The root's 10px outer inset and this 10px start inset form the common baseline.
pub(crate) const SIDEBAR_ALIGNMENT_INSET: i32 = 10;
pub(crate) const SIDEBAR_ITEM_SPACING: i32 = 6;
const SIDEBAR_HEADING_SPACING: i32 = 4;
const SIDEBAR_COUNT_WARNING_SPACING: i32 = 6;
const SIDEBAR_HEADER_MARGIN_TOP: i32 = 6;
const SIDEBAR_HEADER_MARGIN_BOTTOM: i32 = 4;
const SIDEBAR_ROOT_MARGIN_TOP: i32 = 4;
// Keep the existing slot size and shrink only the navigation glyph.
pub(crate) const SIDEBAR_ICON_SIZE: i32 = 18;
pub(crate) const SIDEBAR_NAVIGATION_GLYPH_SIZE: i32 = 16;
pub(crate) const SHARED_ICON_NAME: &str = "folder-publicshare-symbolic";
const SIDEBAR_DISCLOSURE_SLOT: i32 = 12;
pub(crate) const SIDEBAR_CONTROL_SIZE: i32 = 28;
pub(crate) const SIDEBAR_ACTION_ICON_SIZE: i32 = 14;
const SIDEBAR_COUNT_WIDTH: i32 = 38;
const SIDEBAR_WARNING_WIDTH: i32 = 16;
pub(crate) const SIDEBAR_ROW_MARGIN_Y: i32 = 1;
pub(crate) const SIDEBAR_ROW_PADDING_Y: i32 = 5;

/// Share the window's refresh sensitivity with existing and future menus.
pub fn bind_refresh_gate(scrolled: &gtk::ScrolledWindow, gate: &gtk::Button) {
    for key in [FOLDER_LIST_KEY, SHARE_LIST_KEY] {
        if let Some(list) = stored_widget::<gtk::ListBox>(scrolled, key) {
            unsafe {
                list.set_data(REFRESH_GATE_KEY, gate.downgrade());
            }
        }
    }
}
const FOLDER_STATISTICS_KEY: &str = "picasa-sidebar-folder-statistics";
const FOLDER_REMOVE_KEY: &str = "picasa-sidebar-folder-remove";
const FOLDER_FAVORITE_KEY: &str = "picasa-sidebar-folder-favorite";
const FOLDER_WATCH_KEY: &str = "picasa-sidebar-folder-watch";
const FOLDER_MODE_TOGGLE_KEY: &str = "picasa-sidebar-folder-mode-toggle";
const SHARE_MODE_TOGGLE_KEY: &str = "picasa-sidebar-share-mode-toggle";
const FOLDER_MODE_CHANGED_KEY: &str = "picasa-sidebar-folder-mode-changed";
const FOLDER_SHARE_PANED_KEY: &str = "picasa-sidebar-folder-share-paned";
const SECTION_HEIGHTS_KEY: &str = "picasa-sidebar-section-heights";
const ALBUM_PANE_ANIMATING_KEY: &str = "picasa-sidebar-album-pane-animating";
const SHARES_EXPANDED_KEY: &str = "picasa-sidebar-shares-expanded";
const FOLDER_PANE_ANIMATING_KEY: &str = "picasa-sidebar-folder-pane-animating";
const FOLDER_LAYOUT_GENERATION_KEY: &str = "picasa-sidebar-folder-layout-generation";
const SHARE_LIST_KEY: &str = "picasa-sidebar-share-list";
const KEYBOARD_GRID_TARGET_KEY: &str = "picasa-sidebar-keyboard-grid-target";
// Each section list remembers the row that last had focus or selection, so
// Shift+Tab returns to it.
const LAST_FOCUSED_ROW_KEY: &str = "picasa-sidebar-last-focused-row";
const SCROLL_LOCATION_FOLDER_KEY: &str = "picasa-sidebar-scroll-location-folder";

thread_local! {
    // Guards the coalesced idle pass that follows the Folder scroll position.
    static SCROLL_LOCATION_SCHEDULED: Cell<bool> = const { Cell::new(false) };
}

pub fn build(
    folders: &[Folder],
    albums: &[Album],
    counts: SidebarCounts,
    on_filter: impl Fn(SidebarFilter) + 'static,
    on_clear_history: Rc<dyn Fn()>,
    on_create_album: Rc<dyn Fn()>,
    on_import_folder: Rc<dyn Fn()>,
    on_add_share: Rc<dyn Fn()>,
    on_delete_album: Rc<dyn Fn(i64)>,
    on_unavailable: Rc<dyn Fn()>,
    on_refresh_folder: Rc<dyn Fn(String)>,
    on_folder_statistics: Rc<dyn Fn(Folder)>,
    on_remove_folder: Rc<dyn Fn(Folder)>,
    on_folder_favorite: Rc<dyn Fn(Folder, bool)>,
    on_folder_watch: Rc<dyn Fn(Folder, bool)>,
    folder_display_mode: FolderDisplayMode,
    on_folder_display_mode_changed: Rc<dyn Fn(FolderDisplayMode)>,
    visibility: SidebarVisibility,
) -> gtk::ScrolledWindow {
    let on_filter: Rc<dyn Fn(SidebarFilter)> = Rc::new(on_filter);
    let mut initial_state = SidebarState::default();
    initial_state.folder_display_mode = folder_display_mode;
    let state = Rc::new(RefCell::new(initial_state));
    let filter_syncing = Rc::new(Cell::new(false));
    let on_activated = ActivatedSlot::default();

    // Keep the public return type exactly as before because window/build.rs,
    // window/availability.rs and window/albums.rs all store this as a
    // GtkScrolledWindow. The outer scroller itself never scrolls; only the
    // dedicated folder scroller below is allowed to scroll.
    let outer = gtk::ScrolledWindow::new();
    unsafe {
        outer.set_data(HISTORY_CLEAR_CALLBACK_KEY, on_clear_history.clone());
    }
    outer.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
    outer.set_hexpand(true);
    outer.set_vexpand(true);
    outer.add_css_class("navigation-sidebar");

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.set_hexpand(true);
    root.set_vexpand(true);
    root.set_margin_start(SIDEBAR_ROOT_INSET);
    root.set_margin_end(SIDEBAR_ROOT_INSET);
    root.set_margin_top(SIDEBAR_ROOT_MARGIN_TOP);
    root.set_margin_bottom(12);

    // LIBRARY: collapsible.
    let (library_heading, library_indicator) = collapsible_heading(
        "LIBRARY",
        None,
        "",
        true,
        Some({
            let on_filter = on_filter.clone();
            Rc::new(move || on_filter(SidebarFilter::Library))
        }),
    );
    library_heading.add_css_class("sidebar-primary-section-heading");
    root.append(&library_heading);

    let library_list = section_list();
    populate_library(
        &library_list,
        counts,
        &on_unavailable,
        &on_clear_history,
        &outer,
    );
    connect_filter_list(
        &library_list,
        on_filter.clone(),
        filter_syncing.clone(),
        &on_activated,
    );
    let library_revealer = gtk::Revealer::new();
    library_revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    library_revealer.set_transition_duration(ALBUM_PANE_ANIMATION_MS);
    library_revealer.set_reveal_child(true);
    let library_scroll = gtk::ScrolledWindow::new();
    library_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    library_scroll.set_propagate_natural_height(true);
    show_gliding(&library_scroll, &library_list);
    let (library_rows, library_room) = SectionRoom::library(&library_scroll);
    library_revealer.set_child(Some(&library_rows));
    root.append(&library_revealer);

    let set_library_expanded: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let revealer = library_revealer.clone();
        let indicator = library_indicator.clone();
        let sidebar = outer.downgrade();
        Rc::new(move |expanded| {
            state.borrow_mut().library_expanded = expanded;
            revealer.set_reveal_child(expanded);
            set_sidebar_action_icon(
                &indicator,
                if expanded {
                    "pan-down-symbolic"
                } else {
                    "pan-end-symbolic"
                },
            );
            indicator.set_tooltip_text(Some(if expanded { "Collapse" } else { "Expand" }));
            if let Some(sidebar) = sidebar.upgrade() {
                sections_open_changed(&sidebar);
            }
        })
    };
    {
        let state = state.clone();
        let set_expanded = set_library_expanded.clone();
        library_indicator.connect_clicked(move |_| {
            let expanded = !state.borrow().library_expanded;
            set_expanded(expanded);
        });
    }

    // Double-click anywhere on the Library heading to collapse/expand.
    {
        let state = state.clone();
        let set_expanded = set_library_expanded.clone();
        let double_click = gtk::GestureClick::new();
        double_click.set_button(1);
        double_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        double_click.connect_pressed(move |gesture, n_press, _, _| {
            if n_press == 2 {
                let expanded = !state.borrow().library_expanded;
                set_expanded(expanded);
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        library_heading.add_controller(double_click);
    }

    // Right-click the Library heading: Reveal All.
    {
        let set_expanded = set_library_expanded.clone();
        let sidebar = outer.downgrade();
        attach_section_context_menu(
            &library_heading,
            Rc::new(move || {
                set_expanded(true);
                if let Some(sidebar) = sidebar.upgrade() {
                    reveal_rows(&sidebar, Divider::Library);
                }
            }),
        );
    }

    // ALBUMS + FOLDERS: use GTK's native vertical split control. GtkPaned
    // owns pointer tracking and allocation while the divider is dragged, which
    // avoids the feedback loop caused by resizing a widget underneath a
    // GestureDrag attached to that same moving divider.
    //
    // Each heading stays with its section so swapping the panes also swaps the
    // complete section, including its collapse controls.
    let (album_heading, album_indicator) = collapsible_heading(
        "ALBUMS",
        Some(on_create_album.clone()),
        "Create album",
        true,
        Some({
            let on_filter = on_filter.clone();
            Rc::new(move || on_filter(SidebarFilter::Albums))
        }),
    );
    album_heading.add_css_class("sidebar-primary-section-heading");
    album_heading.add_css_class("sidebar-sticky-heading");
    let album_list = section_list();
    connect_filter_list(
        &album_list,
        on_filter.clone(),
        filter_syncing.clone(),
        &on_activated,
    );

    let album_scroll = gtk::ScrolledWindow::new();
    album_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    album_scroll.set_hexpand(true);
    album_scroll.set_vexpand(true);
    // This caps only the initial/natural request. GtkPaned may allocate more
    // when the user drags its native handle, while a short album list still
    // opens at its natural height without a large empty block.
    album_scroll.set_propagate_natural_height(true);
    album_scroll.set_max_content_height(260);
    show_gliding(&album_scroll, &album_list);

    let album_revealer = gtk::Revealer::new();
    // The rows slide with the divider: `SlidingRows`.
    album_revealer.set_transition_type(gtk::RevealerTransitionType::None);
    album_revealer.set_reveal_child(true);
    album_revealer.set_hexpand(true);
    album_revealer.set_vexpand(true);
    let (album_part, album_rows) = SlidingRows::around(&album_scroll);
    album_revealer.set_child(Some(&album_part));

    let (folder_heading, folder_indicator) = collapsible_heading(
        "FOLDERS",
        Some(on_import_folder.clone()),
        "Import Folder",
        true,
        None,
    );
    folder_heading.add_css_class("sidebar-sticky-heading");
    folder_heading.add_css_class("sidebar-primary-section-heading");

    let folder_mode_toggle = sidebar_action_button(
        match folder_display_mode {
            FolderDisplayMode::Tree => "folder-symbolic",
            FolderDisplayMode::ImportedOnly => "view-list-symbolic",
        },
        None,
    );
    set_folder_mode_toggle_presentation(&folder_mode_toggle, folder_display_mode);
    // Keep heading controls in the same left-to-right order everywhere:
    // section-specific action, add, collapse. For Folders that means
    // folder-mode, +, collapse. The first child is always the heading label.
    if let Some(label) = folder_heading.first_child() {
        folder_heading.insert_child_after(&folder_mode_toggle, Some(&label));
    } else {
        folder_heading.prepend(&folder_mode_toggle);
    }

    let folder_list = section_list();
    connect_filter_list(
        &folder_list,
        on_filter.clone(),
        filter_syncing.clone(),
        &on_activated,
    );

    let folder_scroll = gtk::ScrolledWindow::new();
    folder_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    folder_scroll.set_hexpand(true);
    folder_scroll.set_vexpand(true);
    folder_scroll.set_min_content_height(FOLDER_MIN_ROWS_HEIGHT);
    show_gliding(&folder_scroll, &folder_list);

    let folder_revealer = gtk::Revealer::new();
    folder_revealer.set_transition_type(gtk::RevealerTransitionType::None);
    folder_revealer.set_reveal_child(true);
    folder_revealer.set_hexpand(true);
    folder_revealer.set_vexpand(true);
    let (folder_part, folder_rows_part) = SlidingRows::around(&folder_scroll);
    folder_revealer.set_child(Some(&folder_part));

    // Keep the Folders heading above the panes so it remains available when
    // the Folders rows are collapsed.
    let folder_section = gtk::Box::new(gtk::Orientation::Vertical, 0);
    folder_section.set_hexpand(true);
    folder_section.set_vexpand(false);
    folder_section.append(&folder_heading);

    // SHARED: registered smb:// and nfs:// roots, listed after Folders.
    let (share_heading, share_indicator) = collapsible_heading(
        "SHARED",
        Some(on_add_share.clone()),
        "Add Network Share",
        true,
        None,
    );
    share_heading.add_css_class("sidebar-sticky-heading");
    share_heading.add_css_class("sidebar-primary-section-heading");
    let share_mode_toggle = sidebar_action_button("folder-symbolic", None);
    set_share_mode_toggle_presentation(&share_mode_toggle, true);
    if let Some(label) = share_heading.first_child() {
        share_heading.insert_child_after(&share_mode_toggle, Some(&label));
    }
    let share_list = section_list();
    connect_filter_list(
        &share_list,
        on_filter.clone(),
        filter_syncing.clone(),
        &on_activated,
    );
    let share_scroll = gtk::ScrolledWindow::new();
    share_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    share_scroll.set_hexpand(true);
    share_scroll.set_vexpand(true);
    show_gliding(&share_scroll, &share_list);
    let share_revealer = gtk::Revealer::new();
    share_revealer.set_transition_type(gtk::RevealerTransitionType::None);
    share_revealer.set_reveal_child(true);
    share_revealer.set_hexpand(true);
    share_revealer.set_vexpand(true);
    let (share_part, share_rows) = SlidingRows::around(&share_scroll);
    share_revealer.set_child(Some(&share_part));
    let shares_expanded = Rc::new(Cell::new(true));
    let set_shares_expanded: Rc<dyn Fn(bool)> = {
        let revealer = share_revealer.clone();
        let rows = share_rows.clone();
        let indicator = share_indicator.clone();
        let expanded = shares_expanded.clone();
        let sidebar = outer.downgrade();
        Rc::new(move |now| {
            if expanded.replace(now) == now {
                return;
            }
            // Collapsed Shared shows its heading only; expanded, it returns
            // to its saved height. Folders takes the difference.
            if let Some(sidebar) = sidebar.upgrade() {
                slide_shared(&sidebar, &revealer, &rows, now);
                sections_open_changed(&sidebar);
            }
            set_sidebar_action_icon(
                &indicator,
                if now {
                    "pan-down-symbolic"
                } else {
                    "pan-end-symbolic"
                },
            );
            indicator.set_tooltip_text(Some(if now { "Collapse" } else { "Expand" }));
        })
    };
    {
        let set_expanded = set_shares_expanded.clone();
        let expanded = shares_expanded.clone();
        share_indicator.connect_clicked(move |_| {
            set_expanded(!expanded.get());
        });
    }
    // Double-click anywhere on the Shared heading to collapse/expand its rows.
    {
        let set_expanded = set_shares_expanded.clone();
        let expanded = shares_expanded.clone();
        let double_click = gtk::GestureClick::new();
        double_click.set_button(1);
        double_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        double_click.connect_pressed(move |gesture, n_press, _, _| {
            if n_press == 2 {
                set_expanded(!expanded.get());
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        share_heading.add_controller(double_click);
    }
    // Right-click the Shared heading: Reveal All opens the section and every
    // branch, and gives it the height of all its rows.
    {
        let set_expanded = set_shares_expanded.clone();
        let list = share_list.clone();
        let state = state.clone();
        let sidebar = outer.downgrade();
        attach_section_context_menu(
            &share_heading,
            Rc::new(move || {
                // Without its tree, Shared lists the shares only.
                if state.borrow().network_tree_mode {
                    open_all_branches(&list, &state);
                }
                // First the height: a collapsed section opens to it.
                if let Some(sidebar) = sidebar.upgrade() {
                    size_shared(&sidebar, SharedUse::RevealAll);
                }
                set_expanded(true);
            }),
        );
    }
    {
        let toggle = share_mode_toggle.clone();
        let state = state.clone();
        let sidebar = outer.downgrade();
        let list = share_list.clone();
        let on_unavailable = on_unavailable.clone();
        share_mode_toggle.connect_clicked(move |_| {
            let tree_mode = {
                let mut state = state.borrow_mut();
                state.network_tree_mode = !state.network_tree_mode;
                state.network_tree_mode
            };
            set_share_mode_toggle_presentation(&toggle, tree_mode);
            let Some(sidebar) = sidebar.upgrade() else {
                return;
            };
            let folders = unsafe {
                list.data::<Vec<Folder>>("picasa-folder-cache")
                    .map(|folders| folders.as_ref().clone())
                    .unwrap_or_default()
            };
            refresh_network_shares(&sidebar, &folders, &state, &on_unavailable);
            size_shared(&sidebar, SharedUse::FewerRows);
        });
    }
    // Shared follows Folders in a second native split, preserving both
    // draggable height dividers.
    let share_section = gtk::Box::new(gtk::Orientation::Vertical, 0);
    share_section.set_hexpand(true);
    share_section.set_vexpand(true);
    share_section.append(&share_heading);
    share_section.append(&share_revealer);
    let folder_share_paned = gtk::Paned::new(gtk::Orientation::Vertical);
    folder_share_paned.add_css_class("sidebar-section-paned");
    folder_share_paned.set_hexpand(true);
    folder_share_paned.set_vexpand(true);
    // Shared keeps its chosen height when the window changes and Folders
    // absorbs the difference, down to its two-row minimum (#296).
    folder_share_paned.set_resize_start_child(true);
    folder_share_paned.set_resize_end_child(false);
    folder_share_paned.set_shrink_start_child(false);
    folder_share_paned.set_shrink_end_child(false);
    folder_share_paned.set_start_child(Some(&folder_revealer));
    folder_share_paned.set_end_child(Some(&share_section));

    // Keep the Folders heading outside the draggable pane so collapsing its
    // rows cannot shrink the heading out of view.
    let folder_shared_section = gtk::Box::new(gtk::Orientation::Vertical, 0);
    folder_shared_section.set_hexpand(true);
    folder_shared_section.set_vexpand(true);
    folder_shared_section.append(&folder_section);
    folder_shared_section.append(&folder_share_paned);

    // Albums remains above the Folders/Shared pair in the outer split.
    let section_paned = gtk::Paned::new(gtk::Orientation::Vertical);
    section_paned.add_css_class("sidebar-section-paned");
    section_paned.set_hexpand(true);
    section_paned.set_vexpand(true);
    section_paned.set_resize_start_child(false);
    section_paned.set_resize_end_child(true);
    section_paned.set_shrink_start_child(true);
    section_paned.set_shrink_end_child(false);
    section_paned.set_start_child(Some(&album_revealer));
    section_paned.set_end_child(Some(&folder_shared_section));
    let library_line = library_divider(&outer, &library_revealer);
    root.append(&library_line);
    root.append(&album_heading);
    root.append(&SectionRoom::rest(&section_paned));

    // Section heights (#296): Albums and Shared keep the height the user
    // dragged them to and Folders takes the rest. Only the end of a divider
    // drag saves a height (`install_divider_recorder`); the positions GTK
    // reaches by itself during restore, resize or animation never do.
    let folder_pane_animating = Rc::new(Cell::new(false));
    let folder_pane_animation_generation = Rc::new(Cell::new(0_u64));
    let album_pane_animating = Rc::new(Cell::new(false));
    let album_pane_animation_generation = Rc::new(Cell::new(0_u64));

    // Keep GtkPaned as the only resize mechanism. For section collapse/expand,
    // animate the native pane position over the same duration as GtkRevealer,
    // keeping the Albums heading visible while its rows collapse.

    let set_albums_expanded: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let paned = section_paned.clone();
        let revealer = album_revealer.clone();
        let rows = album_rows.clone();
        let indicator = album_indicator.clone();
        let sidebar = outer.downgrade();
        let animating = album_pane_animating.clone();
        let animation_generation = album_pane_animation_generation.clone();
        Rc::new(move |expanded| {
            if state.borrow().albums_expanded == expanded {
                return;
            }

            state.borrow_mut().albums_expanded = expanded;
            if let Some(sidebar) = sidebar.upgrade() {
                sections_open_changed(&sidebar);
            }
            set_sidebar_action_icon(
                &indicator,
                if expanded {
                    "pan-down-symbolic"
                } else {
                    "pan-end-symbolic"
                },
            );
            indicator.set_tooltip_text(Some(if expanded { "Collapse" } else { "Expand" }));

            let generation = animation_generation.get().wrapping_add(1);
            animation_generation.set(generation);
            animating.set(true);

            if expanded {
                // Restore the hidden rows as the start pane before growing.
                // GtkPaned hides its divider whenever a pane is absent.
                let was_detached = paned.start_child().is_none();
                if was_detached {
                    paned.set_start_child(Some(&revealer));
                    paned.set_position(paned.min_position());
                }

                let from = paned.position().max(0);
                revealer.set_reveal_child(true);
                let album_height = sidebar
                    .upgrade()
                    .and_then(|sidebar| section_positions(&sidebar))
                    .and_then(|positions| positions.albums)
                    .unwrap_or(0);
                let target = paned.min_position().saturating_add(album_height);
                animate_sidebar_pane_position(
                    &paned,
                    &rows,
                    from,
                    target,
                    animation_generation.clone(),
                    generation,
                    animating.clone(),
                    Some(after_section_animation(&sidebar)),
                );
            } else {
                let from = paned.position().max(0);
                let target = paned.min_position();
                let paned_for_finish = paned.clone();
                let revealer_for_finish = revealer.clone();
                let state_for_finish = state.clone();
                let settle = after_section_animation(&sidebar);
                let finish: Rc<dyn Fn()> = Rc::new(move || {
                    if !state_for_finish.borrow().albums_expanded {
                        // Match Folders: remove the collapsed pane so its
                        // native draggable divider disappears too.
                        paned_for_finish.set_start_child(None::<&gtk::Widget>);
                        revealer_for_finish.set_reveal_child(false);
                    }
                    settle();
                });
                animate_sidebar_pane_position(
                    &paned,
                    &rows,
                    from,
                    target,
                    animation_generation.clone(),
                    generation,
                    animating.clone(),
                    Some(finish),
                );
            }
        })
    };

    {
        let state = state.clone();
        let set_expanded = set_albums_expanded.clone();
        album_indicator.connect_clicked(move |_| {
            let expanded = !state.borrow().albums_expanded;
            set_expanded(expanded);
        });
    }

    // Double-click anywhere on the Albums heading to collapse/expand.
    {
        let state = state.clone();
        let set_expanded = set_albums_expanded.clone();
        let double_click = gtk::GestureClick::new();
        double_click.set_button(1);
        double_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        double_click.connect_pressed(move |gesture, n_press, _, _| {
            if n_press == 2 {
                let expanded = !state.borrow().albums_expanded;
                set_expanded(expanded);
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        album_heading.add_controller(double_click);
    }

    // Right-click the Albums heading: Reveal All. Albums has no nested
    // branches, so the section is the whole scope.
    {
        let set_expanded = set_albums_expanded.clone();
        let sidebar = outer.downgrade();
        attach_section_context_menu(
            &album_heading,
            Rc::new(move || {
                // First the height: a collapsed section opens to it.
                if let Some(sidebar) = sidebar.upgrade() {
                    reveal_rows(&sidebar, Divider::Albums);
                }
                set_expanded(true);
            }),
        );
    }

    let set_folders_expanded: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let paned = folder_share_paned.clone();
        let revealer = folder_revealer.clone();
        let rows = folder_rows_part.clone();
        let indicator = folder_indicator.clone();
        let sidebar = outer.downgrade();
        let animating = folder_pane_animating.clone();
        let animation_generation = folder_pane_animation_generation.clone();
        Rc::new(move |expanded| {
            if state.borrow().folders_expanded == expanded {
                return;
            }

            state.borrow_mut().folders_expanded = expanded;
            if let Some(sidebar) = sidebar.upgrade() {
                sections_open_changed(&sidebar);
            }
            set_sidebar_action_icon(
                &indicator,
                if expanded {
                    "pan-down-symbolic"
                } else {
                    "pan-end-symbolic"
                },
            );
            indicator.set_tooltip_text(Some(if expanded { "Collapse" } else { "Expand" }));

            let generation = animation_generation.get().wrapping_add(1);
            animation_generation.set(generation);
            animating.set(true);

            if expanded {
                // Reattach hidden at zero height, then reveal and grow the
                // native pane. If a collapse was interrupted, continue from
                // the current position instead of jumping back to zero.
                let was_detached = paned.start_child().is_none();
                if was_detached {
                    paned.set_start_child(Some(&revealer));
                    paned.set_position(0);
                }

                let from = paned.position().max(0);
                revealer.set_reveal_child(true);
                // Folders grows to everything Shared does not keep.
                let target = sidebar
                    .upgrade()
                    .and_then(|sidebar| section_positions(&sidebar))
                    .and_then(|positions| positions.folder_share)
                    .unwrap_or_else(|| paned.max_position());
                animate_sidebar_pane_position(
                    &paned,
                    &rows,
                    from,
                    target,
                    animation_generation.clone(),
                    generation,
                    animating.clone(),
                    Some(after_section_animation(&sidebar)),
                );
            } else {
                let from = paned.position().max(0);
                let settle = after_section_animation(&sidebar);
                let paned_for_finish = paned.clone();
                let revealer_for_finish = revealer.clone();
                let state_for_finish = state.clone();
                let finish: Rc<dyn Fn()> = Rc::new(move || {
                    if !state_for_finish.borrow().folders_expanded {
                        // Detach the start pane so the divider auto-hides,
                        // exactly like the collapsed Albums pane.
                        paned_for_finish.set_start_child(None::<&gtk::Widget>);
                        revealer_for_finish.set_reveal_child(false);
                    }
                    settle();
                });

                animate_sidebar_pane_position(
                    &paned,
                    &rows,
                    from,
                    0,
                    animation_generation.clone(),
                    generation,
                    animating.clone(),
                    Some(finish),
                );
            }
        })
    };

    {
        let state = state.clone();
        let set_expanded = set_folders_expanded.clone();
        folder_indicator.connect_clicked(move |_| {
            let expanded = !state.borrow().folders_expanded;
            set_expanded(expanded);
        });
    }

    // Double-click the Folders heading to collapse/expand the whole tree.
    {
        let state = state.clone();
        let set_expanded = set_folders_expanded.clone();
        let double_click = gtk::GestureClick::new();
        double_click.set_button(1);
        double_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        double_click.connect_pressed(move |gesture, n_press, _, _| {
            if n_press == 2 {
                let expanded = !state.borrow().folders_expanded;
                set_expanded(expanded);
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        folder_heading.add_controller(double_click);
    }

    // Right-click the Folders heading: Reveal All expands the section and
    // every nested branch (so all contents are visible without fighting the
    // divider).
    {
        let state_for_reveal_action = state.clone();
        let list_for_reveal_action = folder_list.clone();
        let sidebar_for_reveal = outer.downgrade();
        let set_expanded = set_folders_expanded.clone();
        attach_section_context_menu(
            &folder_heading,
            Rc::new(move || {
                open_all_branches(&list_for_reveal_action, &state_for_reveal_action);
                if let Some(sidebar) = sidebar_for_reveal.upgrade() {
                    set_expanded(true);
                    schedule_all_folder_rows(&sidebar);
                }
            }),
        );
    }

    {
        let list = folder_list.clone();
        let state = state.clone();
        let toggle = folder_mode_toggle.clone();
        let on_folder_display_mode_changed = on_folder_display_mode_changed.clone();
        folder_mode_toggle.connect_clicked(move |_| {
            let new_mode = {
                let mut state = state.borrow_mut();
                state.folder_display_mode = match state.folder_display_mode {
                    FolderDisplayMode::Tree => FolderDisplayMode::ImportedOnly,
                    FolderDisplayMode::ImportedOnly => FolderDisplayMode::Tree,
                };
                state.folder_display_mode
            };
            set_folder_mode_toggle_presentation(&toggle, new_mode);
            rebuild_folder_list_from_rows(&list, &state);
            on_folder_display_mode_changed(new_mode);
        });
    }

    // Folder rows install their context menu while they are created, so these
    // callbacks must be available on the ListBox before populate_folders().
    unsafe {
        folder_list.set_data(FOLDER_REFRESH_KEY, on_refresh_folder.clone());
        folder_list.set_data(FOLDER_STATISTICS_KEY, on_folder_statistics.clone());
        folder_list.set_data(FOLDER_REMOVE_KEY, on_remove_folder.clone());
        folder_list.set_data(FOLDER_FAVORITE_KEY, on_folder_favorite.clone());
        folder_list.set_data(FOLDER_WATCH_KEY, on_folder_watch.clone());
        share_list.set_data(FOLDER_REFRESH_KEY, on_refresh_folder);
        share_list.set_data(FOLDER_STATISTICS_KEY, on_folder_statistics);
        share_list.set_data(FOLDER_REMOVE_KEY, on_remove_folder);
        share_list.set_data(FOLDER_FAVORITE_KEY, on_folder_favorite);
        share_list.set_data(FOLDER_WATCH_KEY, on_folder_watch);
    }

    populate_albums(&album_list, albums, &on_delete_album);
    populate_folders(&folder_list, folders, &state, &on_unavailable);
    // The first refresh must be able to resolve the share list just like all
    // later refreshes. Register it before populating saved network roots.
    unsafe {
        outer.set_data(SHARE_LIST_KEY, share_list.clone());
    }
    refresh_network_shares(&outer, folders, &state, &on_unavailable);

    outer.set_child(Some(&root));

    // Show the saved section heights (or the five-row Albums and three-row
    // Shared defaults) once the panes are mapped, and again whenever GTK
    // gives them a different amount of room: window restore, resize,
    // maximise, library switch or a section reveal. Every pass recomputes
    // from the saved heights, so a squeeze is never remembered.
    for paned in [&section_paned, &folder_share_paned] {
        let sidebar = outer.downgrade();
        paned.connect_map(move |_| {
            if let Some(sidebar) = sidebar.upgrade() {
                schedule_section_heights(&sidebar);
            }
        });
        let sidebar = outer.downgrade();
        paned.connect_notify_local(Some("max-position"), move |_, _| {
            if let Some(sidebar) = sidebar.upgrade() {
                schedule_section_heights(&sidebar);
            }
        });
    }
    install_divider_recorder(&outer, &section_paned, Divider::Albums);
    install_divider_recorder(&outer, &folder_share_paned, Divider::Shared);

    // Store stable widget/state handles on the existing GtkScrolledWindow so
    // refresh() and append_folder() can update only the relevant sections
    // without changing any caller-facing API.
    unsafe {
        outer.set_data(STATE_KEY, state);
        outer.set_data(VISIBILITY_KEY, visibility);
        outer.set_data(LIBRARY_LIST_KEY, library_list);
        outer.set_data(LIBRARY_HEADING_KEY, library_heading);
        outer.set_data(LIBRARY_REVEALER_KEY, library_revealer);
        outer.set_data(LIBRARY_SCROLL_KEY, library_scroll);
        outer.set_data(LIBRARY_LINE_KEY, library_line);
        outer.set_data(LIBRARY_INDICATOR_KEY, library_indicator);
        outer.set_data(ALBUM_LIST_KEY, album_list);
        outer.set_data(ALBUM_HEADING_KEY, album_heading);
        outer.set_data(ALBUM_REVEALER_KEY, album_revealer);
        outer.set_data(ALBUM_INDICATOR_KEY, album_indicator);
        outer.set_data(FOLDER_LIST_KEY, folder_list);
        outer.set_data(FOLDER_HEADING_KEY, folder_heading);
        outer.set_data(FOLDER_SCROLL_KEY, folder_scroll);
        outer.set_data(FOLDER_REVEALER_KEY, folder_revealer);
        outer.set_data(FOLDER_INDICATOR_KEY, folder_indicator);
        outer.set_data(FOLDER_MODE_TOGGLE_KEY, folder_mode_toggle);
        outer.set_data(FOLDER_MODE_CHANGED_KEY, on_folder_display_mode_changed);
        outer.set_data(FOLDER_SHARE_PANED_KEY, folder_share_paned);
        outer.set_data(
            SECTION_HEIGHTS_KEY,
            Rc::new(SectionHeightsSlot {
                setters: Some(SectionSetters {
                    library: set_library_expanded,
                    albums: set_albums_expanded.clone(),
                    folders: set_folders_expanded.clone(),
                    shared: set_shares_expanded.clone(),
                }),
                library: Some(library_room),
                shared_rows: Some(share_rows),
                ..SectionHeightsSlot::default()
            }),
        );
        outer.set_data(ALBUM_PANE_ANIMATING_KEY, album_pane_animating);
        outer.set_data(SHARES_EXPANDED_KEY, shares_expanded.clone());
        outer.set_data(FOLDER_PANE_ANIMATING_KEY, folder_pane_animating);
        outer.set_data(FOLDER_LAYOUT_GENERATION_KEY, Rc::new(Cell::new(0_u64)));
        outer.set_data(SECTION_PANED_KEY, section_paned);
        outer.set_data(FOLDER_SECTION_KEY, folder_section);
        outer.set_data(SHARE_SECTION_KEY, share_section);
        outer.set_data(SHARE_MODE_TOGGLE_KEY, share_mode_toggle);
        outer.set_data(FILTER_SYNCING_KEY, filter_syncing);
        outer.set_data(ROW_ACTIVATED_KEY, on_activated);
    }

    apply_visibility(&outer, visibility);

    let keyboard = gtk::EventControllerKey::new();
    keyboard.set_propagation_phase(gtk::PropagationPhase::Capture);
    let sidebar_for_keyboard = outer.clone();
    keyboard.connect_key_pressed(move |_, key, _, modifiers| {
        handle_keyboard_navigation(&sidebar_for_keyboard, key, modifiers)
    });
    outer.add_controller(keyboard);

    outer
}

/// Rebuild the library and folder rows (and Network Shares) from fresh data.
/// Headings and buttons were wired once in `build`. Album rows are not
/// touched: the window's Album list is their only writer.
pub fn refresh(
    scrolled: &gtk::ScrolledWindow,
    folders: &[Folder],
    counts: SidebarCounts,
    on_unavailable: Rc<dyn Fn()>,
) {
    let Some(state) = sidebar_state(scrolled) else {
        return;
    };
    let Some(library_list) = stored_widget::<gtk::ListBox>(scrolled, LIBRARY_LIST_KEY) else {
        return;
    };
    let Some(folder_list) = stored_widget::<gtk::ListBox>(scrolled, FOLDER_LIST_KEY) else {
        return;
    };
    replace_rows(scrolled, || {
        clear_list(&library_list);
        populate_library(
            &library_list,
            counts,
            &on_unavailable,
            &stored_history_clear_callback(scrolled),
            scrolled,
        );

        clear_list(&folder_list);
        populate_folders(&folder_list, folders, &state, &on_unavailable);
        refresh_network_shares(scrolled, folders, &state, &on_unavailable);
        apply_visibility(scrolled, sidebar_visibility(scrolled));
        if let Some(SidebarFilter::Rating(_)) = current_filter(scrolled) {
            set_rating_expanded(scrolled, true);
        }
    });

    if let Some(revealer) = stored_widget::<gtk::Revealer>(scrolled, LIBRARY_REVEALER_KEY) {
        revealer.set_reveal_child(state.borrow().library_expanded);
    }
    if let Some(indicator) = stored_widget::<gtk::Button>(scrolled, LIBRARY_INDICATOR_KEY) {
        set_sidebar_action_icon(
            &indicator,
            if state.borrow().library_expanded {
                "pan-down-symbolic"
            } else {
                "pan-end-symbolic"
            },
        );
    }
    if let Some(revealer) = stored_widget::<gtk::Revealer>(scrolled, ALBUM_REVEALER_KEY) {
        revealer.set_reveal_child(state.borrow().albums_expanded);
    }
    if let Some(indicator) = stored_widget::<gtk::Button>(scrolled, ALBUM_INDICATOR_KEY) {
        set_sidebar_action_icon(
            &indicator,
            if state.borrow().albums_expanded {
                "pan-down-symbolic"
            } else {
                "pan-end-symbolic"
            },
        );
    }
    if let Some(revealer) = stored_widget::<gtk::Revealer>(scrolled, FOLDER_REVEALER_KEY) {
        // Mirror the Albums refresh: assert reveal state only. The pane
        // position/vexpand is owned by the collapse animation and the user's
        // divider drags; forcing vexpand here would break re-expansion after
        // a collapsed pane was detached.
        let expanded = state.borrow().folders_expanded;
        revealer.set_reveal_child(expanded);
    }
    if let Some(indicator) = stored_widget::<gtk::Button>(scrolled, FOLDER_INDICATOR_KEY) {
        set_sidebar_action_icon(
            &indicator,
            if state.borrow().folders_expanded {
                "pan-down-symbolic"
            } else {
                "pan-end-symbolic"
            },
        );
    }
}

/// Update library counters without replacing sidebar rows. Scan
/// progress calls this frequently, so preserving row identity avoids repeated
/// layout, selection changes, and signal reconnection on the GTK thread.
pub fn update_library_counts(scrolled: &gtk::ScrolledWindow, counts: SidebarCounts) {
    if set_library_has(scrolled, LibraryHas::of(&counts)) {
        apply_library_visibility(scrolled, sidebar_visibility(scrolled));
        schedule_section_heights(scrolled);
    }
    let Some(list) = stored_widget::<gtk::ListBox>(scrolled, LIBRARY_LIST_KEY) else {
        return;
    };
    for (filter, count) in [
        (SidebarFilter::All, counts.photos),
        (SidebarFilter::Favorites, counts.favorites),
        (SidebarFilter::RecentlyAdded, counts.recently_added),
        (SidebarFilter::Ratings, counts.ratings.iter().sum()),
        (SidebarFilter::History, counts.history),
        (SidebarFilter::Collages, counts.collages),
        (SidebarFilter::Videos, counts.videos),
    ] {
        let Some(row) = row_for_filter(&list, filter) else {
            continue;
        };
        if let Some(label) = unsafe { row.data::<gtk::Label>(FILTER_COUNT_LABEL_KEY) } {
            unsafe { label.as_ref() }.set_text(&format_count(count));
        }
    }
    for rating in 1..=5_u8 {
        if let Some(row) = rating_row(&list, rating) {
            if let Some(label) = unsafe { row.data::<gtk::Label>(FILTER_COUNT_LABEL_KEY) } {
                unsafe { label.as_ref() }
                    .set_text(&format_count(counts.ratings[(rating - 1) as usize]));
            }
        }
    }
}

/// A sidebar holding only the Library list, for tests outside this module
/// that check what `update_library_counts` shows.
#[cfg(test)]
pub fn library_sidebar_for_test(counts: SidebarCounts) -> gtk::ScrolledWindow {
    let no_args: Rc<dyn Fn()> = Rc::new(|| {});
    let list = gtk::ListBox::new();
    let sidebar = gtk::ScrolledWindow::new();
    unsafe {
        sidebar.set_data(LIBRARY_LIST_KEY, list.clone());
    }
    populate_library(&list, counts, &no_args, &no_args, &sidebar);
    sidebar
}

/// The count a Library row shows, for tests outside this module.
#[cfg(test)]
pub fn library_count_for_test(scrolled: &gtk::ScrolledWindow, filter: SidebarFilter) -> String {
    let list = stored_widget::<gtk::ListBox>(scrolled, LIBRARY_LIST_KEY).unwrap();
    let row = row_for_filter(&list, filter).unwrap();
    let label = unsafe { row.data::<gtk::Label>(FILTER_COUNT_LABEL_KEY).unwrap() };
    unsafe { label.as_ref() }.text().to_string()
}

/// Refresh only album names after an album edit. Avoid rebuilding the folder
/// tree, which may be receiving progressive scan updates at the same time.
/// The Library section's heading for the open library: its name in the
/// headings' capitals, or "LIBRARY" when the name is unknown or blank.
pub(crate) fn library_heading_text(name: Option<&str>) -> String {
    match name.map(str::trim) {
        Some(name) if !name.is_empty() => name.to_uppercase(),
        _ => "LIBRARY".to_string(),
    }
}

/// Show the open library's name as the Library section's heading (at
/// startup and after a library switch); the full name is its tooltip.
pub fn set_library_name(scrolled: &gtk::ScrolledWindow, name: Option<&str>) {
    let Some(heading) = stored_widget::<gtk::Box>(scrolled, LIBRARY_HEADING_KEY) else {
        return;
    };
    let Some(title) = heading
        .first_child()
        .and_then(|child| child.downcast::<gtk::Label>().ok())
    else {
        return;
    };
    title.set_text(&library_heading_text(name));
    title.set_tooltip_text(name.map(str::trim).filter(|name| !name.is_empty()));
}

pub fn refresh_album_rows(
    scrolled: &gtk::ScrolledWindow,
    albums: &[Album],
    on_delete_album: &Rc<dyn Fn(i64)>,
) {
    let Some(album_list) = stored_widget::<gtk::ListBox>(scrolled, ALBUM_LIST_KEY) else {
        return;
    };
    replace_rows(scrolled, || {
        clear_list(&album_list);
        populate_albums(&album_list, albums, on_delete_album);
    });
}

/// Rebuild only the folder rows from fresh folder data while preserving the
/// scroll position.
pub fn refresh_folder_rows(
    scrolled: &gtk::ScrolledWindow,
    folders: &[Folder],
    on_unavailable: &Rc<dyn Fn()>,
) {
    let Some(state) = sidebar_state(scrolled) else {
        return;
    };
    let Some(folder_list) = stored_widget::<gtk::ListBox>(scrolled, FOLDER_LIST_KEY) else {
        return;
    };
    replace_rows(scrolled, || {
        clear_list(&folder_list);
        populate_folders(&folder_list, folders, &state, on_unavailable);
        refresh_network_shares(scrolled, folders, &state, on_unavailable);
    });
}

fn row_for_filter(list: &gtk::ListBox, filter: SidebarFilter) -> Option<gtk::ListBoxRow> {
    let mut child = list.first_child();
    while let Some(widget) = child {
        let next = widget.next_sibling();
        if let Ok(row) = widget.downcast::<gtk::ListBoxRow>() {
            let matches = unsafe {
                row.data::<SidebarFilter>("picasa-filter")
                    .is_some_and(|value| *value.as_ref() == filter)
            };
            if matches {
                return Some(row);
            }
        }
        child = next;
    }
    None
}

/// Folder rows currently presented to the user, in sidebar order.
///
/// Tree mode returns only the rows that are presently visible in the expanded
/// tree. Imported-only mode naturally returns just the explicitly imported
/// roots because those are the only rows built for that mode.
/// The destinations the sidebar shows, in its order: library rows, album rows
/// (manual and Smart), folder rows. Rows hidden by the sidebar's visibility
/// settings, rating rows while Ratings is collapsed and folder rows hidden in
/// a collapsed tree are left out; a collapsed section heading keeps its rows.
pub fn navigation_destinations(scrolled: &gtk::ScrolledWindow) -> Vec<SidebarFilter> {
    let mut destinations = Vec::new();
    for key in [LIBRARY_LIST_KEY, ALBUM_LIST_KEY, FOLDER_LIST_KEY] {
        let Some(list) = stored_widget::<gtk::ListBox>(scrolled, key) else {
            continue;
        };
        let mut child = list.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            let Ok(row) = widget.downcast::<gtk::ListBoxRow>() else {
                continue;
            };
            if !row.is_visible() {
                continue;
            }
            let filter = unsafe {
                row.data::<SidebarFilter>("picasa-filter")
                    .map(|filter| *filter.as_ref())
            };
            destinations.extend(filter);
        }
    }
    destinations
}

pub fn set_folder_display_mode(scrolled: &gtk::ScrolledWindow, mode: FolderDisplayMode) -> bool {
    let Some(state) = sidebar_state(scrolled) else {
        return false;
    };
    if state.borrow().folder_display_mode == mode {
        return false;
    }

    state.borrow_mut().folder_display_mode = mode;
    if let Some(toggle) = stored_widget::<gtk::Button>(scrolled, FOLDER_MODE_TOGGLE_KEY) {
        set_folder_mode_toggle_presentation(&toggle, mode);
    }
    if let Some(list) = stored_widget::<gtk::ListBox>(scrolled, FOLDER_LIST_KEY) {
        rebuild_folder_list_from_rows(&list, &state);
    }
    let callback = unsafe {
        scrolled
            .data::<Rc<dyn Fn(FolderDisplayMode)>>(FOLDER_MODE_CHANGED_KEY)
            .map(|callback| callback.as_ref().clone())
    };
    if let Some(callback) = callback {
        callback(mode);
    }
    true
}

pub fn set_active_filter(scrolled: &gtk::ScrolledWindow, filter: SidebarFilter) {
    unsafe {
        scrolled.set_data(CURRENT_FILTER_KEY, filter);
    }
    if matches!(filter, SidebarFilter::Rating(_)) {
        set_rating_expanded(scrolled, true);
    }

    // The old scroll-location marker is separate from ListBox selection. Once
    // a real destination becomes active it must be cleared even for Folder
    // destinations, otherwise GTK can show two highlighted folder rows: the
    // newly selected row plus the stale scroll-location marker.
    set_scroll_location(scrolled, None);

    let folder_scroll_value = matches!(filter, SidebarFilter::Folder(_))
        .then(|| folder_scroll_value(scrolled))
        .flatten();
    sync_filter_selection(scrolled, filter);
    restore_folder_scroll(scrolled, folder_scroll_value);
    if matches!(filter, SidebarFilter::Album(_)) {
        scroll_album_into_view(scrolled, filter);
    }
}

/// Bring the opened album's row into view when it was opened elsewhere (the
/// Albums page, search, the last session). A row in view does not move.
fn scroll_album_into_view(sidebar: &gtk::ScrolledWindow, filter: SidebarFilter) {
    let Some(list) = stored_widget::<gtk::ListBox>(sidebar, ALBUM_LIST_KEY) else {
        return;
    };
    let sidebar = sidebar.downgrade();
    let frames = Cell::new(0);
    list.add_tick_callback(move |list, _| {
        let opened = sidebar
            .upgrade()
            .and_then(|sidebar| current_filter(&sidebar));
        if opened != Some(filter) {
            return glib::ControlFlow::Break;
        }
        // New rows have no place until they are laid out.
        frames.set(frames.get() + 1);
        if frames.get() < 3 {
            return glib::ControlFlow::Continue;
        }
        let row = row_for_filter(list, filter).filter(|row| row.is_mapped());
        let scroll = list
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>();
        if let (Some(row), Some(scroll)) = (row, scroll) {
            if let Some(bounds) = row.compute_bounds(&scroll) {
                let adjustment = scroll.vadjustment();
                let top = adjustment.value() + f64::from(bounds.y());
                adjustment.clamp_page(top, top + f64::from(bounds.height()));
            }
        }
        glib::ControlFlow::Break
    });
}

/// Rebuilding a tree restores selection without activating a destination or
/// clearing the separate scroll-location marker.
fn sync_filter_selection(scrolled: &gtk::ScrolledWindow, filter: SidebarFilter) {
    let syncing = unsafe {
        scrolled
            .data::<Rc<Cell<bool>>>(FILTER_SYNCING_KEY)
            .map(|data| data.as_ref().clone())
    };
    let Some(syncing) = syncing else {
        return;
    };

    syncing.set(true);
    if let Some(library_list) = stored_widget::<gtk::ListBox>(scrolled, LIBRARY_LIST_KEY) {
        library_list.unselect_all();
    }
    if let Some(album_list) = stored_widget::<gtk::ListBox>(scrolled, ALBUM_LIST_KEY) {
        album_list.unselect_all();
    }
    if let Some(folder_list) = stored_widget::<gtk::ListBox>(scrolled, FOLDER_LIST_KEY) {
        folder_list.unselect_all();
    }
    if let Some(share_list) = stored_widget::<gtk::ListBox>(scrolled, SHARE_LIST_KEY) {
        share_list.unselect_all();
    }

    match filter {
        SidebarFilter::All
        | SidebarFilter::Favorites
        | SidebarFilter::Ratings
        | SidebarFilter::Rating(_)
        | SidebarFilter::RecentlyAdded
        | SidebarFilter::History
        | SidebarFilter::Collages
        | SidebarFilter::Videos => {
            select_matching_row(scrolled, LIBRARY_LIST_KEY, filter);
        }
        SidebarFilter::Library | SidebarFilter::Albums => {}
        SidebarFilter::Album(_) => {
            select_matching_row(scrolled, ALBUM_LIST_KEY, filter);
        }
        SidebarFilter::Folder(_) => {
            select_matching_row(scrolled, FOLDER_LIST_KEY, filter);
            // The same Folder filter may be presented by a share row when the
            // target is a registered network share root.
            select_matching_row(scrolled, SHARE_LIST_KEY, filter);
        }
    }
    syncing.set(false);
}

fn current_filter(scrolled: &gtk::ScrolledWindow) -> Option<SidebarFilter> {
    unsafe {
        scrolled
            .data::<SidebarFilter>(CURRENT_FILTER_KEY)
            .map(|filter| *filter.as_ref())
    }
}

fn sidebar_state(scrolled: &gtk::ScrolledWindow) -> Option<Rc<RefCell<SidebarState>>> {
    unsafe {
        scrolled
            .data::<Rc<RefCell<SidebarState>>>(STATE_KEY)
            .map(|state| state.as_ref().clone())
    }
}

/// Which rows that need something to show have it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct LibraryHas {
    collages: bool,
    videos: bool,
}

impl LibraryHas {
    fn of(counts: &SidebarCounts) -> Self {
        Self {
            collages: counts.collages > 0,
            videos: counts.videos > 0,
        }
    }
}

fn library_has(scrolled: &gtk::ScrolledWindow) -> LibraryHas {
    unsafe {
        scrolled
            .data::<LibraryHas>(LIBRARY_HAS_KEY)
            .map_or_else(LibraryHas::default, |has| *has.as_ref())
    }
}

/// `changed` runs when the library gets its first collage or video or loses
/// its last, for the compact rail, which shows the same destinations.
pub(crate) fn connect_library_has_changed(
    scrolled: &gtk::ScrolledWindow,
    changed: Rc<dyn Fn()>,
) {
    unsafe { scrolled.set_data(LIBRARY_HAS_CHANGED_KEY, changed) };
}

/// Remember what there is. True when that is news.
fn set_library_has(scrolled: &gtk::ScrolledWindow, has: LibraryHas) -> bool {
    let before = library_has(scrolled);
    unsafe { scrolled.set_data(LIBRARY_HAS_KEY, has) };
    if before == has {
        return false;
    }
    let changed = unsafe {
        (scrolled.data::<Rc<dyn Fn()>>(LIBRARY_HAS_CHANGED_KEY))
            .map(|changed| changed.as_ref().clone())
    };
    if let Some(changed) = changed {
        changed();
    }
    true
}

fn sidebar_visibility(scrolled: &gtk::ScrolledWindow) -> SidebarVisibility {
    unsafe {
        scrolled
            .data::<SidebarVisibility>(VISIBILITY_KEY)
            .map(|visibility| *visibility.as_ref())
            .unwrap_or_default()
    }
}

/// Mark whether the sidebar is explicitly pinned open.
///
/// Pinned means mouse-leave must not auto-hide it.
pub fn set_pinned(scrolled: &gtk::ScrolledWindow, pinned: bool) {
    let Some(state) = sidebar_state(scrolled) else {
        return;
    };

    let state = state.borrow();
    state.pinned.set(pinned);

    if pinned {
        state.hover_open.set(false);
    }
}

/// Returns true when the sidebar was explicitly pinned open.
pub fn is_pinned(scrolled: &gtk::ScrolledWindow) -> bool {
    sidebar_state(scrolled)
        .map(|state| state.borrow().pinned.get())
        .unwrap_or(true)
}

/// Record that the sidebar was opened temporarily by the left-edge hover.
///
/// The reveal decision (pinned vs collapsed peek) lives in the layout; this
/// flag is the raw "opened by hover, auto-close on leave" state.
pub fn set_hover_open(scrolled: &gtk::ScrolledWindow, hover_open: bool) {
    let Some(state) = sidebar_state(scrolled) else {
        return;
    };

    let state = state.borrow();
    state.hover_open.set(hover_open);
}

/// Clear temporary hover-open state after the sidebar auto-hides.
pub fn clear_hover_open(scrolled: &gtk::ScrolledWindow) {
    let Some(state) = sidebar_state(scrolled) else {
        return;
    };
    state.borrow().hover_open.set(false);
}

fn stored_widget<T>(scrolled: &gtk::ScrolledWindow, key: &str) -> Option<T>
where
    T: IsA<gtk::Widget> + Clone + 'static,
{
    unsafe {
        scrolled
            .data::<T>(key)
            .map(|widget| widget.as_ref().clone())
    }
}

fn stored_history_clear_callback(scrolled: &gtk::ScrolledWindow) -> Rc<dyn Fn()> {
    unsafe {
        scrolled
            .data::<Rc<dyn Fn()>>(HISTORY_CLEAR_CALLBACK_KEY)
            .map(|callback| callback.as_ref().clone())
            .unwrap_or_else(|| Rc::new(|| {}))
    }
}

fn stored_rating_expanded(scrolled: &gtk::ScrolledWindow) -> Rc<Cell<bool>> {
    unsafe {
        if let Some(expanded) = scrolled
            .data::<Rc<Cell<bool>>>(RATING_EXPANDED_KEY)
            .map(|expanded| expanded.as_ref().clone())
        {
            return expanded;
        }
    }
    let expanded = Rc::new(Cell::new(false));
    unsafe { scrolled.set_data(RATING_EXPANDED_KEY, expanded.clone()) };
    expanded
}

fn set_rating_expanded(scrolled: &gtk::ScrolledWindow, show: bool) {
    stored_rating_expanded(scrolled).set(show);
    if let Some(indicator) = stored_widget::<gtk::Button>(scrolled, RATING_INDICATOR_KEY) {
        set_sidebar_action_icon(
            &indicator,
            if show {
                "pan-down-symbolic"
            } else {
                "pan-end-symbolic"
            },
        );
        indicator.set_tooltip_text(Some(if show { "Collapse" } else { "Expand" }));
    }
    let ratings_visible = sidebar_visibility(scrolled).ratings;
    if let Some(list) = stored_widget::<gtk::ListBox>(scrolled, LIBRARY_LIST_KEY) {
        for rating in 1..=5_u8 {
            if let Some(row) = rating_row(&list, rating) {
                row.set_visible(show && ratings_visible);
            }
        }
    }
}

fn select_matching_row(scrolled: &gtk::ScrolledWindow, list_key: &str, filter: SidebarFilter) {
    let Some(list) = stored_widget::<gtk::ListBox>(scrolled, list_key) else {
        return;
    };

    let mut child = list.first_child();
    while let Some(widget) = child {
        if let Ok(row) = widget.clone().downcast::<gtk::ListBoxRow>() {
            let matches = unsafe {
                row.data::<SidebarFilter>("picasa-filter")
                    .map(|value| *value.as_ref() == filter)
                    .unwrap_or(false)
            };
            if matches {
                list.select_row(Some(&row));
                return;
            }
        }
        child = widget.next_sibling();
    }
}

fn section_list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    list.set_hexpand(true);
    list.add_css_class("navigation-sidebar");
    list.add_css_class("sidebar-section-list");
    list
}

/// Put `list` in its scroller, with the highlight that glides behind it.
fn show_gliding(scroll: &gtk::ScrolledWindow, list: &gtk::ListBox) {
    let glide = RowGlide::round(list);
    glide.wait_for_scroll(&scroll.vadjustment());
    scroll.set_child(Some(&glide));
    // GTK finds it by itself only for a list directly in a scroller.
    list.set_adjustment(Some(&scroll.vadjustment()));
}

type ActivatedSlot = Rc<RefCell<Option<Rc<dyn Fn(SidebarFilter)>>>>;

/// Call `on_activated` when a row is clicked or chosen with Enter, also the
/// row that is selected already, which selects nothing new.
pub(crate) fn connect_row_activated(
    sidebar: &gtk::ScrolledWindow,
    on_activated: Rc<dyn Fn(SidebarFilter)>,
) {
    if let Some(slot) = unsafe { sidebar.data::<ActivatedSlot>(ROW_ACTIVATED_KEY) } {
        unsafe { slot.as_ref() }.replace(Some(on_activated));
    }
}

fn connect_filter_list(
    list: &gtk::ListBox,
    on_filter: Rc<dyn Fn(SidebarFilter)>,
    syncing: Rc<Cell<bool>>,
    on_activated: &ActivatedSlot,
) {
    let activated = on_activated.clone();
    list.connect_row_activated(move |_, row| {
        let filter = unsafe { row.data::<SidebarFilter>("picasa-filter") };
        let on_activated = activated.borrow().clone();
        if let (Some(filter), Some(on_activated)) = (filter, on_activated) {
            on_activated(unsafe { *filter.as_ref() });
        }
    });
    list.connect_row_selected(move |list, row| {
        let Some(row) = row else { return };
        remember_row(list, row);
        if syncing.get() {
            return;
        }
        if let Some(value) = unsafe { row.data::<SidebarFilter>("picasa-filter") } {
            on_filter(unsafe { *value.as_ref() });
        }
    });
}

fn clear_list(list: &gtk::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}

pub fn apply_visibility(scrolled: &gtk::ScrolledWindow, visibility: SidebarVisibility) {
    unsafe {
        scrolled.set_data(VISIBILITY_KEY, visibility);
    }

    if let Some(heading) = stored_widget::<gtk::Box>(scrolled, LIBRARY_HEADING_KEY) {
        heading.set_visible(visibility.library);
    }
    if let Some(revealer) = stored_widget::<gtk::Revealer>(scrolled, LIBRARY_REVEALER_KEY) {
        revealer.set_visible(visibility.library);
    }
    if let Some(heading) = stored_widget::<gtk::Box>(scrolled, ALBUM_HEADING_KEY) {
        heading.set_visible(visibility.albums);
    }
    if let Some(revealer) = stored_widget::<gtk::Revealer>(scrolled, ALBUM_REVEALER_KEY) {
        revealer.set_visible(visibility.albums);
    }
    if let Some(heading) = stored_widget::<gtk::Box>(scrolled, FOLDER_HEADING_KEY) {
        heading.set_visible(visibility.folders);
    }
    if let Some(revealer) = stored_widget::<gtk::Revealer>(scrolled, FOLDER_REVEALER_KEY) {
        revealer.set_visible(visibility.folders);
    }
    if let Some(section) = stored_widget::<gtk::Box>(scrolled, SHARE_SECTION_KEY) {
        section.set_visible(visibility.network_shares);
    }
    if let Some(section) = stored_widget::<gtk::Box>(scrolled, FOLDER_SECTION_KEY) {
        section.set_visible(visibility.folders);
    }
    if let Some(paned) = stored_widget::<gtk::Paned>(scrolled, SECTION_PANED_KEY) {
        paned.set_visible(visibility.albums || visibility.folders || visibility.network_shares);
    }

    apply_library_visibility(scrolled, visibility);
    schedule_section_heights(scrolled);
}

fn apply_library_visibility(scrolled: &gtk::ScrolledWindow, visibility: SidebarVisibility) {
    let Some(list) = stored_widget::<gtk::ListBox>(scrolled, LIBRARY_LIST_KEY) else {
        return;
    };
    let mut child = list.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        let Ok(row) = widget.downcast::<gtk::ListBoxRow>() else {
            continue;
        };
        let Some(filter) = (unsafe { row.data::<SidebarFilter>("picasa-filter") }) else {
            continue;
        };
        let visible = match unsafe { *filter.as_ref() } {
            SidebarFilter::All => visibility.all_photos,
            SidebarFilter::Favorites => visibility.favourites,
            SidebarFilter::Ratings => visibility.ratings,
            SidebarFilter::Rating(_) => {
                visibility.ratings && stored_rating_expanded(scrolled).get()
            }
            SidebarFilter::RecentlyAdded => visibility.recently_added,
            SidebarFilter::History => visibility.history,
            SidebarFilter::Collages => visibility.collages && library_has(scrolled).collages,
            SidebarFilter::Videos => visibility.videos && library_has(scrolled).videos,
            _ => true,
        };
        row.set_visible(visible);
    }
}

fn populate_library(
    list: &gtk::ListBox,
    counts: SidebarCounts,
    on_unavailable: &Rc<dyn Fn()>,
    on_clear_history: &Rc<dyn Fn()>,
    scrolled: &gtk::ScrolledWindow,
) {
    set_library_has(scrolled, LibraryHas::of(&counts));
    append_filter(
        list,
        "image-x-generic-symbolic",
        "All Photos",
        None,
        Some(counts.photos),
        SidebarFilter::All,
        false,
        on_unavailable,
    );
    append_filter(
        list,
        "x-office-calendar-symbolic",
        "Recent",
        None,
        Some(counts.recently_added),
        SidebarFilter::RecentlyAdded,
        false,
        on_unavailable,
    );
    append_filter(
        list,
        "emote-love-symbolic",
        "Favourites",
        None,
        Some(counts.favorites),
        SidebarFilter::Favorites,
        false,
        on_unavailable,
    );
    append_rating_section(list, counts.ratings, scrolled);
    let history = append_filter(
        list,
        "document-open-recent-symbolic",
        "History",
        None,
        Some(counts.history),
        SidebarFilter::History,
        false,
        on_unavailable,
    );
    attach_history_context_menu(&history, on_clear_history.clone());
    append_filter(
        list,
        crate::toolbar_action::icons::COLLAGE,
        "Collages",
        None,
        Some(counts.collages),
        SidebarFilter::Collages,
        false,
        on_unavailable,
    );
    append_filter(
        list,
        crate::toolbar_action::icons::VIDEO,
        "Videos",
        None,
        Some(counts.videos),
        SidebarFilter::Videos,
        false,
        on_unavailable,
    );
}

fn append_rating_section(parent: &gtk::ListBox, counts: [i64; 5], scrolled: &gtk::ScrolledWindow) {
    let expanded = stored_rating_expanded(scrolled).get();
    let header = gtk::ListBoxRow::new();
    header.add_css_class("sidebar-navigation-row");
    header.set_margin_top(SIDEBAR_ROW_MARGIN_Y);
    header.set_margin_bottom(SIDEBAR_ROW_MARGIN_Y);
    unsafe { header.set_data("picasa-filter", SidebarFilter::Ratings) };
    let header_content = gtk::Box::new(gtk::Orientation::Horizontal, SIDEBAR_ITEM_SPACING);
    header_content.add_css_class("sidebar-row-content");
    header_content.set_margin_top(SIDEBAR_ROW_PADDING_Y);
    header_content.set_margin_bottom(SIDEBAR_ROW_PADDING_Y);
    header_content.set_margin_start(SIDEBAR_ALIGNMENT_INSET);
    header_content.set_margin_end(SIDEBAR_CONTENT_INSET);
    let indicator = sidebar_action_button(
        if expanded {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        },
        Some(if expanded { "Collapse" } else { "Expand" }),
    );
    indicator.set_halign(gtk::Align::Center);
    indicator.set_valign(gtk::Align::Center);
    indicator.set_visible(false);
    let title_area = gtk::Box::new(gtk::Orientation::Horizontal, SIDEBAR_ITEM_SPACING);
    title_area.add_css_class("sidebar-icon-title");
    title_area.set_hexpand(true);
    title_area.append(&sidebar_icon_slot("starred-symbolic"));
    let heading = gtk::Label::new(Some("Ratings"));
    heading.set_valign(gtk::Align::Center);
    heading.set_xalign(0.0);
    heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title_area.append(&heading);
    title_area.set_tooltip_text(Some(
        "All rated photos. Double-click to toggle ratings.",
    ));
    header_content.append(&title_area);
    header_content.append(&indicator);
    let (trailing, count) = sidebar_count_column(Some(counts.iter().sum()), None);
    header_content.append(&trailing);
    if let Some(count) = count {
        unsafe { header.set_data(FILTER_COUNT_LABEL_KEY, count) };
    }
    header.set_child(Some(&header_content));
    unsafe {
        scrolled.set_data(RATING_HEADER_KEY, header.clone());
        scrolled.set_data(RATING_INDICATOR_KEY, indicator.clone());
    }
    parent.append(&header);

    for rating in 1..=5_u8 {
        let row = gtk::ListBoxRow::new();
        row.add_css_class("sidebar-navigation-row");
        row.set_margin_top(SIDEBAR_ROW_MARGIN_Y);
        row.set_margin_bottom(SIDEBAR_ROW_MARGIN_Y);
        row.set_visible(expanded);
        unsafe {
            row.set_data("picasa-filter", SidebarFilter::Rating(rating));
            row.set_data("picasa-rating", rating);
        }
        let content = gtk::Box::new(gtk::Orientation::Horizontal, SIDEBAR_ITEM_SPACING);
        content.add_css_class("sidebar-row-content");
        content.set_margin_top(SIDEBAR_ROW_PADDING_Y);
        content.set_margin_bottom(SIDEBAR_ROW_PADDING_Y);
        content.set_margin_start(
            SIDEBAR_ALIGNMENT_INSET + SIDEBAR_DISCLOSURE_SLOT + SIDEBAR_ITEM_SPACING,
        );
        content.set_margin_end(SIDEBAR_CONTENT_INSET);
        let label = gtk::Label::new(Some(&format!("{} {}", "★".repeat(rating as usize), rating)));
        label.set_xalign(0.0);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        content.append(&label);
        label.set_hexpand(true);
        label.set_valign(gtk::Align::Center);
        let (trailing, count) = sidebar_count_column(Some(counts[(rating - 1) as usize]), None);
        content.append(&trailing);
        let count = count.expect("rating count column always has a count label");
        unsafe { row.set_data(FILTER_COUNT_LABEL_KEY, count) };
        row.set_child(Some(&content));
        parent.append(&row);
    }

    let toggle_expanded: Rc<dyn Fn()> = {
        let scrolled = scrolled.clone();
        Rc::new(move || {
            let show = !stored_rating_expanded(&scrolled).get();
            set_rating_expanded(&scrolled, show);
        })
    };
    indicator.connect_clicked({
        let toggle_expanded = toggle_expanded.clone();
        move |_| toggle_expanded()
    });
    let heading_click = gtk::GestureClick::new();
    heading_click.set_button(1);
    heading_click.connect_pressed({
        let toggle_expanded = toggle_expanded.clone();
        move |gesture, press_count, _, _| {
            if press_count == 2 {
                toggle_expanded();
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        }
    });
    title_area.add_controller(heading_click);
}

fn rating_row(list: &gtk::ListBox, rating: u8) -> Option<gtk::ListBoxRow> {
    let mut child = list.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        let Ok(row) = widget.downcast::<gtk::ListBoxRow>() else {
            continue;
        };
        if unsafe { row.data::<u8>("picasa-rating") }
            .is_some_and(|value| unsafe { *value.as_ref() } == rating)
        {
            return Some(row);
        }
    }
    None
}

fn attach_history_context_menu(row: &gtk::ListBoxRow, on_clear_history: Rc<dyn Fn()>) {
    attach_row_menu(row, move |popover| {
        popover.add_css_class("album-context-menu");
        let clear_history = on_clear_history.clone();
        RightClickMenu::fill(popover).item("Clear History", move || clear_history());
    });
}

fn list_natural_height_for_rows(list: &gtk::ListBox, max_rows: usize) -> i32 {
    if max_rows == 0 {
        return 0;
    }

    let mut height = 0;
    let mut rows = 0;
    let mut child = list.first_child();
    while let Some(widget) = child {
        let next = widget.next_sibling();
        if let Ok(row) = widget.downcast::<gtk::ListBoxRow>() {
            let (_, natural, _, _) = row.measure(gtk::Orientation::Vertical, -1);
            height += natural.max(0);
            rows += 1;
            if rows >= max_rows {
                break;
            }
        }
        child = next;
    }
    height
}

fn populate_albums(list: &gtk::ListBox, albums: &[Album], on_delete_album: &Rc<dyn Fn(i64)>) {
    for album in albums {
        append_album_filter(list, album, on_delete_album);
    }
}

pub(crate) fn album_icon_name() -> &'static str {
    "pic-emblem-photos-symbolic"
}

/// The small symbolic icon that marks a Smart Album wherever albums are listed.
pub(crate) fn smart_album_icon_name() -> &'static str {
    "pic-smart-album-symbolic"
}

/// Window action that opens a Smart Album's rules (target: the album id).
pub(crate) const EDIT_ALBUM_RULES_ACTION: &str = "win.edit-album-rules";
/// Deletes every album made with the same rule as this one, after asking.
pub(crate) const DELETE_RULE_ALBUMS_ACTION: &str = "win.delete-rule-albums";

/// Window action that renames an album (target: the album id).
pub(crate) const RENAME_ALBUM_ACTION: &str = "win.rename-album";

/// Window action that exports an album's photos through the normal Export
/// dialog (target: the album id).
pub(crate) const EXPORT_ALBUM_ACTION: &str = "win.export-album";

#[cfg(test)]
mod tests;
