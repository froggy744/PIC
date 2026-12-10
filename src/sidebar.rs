use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

use crate::db::{Album, Folder, SidebarCounts};

mod section_heights;
pub(crate) use section_heights::SectionHeights;
pub(crate) use section_heights::SectionsOpen;
use section_heights::{Divider, PaneSpace};

thread_local! {
    static FOLDER_MENU_CSS_INSTALLED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarFilter {
    Library,
    All,
    Favorites,
    Ratings,
    Rating(u8),
    RecentlyAdded,
    History,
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
const SECTION_PANED_KEY: &str = "picasa-sidebar-section-paned";
const FOLDER_SECTION_KEY: &str = "picasa-sidebar-folder-section";
const SHARE_SECTION_KEY: &str = "picasa-sidebar-share-section";
const FILTER_SYNCING_KEY: &str = "picasa-sidebar-filter-syncing";
const FILTER_COUNT_LABEL_KEY: &str = "picasa-sidebar-filter-count-label";
const FOLDER_REFRESH_KEY: &str = "picasa-sidebar-folder-refresh";
const REFRESH_GATE_KEY: &str = "picasa-sidebar-refresh-gate";
const ALBUM_PANE_ANIMATION_MS: u32 = 250;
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
    connect_filter_list(&library_list, on_filter.clone(), filter_syncing.clone());
    let library_revealer = gtk::Revealer::new();
    library_revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    library_revealer.set_reveal_child(true);
    library_revealer.set_child(Some(&library_list));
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
    connect_filter_list(&album_list, on_filter.clone(), filter_syncing.clone());

    let album_scroll = gtk::ScrolledWindow::new();
    album_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    album_scroll.set_hexpand(true);
    album_scroll.set_vexpand(true);
    // This caps only the initial/natural request. GtkPaned may allocate more
    // when the user drags its native handle, while a short album list still
    // opens at its natural height without a large empty block.
    album_scroll.set_propagate_natural_height(true);
    album_scroll.set_max_content_height(260);
    album_scroll.set_child(Some(&album_list));

    let album_revealer = gtk::Revealer::new();
    album_revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    album_revealer.set_reveal_child(true);
    album_revealer.set_hexpand(true);
    album_revealer.set_vexpand(true);
    album_revealer.set_child(Some(&album_scroll));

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
    connect_filter_list(&folder_list, on_filter.clone(), filter_syncing.clone());

    let folder_scroll = gtk::ScrolledWindow::new();
    folder_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    folder_scroll.set_hexpand(true);
    folder_scroll.set_vexpand(true);
    folder_scroll.set_min_content_height(FOLDER_MIN_ROWS_HEIGHT);
    folder_scroll.set_child(Some(&folder_list));

    let folder_revealer = gtk::Revealer::new();
    folder_revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    folder_revealer.set_reveal_child(true);
    folder_revealer.set_hexpand(true);
    folder_revealer.set_vexpand(true);
    folder_revealer.set_child(Some(&folder_scroll));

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
    connect_filter_list(&share_list, on_filter.clone(), filter_syncing.clone());
    let share_scroll = gtk::ScrolledWindow::new();
    share_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    share_scroll.set_hexpand(true);
    share_scroll.set_vexpand(true);
    share_scroll.set_child(Some(&share_list));
    let share_revealer = gtk::Revealer::new();
    share_revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    share_revealer.set_reveal_child(true);
    share_revealer.set_hexpand(true);
    share_revealer.set_vexpand(true);
    share_revealer.set_child(Some(&share_scroll));
    let shares_expanded = Rc::new(Cell::new(true));
    let set_shares_expanded: Rc<dyn Fn(bool)> = {
        let revealer = share_revealer.clone();
        let indicator = share_indicator.clone();
        let expanded = shares_expanded.clone();
        let sidebar = outer.downgrade();
        Rc::new(move |now| {
            expanded.set(now);
            revealer.set_reveal_child(now);
            // Collapsed Shared shows its heading only; expanded, it returns
            // to its saved height. Folders takes the difference.
            if let Some(sidebar) = sidebar.upgrade() {
                schedule_section_heights(&sidebar);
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
    // Right-click the Shared heading: Reveal All.
    {
        let set_expanded = set_shares_expanded.clone();
        attach_section_context_menu(&share_heading, Rc::new(move || set_expanded(true)));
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
    root.append(&album_heading);
    root.append(&section_paned);

    // Section heights (#296): Albums and Shared keep the height the user
    // dragged them to and Folders takes the rest. Only the end of a divider
    // drag saves a height (`install_divider_recorder`); the positions GTK
    // reaches by itself during restore, resize or animation never do.
    let folder_pane_animating = Rc::new(Cell::new(false));
    let folder_pane_animation_generation = Rc::new(Cell::new(0_u64));
    folder_revealer.set_transition_duration(ALBUM_PANE_ANIMATION_MS);
    let album_pane_animating = Rc::new(Cell::new(false));
    let album_pane_animation_generation = Rc::new(Cell::new(0_u64));

    // Keep GtkPaned as the only resize mechanism. For section collapse/expand,
    // animate the native pane position over the same duration as GtkRevealer,
    // keeping the Albums heading visible while its rows collapse.
    album_revealer.set_transition_duration(ALBUM_PANE_ANIMATION_MS);

    let set_albums_expanded: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let paned = section_paned.clone();
        let revealer = album_revealer.clone();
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
                    revealer.set_reveal_child(false);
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
                    from,
                    target,
                    animation_generation.clone(),
                    generation,
                    animating.clone(),
                    Some(after_section_animation(&sidebar)),
                );
            } else {
                let from = paned.position().max(0);
                revealer.set_reveal_child(false);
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
    // branches, so the section is the whole scope. Reveal All is a height
    // choice: the pane grows to fit every album row and stays that tall.
    {
        let set_expanded = set_albums_expanded.clone();
        let album_list_for_reveal = album_list.clone();
        let sidebar_for_reveal = outer.downgrade();
        attach_section_context_menu(
            &album_heading,
            Rc::new({
                let set_expanded = set_expanded.clone();
                move || {
                    // Measure the full album list (works while detached), aim
                    // the pane there, then let the expand animation target it.
                    let desired = list_natural_height_for_rows(&album_list_for_reveal, usize::MAX);
                    if let (true, Some(sidebar)) = (desired > 0, sidebar_for_reveal.upgrade()) {
                        choose_section_height(&sidebar, Divider::Albums, desired);
                    }
                    set_expanded(true);
                }
            }),
        );
    }

    let set_folders_expanded: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let paned = folder_share_paned.clone();
        let revealer = folder_revealer.clone();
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
                    revealer.set_reveal_child(false);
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
                    from,
                    target,
                    animation_generation.clone(),
                    generation,
                    animating.clone(),
                    Some(after_section_animation(&sidebar)),
                );
            } else {
                let from = paned.position().max(0);
                revealer.set_reveal_child(false);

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
                });

                animate_sidebar_pane_position(
                    &paned,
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
                {
                    let mut state = state_for_reveal_action.borrow_mut();
                    let folders = unsafe {
                        list_for_reveal_action
                            .data::<Vec<Folder>>("picasa-folder-cache")
                            .map(|data| data.as_ref().clone())
                            .unwrap_or_default()
                    };
                    for id in folder_ids_with_children(&folders) {
                        state.expanded_folders.insert(id);
                    }
                }
                rebuild_folder_list_from_rows(&list_for_reveal_action, &state_for_reveal_action);
                // Folders already has all the space Albums and Shared do
                // not keep, so Reveal All opens branches without moving a
                // divider.
                if let Some(sidebar) = sidebar_for_reveal.upgrade() {
                    set_expanded(true);
                    schedule_folder_expansion(&sidebar, None);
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

/// Set the widget that receives focus when Tab leaves the sidebar.
/// The resolver is called on each Tab so Folder mode can target `folder_root`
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

fn handle_keyboard_navigation(
    scrolled: &gtk::ScrolledWindow,
    key: gtk::gdk::Key,
    modifiers: gtk::gdk::ModifierType,
) -> glib::Propagation {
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

            if key == gtk::gdk::Key::Right {
                if has_children && !expanded {
                    state.borrow_mut().expanded_folders.insert(folder.id);
                    rebuild_folder_list_from_rows(&list, &state);
                    set_active_filter(scrolled, SidebarFilter::Folder(folder.id));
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
                state.borrow_mut().expanded_folders.remove(&folder.id);
                rebuild_folder_list_from_rows(&list, &state);
                set_active_filter(scrolled, SidebarFilter::Folder(folder.id));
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

fn folder_rows(list: &gtk::ListBox) -> Vec<gtk::ListBoxRow> {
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

fn focused_navigation_row(scrolled: &gtk::ScrolledWindow) -> Option<gtk::ListBoxRow> {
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
    let list = stored_widget::<gtk::ListBox>(scrolled, FOLDER_LIST_KEY)?;
    if let Some(row) = focused_navigation_row(scrolled) {
        if folder_rows(&list).iter().any(|candidate| candidate == &row) {
            return Some((list, row));
        }
    }
    Some((list.clone(), list.selected_row()?))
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

fn focus_row(list: &gtk::ListBox, row: &gtk::ListBoxRow) -> bool {
    remember_row(list, row);
    row.grab_focus()
}

fn remember_row(list: &gtk::ListBox, row: &gtk::ListBoxRow) {
    unsafe {
        list.set_data(LAST_FOCUSED_ROW_KEY, row.downgrade());
    }
}

/// Tab or Shift+Tab in the grid: back to the sidebar on the destination
/// being browsed, without reloading it, leaving the grid's selection and
/// scroll as they are. With no section to land in, the grid keeps focus.
fn return_to_sidebar(
    sidebar: &gtk::ScrolledWindow,
    key: gtk::gdk::Key,
    modifiers: gtk::gdk::ModifierType,
) -> glib::Propagation {
    if tab_key(key, modifiers).is_none() {
        return glib::Propagation::Proceed;
    }
    let sections = navigation_sections(sidebar);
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

pub fn refresh(
    scrolled: &gtk::ScrolledWindow,
    folders: &[Folder],
    albums: &[Album],
    counts: SidebarCounts,
    on_create_album: Rc<dyn Fn()>,
    on_import_folder: Rc<dyn Fn()>,
    on_delete_album: Rc<dyn Fn(i64)>,
    on_unavailable: Rc<dyn Fn()>,
) {
    // The callback parameters stay in the signature for full compatibility
    // with the existing window submodules. Heading + buttons were wired once
    // in build(), so refresh only replaces dynamic rows.
    let _ = (&on_create_album, &on_import_folder);

    let Some(state) = sidebar_state(scrolled) else {
        return;
    };
    let Some(library_list) = stored_widget::<gtk::ListBox>(scrolled, LIBRARY_LIST_KEY) else {
        return;
    };
    let Some(album_list) = stored_widget::<gtk::ListBox>(scrolled, ALBUM_LIST_KEY) else {
        return;
    };
    let Some(folder_list) = stored_widget::<gtk::ListBox>(scrolled, FOLDER_LIST_KEY) else {
        return;
    };
    let folder_scroll_value = folder_scroll_value(scrolled);

    clear_list(&library_list);
    populate_library(
        &library_list,
        counts,
        &on_unavailable,
        &stored_history_clear_callback(scrolled),
        scrolled,
    );

    clear_list(&album_list);
    populate_albums(&album_list, albums, &on_delete_album);

    clear_list(&folder_list);
    populate_folders(&folder_list, folders, &state, &on_unavailable);
    refresh_network_shares(scrolled, folders, &state, &on_unavailable);
    apply_visibility(scrolled, sidebar_visibility(scrolled));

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

    if let Some(filter) = current_filter(scrolled) {
        set_active_filter(scrolled, filter);
    }
    restore_folder_scroll(scrolled, folder_scroll_value);
    let scrolled_for_location = scrolled.clone();
    glib::idle_add_local_once(move || apply_scroll_location(&scrolled_for_location));
}

pub fn refresh_library_counts(
    scrolled: &gtk::ScrolledWindow,
    counts: SidebarCounts,
    on_unavailable: &Rc<dyn Fn()>,
) {
    let Some(library_list) = stored_widget::<gtk::ListBox>(scrolled, LIBRARY_LIST_KEY) else {
        return;
    };

    clear_list(&library_list);
    populate_library(
        &library_list,
        counts,
        on_unavailable,
        &stored_history_clear_callback(scrolled),
        scrolled,
    );
    apply_library_visibility(scrolled, sidebar_visibility(scrolled));

    if let Some(filter) = current_filter(scrolled) {
        set_active_filter(scrolled, filter);
    }
}

/// Update library counters without replacing sidebar rows. Scan
/// progress calls this frequently, so preserving row identity avoids repeated
/// layout, selection changes, and signal reconnection on the GTK thread.
pub fn update_library_counts(scrolled: &gtk::ScrolledWindow, counts: SidebarCounts) {
    let Some(list) = stored_widget::<gtk::ListBox>(scrolled, LIBRARY_LIST_KEY) else {
        return;
    };
    for (filter, count) in [
        (SidebarFilter::All, counts.photos),
        (SidebarFilter::Favorites, counts.favorites),
        (SidebarFilter::RecentlyAdded, counts.recently_added),
        (SidebarFilter::Ratings, counts.ratings.iter().sum()),
        (SidebarFilter::History, counts.history),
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
pub fn refresh_album_rows(
    scrolled: &gtk::ScrolledWindow,
    albums: &[Album],
    on_delete_album: &Rc<dyn Fn(i64)>,
) {
    let Some(album_list) = stored_widget::<gtk::ListBox>(scrolled, ALBUM_LIST_KEY) else {
        return;
    };
    let scroll = scrolled.vadjustment();
    let scroll_value = scroll.value();
    clear_list(&album_list);
    populate_albums(&album_list, albums, on_delete_album);
    if let Some(filter) = current_filter(scrolled) {
        set_active_filter(scrolled, filter);
    }
    glib::idle_add_local_once(move || {
        let upper = (scroll.upper() - scroll.page_size()).max(scroll.lower());
        scroll.set_value(scroll_value.clamp(scroll.lower(), upper));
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
    let folder_scroll_value = folder_scroll_value(scrolled);
    clear_list(&folder_list);
    populate_folders(&folder_list, folders, &state, on_unavailable);
    refresh_network_shares(scrolled, folders, &state, on_unavailable);
    restore_folder_scroll(scrolled, folder_scroll_value);
}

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

fn apply_scroll_location(scrolled: &gtk::ScrolledWindow) {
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
        | SidebarFilter::History => {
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

fn folder_scroll_value(scrolled: &gtk::ScrolledWindow) -> Option<f64> {
    stored_widget::<gtk::ScrolledWindow>(scrolled, FOLDER_SCROLL_KEY)
        .map(|folder_scroll| folder_scroll.vadjustment().value())
}

fn restore_folder_scroll(scrolled: &gtk::ScrolledWindow, value: Option<f64>) {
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

fn connect_filter_list(
    list: &gtk::ListBox,
    on_filter: Rc<dyn Fn(SidebarFilter)>,
    syncing: Rc<Cell<bool>>,
) {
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
        "Show all rated photos; double-click to expand or collapse ratings",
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
    let row_for_menu = row.clone();
    let right_click = gtk::GestureClick::new();
    right_click.set_button(3);
    right_click.connect_pressed(move |gesture, _, x, y| {
        let popover = gtk::Popover::new();
        popover.set_has_arrow(false);
        popover.add_css_class("sidebar-section-tooltip-menu");
        popover.set_parent(&row_for_menu);
        let clear = gtk::Button::with_label("Clear History");
        clear.add_css_class("flat");
        clear.add_css_class("destructive-action");
        clear.add_css_class("sidebar-section-tooltip-item");
        let popover_for_clear = popover.clone();
        let clear_history = on_clear_history.clone();
        clear.connect_clicked(move |_| {
            popover_for_clear.popdown();
            clear_history();
        });
        popover.set_child(Some(&clear));
        popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.popup();
        gesture.set_state(gtk::EventSequenceState::Claimed);
    });
    row.add_controller(right_click);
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

fn populate_folders(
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
fn refresh_network_shares(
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

/// The saved section heights of one sidebar, and who to tell when the user
/// chooses new ones (#296). Kept on the sidebar so a library switch can hand
/// it that library's saved heights.
#[derive(Default)]
struct SectionHeightsSlot {
    heights: Cell<SectionHeights>,
    on_change: RefCell<Option<Rc<dyn Fn(SectionHeights)>>>,
    scheduled: Cell<bool>,
    /// Divider position when the current drag began, per divider.
    drag_from: [Cell<Option<i32>>; 2],
    /// Who to tell when a section is expanded or collapsed.
    on_open_change: RefCell<Option<Rc<dyn Fn(SectionsOpen)>>>,
    /// Set while saved expand states are being shown, so they are not
    /// reported back as new choices.
    restoring: Cell<bool>,
    setters: Option<SectionSetters>,
}

/// The sections' own expand/collapse steps (the ones their headings use).
struct SectionSetters {
    library: Rc<dyn Fn(bool)>,
    albums: Rc<dyn Fn(bool)>,
    folders: Rc<dyn Fn(bool)>,
    shared: Rc<dyn Fn(bool)>,
}

fn section_heights_slot(sidebar: &gtk::ScrolledWindow) -> Option<Rc<SectionHeightsSlot>> {
    unsafe {
        sidebar
            .data::<Rc<SectionHeightsSlot>>(SECTION_HEIGHTS_KEY)
            .map(|slot| slot.as_ref().clone())
    }
}

/// Show `saved` (one library's chosen section heights). Called at startup and
/// after a library switch; it never reports a change.
pub(crate) fn set_section_heights(sidebar: &gtk::ScrolledWindow, saved: SectionHeights) {
    if let Some(slot) = section_heights_slot(sidebar) {
        slot.heights.set(saved);
    }
    schedule_section_heights(sidebar);
}

/// Call `on_change` with the new heights whenever the user chooses a section
/// height: a divider drag that moved it, or Albums Reveal All.
pub(crate) fn connect_section_heights_changed(
    sidebar: &gtk::ScrolledWindow,
    on_change: Rc<dyn Fn(SectionHeights)>,
) {
    if let Some(slot) = section_heights_slot(sidebar) {
        slot.on_change.replace(Some(on_change));
    }
}

/// Show one library's saved expand states through the sections' own
/// steps. Collapsing keeps each section's saved height for its return.
pub(crate) fn set_sections_open(sidebar: &gtk::ScrolledWindow, open: SectionsOpen) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    let Some(setters) = slot.setters.as_ref() else {
        return;
    };
    slot.restoring.set(true);
    (setters.library)(open.library);
    (setters.albums)(open.albums);
    (setters.folders)(open.folders);
    (setters.shared)(open.shared);
    slot.restoring.set(false);
}

/// Call `on_change` whenever the user expands or collapses a section.
pub(crate) fn connect_sections_open_changed(
    sidebar: &gtk::ScrolledWindow,
    on_change: Rc<dyn Fn(SectionsOpen)>,
) {
    if let Some(slot) = section_heights_slot(sidebar) {
        slot.on_open_change.replace(Some(on_change));
    }
}

fn sections_open_changed(sidebar: &gtk::ScrolledWindow) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    if slot.restoring.get() {
        return;
    }
    let Some(state) = sidebar_state(sidebar) else {
        return;
    };
    let shared = unsafe {
        sidebar
            .data::<Rc<Cell<bool>>>(SHARES_EXPANDED_KEY)
            .is_none_or(|expanded| expanded.as_ref().get())
    };
    let open = {
        let state = state.borrow();
        SectionsOpen {
            library: state.library_expanded,
            albums: state.albums_expanded,
            folders: state.folders_expanded,
            shared,
        }
    };
    let on_change = slot.on_open_change.borrow().clone();
    if let Some(on_change) = on_change {
        on_change(open);
    }
}

fn save_section_heights(sidebar: &gtk::ScrolledWindow, next: Option<SectionHeights>) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    if let Some(next) = next {
        slot.heights.set(next);
        let on_change = slot.on_change.borrow().clone();
        if let Some(on_change) = on_change {
            on_change(next);
        }
    }
    schedule_section_heights(sidebar);
}

fn choose_section_height(sidebar: &gtk::ScrolledWindow, divider: Divider, height: i32) {
    let next =
        section_heights_slot(sidebar).and_then(|slot| slot.heights.get().chosen(divider, height));
    save_section_heights(sidebar, next);
}

/// The divider positions that show the saved heights in the room GTK gives
/// the panes right now.
fn section_positions(sidebar: &gtk::ScrolledWindow) -> Option<section_heights::PanePositions> {
    let slot = section_heights_slot(sidebar)?;
    let state = sidebar_state(sidebar)?;
    let visibility = sidebar_visibility(sidebar);
    let albums_paned = stored_widget::<gtk::Paned>(sidebar, SECTION_PANED_KEY)?;
    let folder_share = stored_widget::<gtk::Paned>(sidebar, FOLDER_SHARE_PANED_KEY)?;
    let album_list = stored_widget::<gtk::ListBox>(sidebar, ALBUM_LIST_KEY)?;
    let share_list = stored_widget::<gtk::ListBox>(sidebar, SHARE_LIST_KEY)?;
    let shares_expanded = unsafe {
        sidebar
            .data::<Rc<Cell<bool>>>(SHARES_EXPANDED_KEY)
            .is_none_or(|expanded| expanded.as_ref().get())
    };
    let state = state.borrow();
    Some(slot.heights.get().positions(PaneSpace {
        albums_open: visibility.albums
            && state.albums_expanded
            && albums_paned.start_child().is_some(),
        folders_open: visibility.folders
            && state.folders_expanded
            && folder_share.start_child().is_some(),
        shared_visible: visibility.network_shares,
        shared_expanded: shares_expanded,
        albums_default: list_natural_height_for_rows(&album_list, STARTUP_VISIBLE_ALBUM_ROWS),
        shared_default: list_natural_height_for_rows(&share_list, STARTUP_VISIBLE_SHARE_ROWS),
        folder_share_max: folder_share.max_position(),
    }))
}

/// Coalesce layout passes into one per main-loop turn: GTK reports new
/// room from inside its allocation, where moving a divider is not allowed.
fn schedule_section_heights(sidebar: &gtk::ScrolledWindow) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    if slot.scheduled.replace(true) {
        return;
    }
    let sidebar = sidebar.downgrade();
    glib::idle_add_local_once(move || {
        if let Some(sidebar) = sidebar.upgrade() {
            if let Some(slot) = section_heights_slot(&sidebar) {
                slot.scheduled.set(false);
            }
            apply_section_heights(&sidebar);
        }
    });
}

/// Move each divider to the position that shows the saved heights, unless
/// the user is dragging it or a section animation owns it. Albums goes
/// first so GTK squeezes Folders, then Shared, then Albums.
fn apply_section_heights(sidebar: &gtk::ScrolledWindow) {
    let Some(positions) = section_positions(sidebar) else {
        return;
    };
    let animating = |key| unsafe {
        sidebar
            .data::<Rc<Cell<bool>>>(key)
            .is_some_and(|flag| flag.as_ref().get())
    };
    if let (Some(albums), Some(paned)) = (
        positions.albums,
        stored_widget::<gtk::Paned>(sidebar, SECTION_PANED_KEY),
    ) {
        let target = paned.min_position().saturating_add(albums);
        if paned.is_mapped()
            && !animating(ALBUM_PANE_ANIMATING_KEY)
            && !divider_dragging(&paned)
            && paned.position() != target
        {
            paned.set_position(target);
        }
    }
    if let (Some(target), Some(paned)) = (
        positions.folder_share,
        stored_widget::<gtk::Paned>(sidebar, FOLDER_SHARE_PANED_KEY),
    ) {
        if paned.is_mapped()
            && !animating(FOLDER_PANE_ANIMATING_KEY)
            && !divider_dragging(&paned)
            && paned.position() != target
        {
            paned.set_position(target);
        }
    }
}

/// The finish step of a section animation: show the saved heights in the
/// room the section left or took.
fn after_section_animation(sidebar: &glib::WeakRef<gtk::ScrolledWindow>) -> Rc<dyn Fn()> {
    let sidebar = sidebar.clone();
    Rc::new(move || {
        if let Some(sidebar) = sidebar.upgrade() {
            schedule_section_heights(&sidebar);
        }
    })
}

/// GtkPaned's own drag gestures: the handle drag, plus the press tracking
/// it shares with clicks inside the panes.
fn divider_gestures(paned: &gtk::Paned) -> Vec<gtk::GestureDrag> {
    let controllers = paned.observe_controllers();
    (0..controllers.n_items())
        .filter_map(|index| controllers.item(index))
        .filter_map(|item| item.downcast::<gtk::GestureDrag>().ok())
        .collect()
}

fn divider_dragging(paned: &gtk::Paned) -> bool {
    divider_gestures(paned)
        .iter()
        .any(|gesture| gesture.is_active())
}

/// Save a section height when a drag of `paned`'s divider ends somewhere
/// else than it began. A click inside a pane runs the same gesture but
/// leaves the divider where it was, so it saves nothing.
fn install_divider_recorder(sidebar: &gtk::ScrolledWindow, paned: &gtk::Paned, divider: Divider) {
    let index = match divider {
        Divider::Albums => 0,
        Divider::Shared => 1,
    };
    for gesture in divider_gestures(paned) {
        let weak_sidebar = sidebar.downgrade();
        let weak_paned = paned.downgrade();
        gesture.connect_drag_begin(move |_, _, _| {
            if let (Some(sidebar), Some(paned)) = (weak_sidebar.upgrade(), weak_paned.upgrade()) {
                if let Some(slot) = section_heights_slot(&sidebar) {
                    slot.drag_from[index].set(Some(paned.position()));
                }
            }
        });
        let weak_sidebar = sidebar.downgrade();
        let weak_paned = paned.downgrade();
        gesture.connect_drag_end(move |_, _, _| {
            let (Some(sidebar), Some(paned)) = (weak_sidebar.upgrade(), weak_paned.upgrade())
            else {
                return;
            };
            let Some(slot) = section_heights_slot(&sidebar) else {
                return;
            };
            let Some(from) = slot.drag_from[index].take() else {
                return;
            };
            let to = paned.position();
            let next = match divider {
                Divider::Albums => {
                    let min = paned.min_position();
                    slot.heights.get().dragged(
                        divider,
                        from - min,
                        to - min,
                        paned.max_position() - min,
                    )
                }
                Divider::Shared => {
                    slot.heights
                        .get()
                        .dragged(divider, from, to, paned.max_position())
                }
            };
            if std::env::var_os("PIC_SIDEBAR_TRACE").is_some() {
                eprintln!(
                    "[sidebar] divider {divider:?} drag {from} -> {to}; saved {:?}",
                    next
                );
            }
            save_section_heights(&sidebar, next);
        });
    }
    // The keyboard moves the divider too (F8 focuses it, the arrow keys move
    // it, Enter accepts, Escape cancels). Each step is a choice, saved after
    // GtkPaned's own handler; returning whether the divider has focus keeps
    // GTK's answer for the key.
    for signal in ["move-handle", "accept-position", "cancel-position"] {
        let weak_sidebar = sidebar.downgrade();
        paned.connect_local(signal, true, move |values| {
            let paned = values[0].get::<gtk::Paned>().ok()?;
            if let Some(sidebar) = weak_sidebar.upgrade() {
                let height = match divider {
                    Divider::Albums => paned.position() - paned.min_position(),
                    Divider::Shared => paned.max_position() - paned.position(),
                };
                choose_section_height(&sidebar, divider, height);
            }
            Some(paned.is_focus().to_value())
        });
    }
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
fn schedule_folder_expansion(sidebar: &gtk::ScrolledWindow, branch: Option<i64>) {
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
fn rebuild_folder_list_from_rows(list: &gtk::ListBox, state: &Rc<RefCell<SidebarState>>) {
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

fn sidebar_icon_slot(icon_name: &str) -> gtk::Box {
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

fn sidebar_leading_slot() -> gtk::Box {
    let slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    slot.add_css_class("sidebar-leading-slot");
    slot.set_size_request(SIDEBAR_DISCLOSURE_SLOT, SIDEBAR_ICON_SIZE);
    slot.set_valign(gtk::Align::Center);
    slot
}

fn sidebar_count_column(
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

fn append_filter(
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

fn append_album_filter(list: &gtk::ListBox, album: &Album, on_delete: &Rc<dyn Fn(i64)>) {
    let no_unavailable_action: Rc<dyn Fn()> = Rc::new(|| {});
    let row = append_filter(
        list,
        if album.is_smart() { smart_album_icon_name() } else { album_icon_name() },
        &album.name,
        None,
        Some(album.photo_count),
        SidebarFilter::Album(album.id),
        false,
        &no_unavailable_action,
    );
    if album.is_smart() {
        row.add_css_class("smart-album-row");
        row.set_tooltip_text(Some("Smart Album"));
    }
    // PIC's own albums (Library Hero) cannot be deleted, so have no menu.
    if album.is_system() {
        row.set_tooltip_text(Some("Photos chosen for the Library Hero on Home"));
        return;
    }
    let album_id = album.id;
    let smart = album.is_smart();
    let on_delete = on_delete.clone();
    let row_for_menu = row.clone();
    let right_click = gtk::GestureClick::new();
    right_click.set_button(3);
    right_click.connect_pressed(move |gesture, _, _, _| {
        let popover = gtk::Popover::new();
        popover.set_has_arrow(true);
        popover.set_parent(&row_for_menu);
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
        menu.append(&delete);
        popover.set_child(Some(&menu));
        popover.popup();
        gesture.set_state(gtk::EventSequenceState::Claimed);
    });
    row.add_controller(right_click);
}

fn set_folder_mode_toggle_presentation(button: &gtk::Button, mode: FolderDisplayMode) {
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

fn set_share_mode_toggle_presentation(button: &gtk::Button, tree_mode: bool) {
    if tree_mode {
        set_sidebar_action_icon(button, "folder-symbolic");
        button.set_tooltip_text(Some("Show imported shares only"));
    } else {
        set_sidebar_action_icon(button, "view-list-symbolic");
        button.set_tooltip_text(Some("Show network folder tree"));
    }
}

fn sidebar_pane_ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    // Smoothstep: zero velocity at both ends, so the pane does not visibly
    // snap when the Revealer starts or when the native handle disappears.
    t * t * (3.0 - 2.0 * t)
}

fn animate_sidebar_pane_position(
    paned: &gtk::Paned,
    from: i32,
    to: i32,
    generation: Rc<Cell<u64>>,
    expected_generation: u64,
    animating: Rc<Cell<bool>>,
    on_complete: Option<Rc<dyn Fn()>>,
) {
    // A pane that is not on screen (a collapsed section restored at
    // startup) has nothing to animate: go straight to the end.
    if from == to || !paned.is_mapped() {
        if generation.get() == expected_generation {
            paned.set_position(to);
            animating.set(false);
            if let Some(callback) = on_complete.as_ref() {
                callback();
            }
        }
        return;
    }

    let started = std::time::Instant::now();
    paned.add_tick_callback(move |paned, _| {
        if generation.get() != expected_generation {
            return glib::ControlFlow::Break;
        }

        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let progress = (elapsed_ms / f64::from(ALBUM_PANE_ANIMATION_MS)).clamp(0.0, 1.0);
        let eased = sidebar_pane_ease(progress);
        let position = f64::from(from) + f64::from(to - from) * eased;
        paned.set_position(position.round() as i32);

        if progress >= 1.0 {
            paned.set_position(to);
            animating.set(false);
            if let Some(callback) = on_complete.as_ref() {
                callback();
            }
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn collapsible_heading(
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

fn set_sidebar_action_icon(button: &gtk::Button, icon_name: &str) {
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
fn attach_section_context_menu(heading: &gtk::Box, on_reveal: Rc<dyn Fn()>) {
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

/// Folder ids that have at least one child, computed from the cached folder
/// list; these are the nested branches the Reveal All action acts on.
fn folder_ids_with_children(folders: &[Folder]) -> Vec<i64> {
    let mut parents: Vec<i64> = folders
        .iter()
        .filter_map(|folder| folder.parent_id)
        .collect();
    parents.sort_unstable();
    parents.dedup();
    parents
}

fn format_count(value: i64) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a GTK display; run under xvfb-run"]
    fn bundled_album_icon_is_available_as_symbolic() {
        gtk::init().unwrap();
        crate::register_bundled_icons();
        let display = gtk::gdk::Display::default().unwrap();
        let theme = gtk::IconTheme::for_display(&display);
        theme.add_resource_path("/picrs/icons");
        assert!(gio::resources_lookup_data(
            "/picrs/icons/scalable/actions/pic-emblem-photos-symbolic.svg",
            gio::ResourceLookupFlags::NONE
        )
        .is_ok());
        assert_eq!(album_icon_name(), "pic-emblem-photos-symbolic");
        let icon = theme.lookup_icon(
            album_icon_name(),
            &[],
            18,
            1,
            gtk::TextDirection::None,
            gtk::IconLookupFlags::empty(),
        );
        assert!(icon.is_symbolic());
        let file = icon.file().expect("album icon file");
        assert!(
            file.uri().starts_with("resource:///picrs/icons/"),
            "resolved icon: {}",
            file.uri()
        );
    }

    // Wall-clock sleeps do not guarantee that the compositor delivered a frame.
    // Wait for completed paints after the section animations, so assertions
    // examine allocated rows rather than pending size requests.
    fn settle_sidebar_layout(sidebar: &gtk::ScrolledWindow) {
        if !sidebar.is_mapped() {
            pump_sidebar_frames(20);
            return;
        }
        let clock = sidebar.frame_clock().unwrap();
        let painted = Rc::new(Cell::new(false));
        let settled_frames = Rc::new(Cell::new(0));
        let frames_for_paint = settled_frames.clone();
        let painted_for_signal = painted.clone();
        let signal = clock.connect_after_paint(move |_| {
            if frames_for_paint.get() >= 3 {
                painted_for_signal.set(true);
            }
        });
        let animating = unsafe {
            sidebar
                .data::<Rc<Cell<bool>>>(FOLDER_PANE_ANIMATING_KEY)
                .unwrap()
                .as_ref()
                .clone()
        };
        let folder_revealer = stored_widget::<gtk::Revealer>(sidebar, FOLDER_REVEALER_KEY).unwrap();
        let share_list = stored_widget::<gtk::ListBox>(sidebar, SHARE_LIST_KEY).unwrap();
        let share_revealer = share_list
            .ancestor(gtk::Revealer::static_type())
            .unwrap()
            .downcast::<gtk::Revealer>()
            .unwrap();
        let frames_for_tick = settled_frames.clone();
        sidebar.add_tick_callback(move |_, _| {
            let revealers_settled = [&folder_revealer, &share_revealer].iter().all(|revealer| {
                !revealer.is_mapped() || revealer.reveals_child() == revealer.is_child_revealed()
            });
            if animating.get() || !revealers_settled {
                frames_for_tick.set(0);
                return glib::ControlFlow::Continue;
            }
            frames_for_tick.set(frames_for_tick.get() + 1);
            if frames_for_tick.get() >= 3 {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let context = glib::MainContext::default();
        while !painted.get() && std::time::Instant::now() < deadline {
            while context.pending() && std::time::Instant::now() < deadline {
                context.iteration(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        clock.disconnect(signal);
        assert!(
            painted.get(),
            "GTK did not finish sidebar layout frames within five seconds (display={}, frames={})",
            gtk::gdk::Display::default().unwrap().type_().name(),
            settled_frames.get()
        );
    }

    fn pump_sidebar_frames(milliseconds: u64) {
        let until = std::time::Instant::now() + std::time::Duration::from_millis(milliseconds);
        let context = glib::MainContext::default();
        while std::time::Instant::now() < until {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn expansion_test_sidebar(with_shares: bool) -> gtk::ScrolledWindow {
        let folder = |id, parent_id, name: &str, path: &str| Folder {
            id,
            path: path.to_string(),
            name: name.to_string(),
            parent_id,
            imported_root: parent_id.is_none(),
            watched: false,
            photo_count: 1,
            subfolder_count: 0,
            available: true,
        };
        let mut folders = vec![folder(1, None, "A", "/A"), folder(100, None, "B", "/B")];
        for id in 2..=4 {
            folders.push(folder(
                id,
                Some(1),
                &format!("child{id}"),
                &format!("/A/{id}"),
            ));
        }
        for id in 101..=125 {
            folders.push(folder(
                id,
                Some(100),
                &format!("child{id}"),
                &format!("/B/{id}"),
            ));
        }
        if with_shares {
            for id in 200..=205 {
                folders.push(folder(
                    id,
                    None,
                    &format!("share{id}"),
                    &format!("smb://host/{id}"),
                ));
            }
        }
        let noop: Rc<dyn Fn()> = Rc::new(|| {});
        build(
            &folders,
            &[],
            SidebarCounts {
                photos: 30,
                favorites: 0,
                recently_added: 0,
                ratings: [0; 5],
                history: 0,
            },
            |_| {},
            noop.clone(),
            noop.clone(),
            noop.clone(),
            noop.clone(),
            Rc::new(|_| {}),
            noop.clone(),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
            Rc::new(|_, _| {}),
            Rc::new(|_, _| {}),
            FolderDisplayMode::Tree,
            Rc::new(|_| {}),
            SidebarVisibility::default(),
        )
    }

    fn double_click_folder(list: &gtk::ListBox, id: i64) {
        let row = row_for_filter(list, SidebarFilter::Folder(id)).unwrap();
        let controllers = row.observe_controllers();
        let gesture = (0..controllers.n_items())
            .filter_map(|i| controllers.item(i))
            .filter_map(|c| c.downcast::<gtk::GestureClick>().ok())
            .find(|g| g.button() == 1)
            .unwrap();
        gesture.emit_by_name::<()>("pressed", &[&2_i32, &0_f64, &0_f64]);
    }

    fn disclosure_click_folder(list: &gtk::ListBox, id: i64) {
        fn find_disclosure(widget: &gtk::Widget) -> Option<gtk::GestureClick> {
            let controllers = widget.observe_controllers();
            for index in 0..controllers.n_items() {
                if let Some(gesture) = controllers
                    .item(index)
                    .and_then(|c| c.downcast::<gtk::GestureClick>().ok())
                    .filter(|_| widget.width_request() == 12)
                {
                    return Some(gesture);
                }
            }
            let mut child = widget.first_child();
            while let Some(widget) = child {
                child = widget.next_sibling();
                if let Some(gesture) = find_disclosure(&widget) {
                    return Some(gesture);
                }
            }
            None
        }
        let row = row_for_filter(list, SidebarFilter::Folder(id)).unwrap();
        find_disclosure(row.upcast_ref())
            .unwrap()
            .emit_by_name::<()>("pressed", &[&1_i32, &0_f64, &0_f64]);
    }

    fn reveal_all_folders(sidebar: &gtk::ScrolledWindow) {
        let heading = stored_widget::<gtk::Box>(sidebar, FOLDER_HEADING_KEY).unwrap();
        let controllers = heading.observe_controllers();
        let right_click = (0..controllers.n_items())
            .filter_map(|i| controllers.item(i))
            .filter_map(|c| c.downcast::<gtk::GestureClick>().ok())
            .find(|g| g.button() == 3)
            .unwrap();
        right_click.emit_by_name::<()>("pressed", &[&1_i32, &0_f64, &0_f64]);
        let popover = heading
            .last_child()
            .unwrap()
            .downcast::<gtk::Popover>()
            .unwrap();
        let button = popover
            .child()
            .unwrap()
            .first_child()
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        button.emit_clicked();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn sidebar_rows_share_alignment_and_right_aligned_counts() {
        gtk::init().unwrap();
        let display = gtk::gdk::Display::default().unwrap();
        crate::css::install_foundation(&display);
        let theme = gtk::CssProvider::new();
        theme.load_from_string(include_str!("../themes/standard/theme.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &theme,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
        );
        let sidebar = expansion_test_sidebar(true);
        let albums = stored_widget::<gtk::ListBox>(&sidebar, ALBUM_LIST_KEY).unwrap();
        let on_delete: Rc<dyn Fn(i64)> = Rc::new(|_| {});
        append_album_filter(
            &albums,
            &Album {
                id: 1,
                name: "A longer album name".into(),
                created_at: 0,
                photo_count: 23,
                cover_frame: None,
                cover_photo_id: None,
                rules: None,
                system: None,
            },
            &on_delete,
        );
        let window = gtk::Window::new();
        window.set_default_size(340, 1000);
        window.set_child(Some(&sidebar));
        window.present();
        settle_sidebar_layout(&sidebar);
        let folders = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
        disclosure_click_folder(&folders, 1);
        settle_sidebar_layout(&sidebar);

        let shares = stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY).unwrap();
        let headings = [LIBRARY_HEADING_KEY, ALBUM_HEADING_KEY, FOLDER_HEADING_KEY]
            .map(|key| stored_widget::<gtk::Box>(&sidebar, key).unwrap().upcast())
            .into_iter()
            .chain(shares.first_child());
        for heading in headings {
            let label = heading.first_child().and_downcast::<gtk::Label>().unwrap();
            assert_eq!(
                label.compute_bounds(&sidebar).unwrap().x(),
                20.0,
                "{}",
                label.text()
            );
        }

        let mut count_right_edge = None;
        for (key, filter, nested) in [
            (LIBRARY_LIST_KEY, SidebarFilter::All, false),
            (ALBUM_LIST_KEY, SidebarFilter::Album(1), false),
            (SHARE_LIST_KEY, SidebarFilter::Folder(200), false),
            (FOLDER_LIST_KEY, SidebarFilter::Folder(1), false),
            (FOLDER_LIST_KEY, SidebarFilter::Folder(2), true),
        ] {
            let list = stored_widget::<gtk::ListBox>(&sidebar, key).unwrap();
            let row = row_for_filter(&list, filter).unwrap();
            let count = unsafe { row.data::<gtk::Label>(FILTER_COUNT_LABEL_KEY).unwrap() };
            let count = unsafe { count.as_ref() };
            let count_bounds = count.compute_bounds(&sidebar).unwrap();
            let right = count_bounds.x() + count_bounds.width();
            assert_eq!(count.xalign(), 1.0, "{filter:?}");
            assert_eq!(*count_right_edge.get_or_insert(right), right, "{filter:?}");

            let leading = row.child().unwrap().first_child().unwrap();
            let slot = if nested {
                leading.next_sibling().unwrap()
            } else {
                leading
            };
            let icon = slot.first_child().and_downcast::<gtk::Image>().unwrap();
            let title = slot.next_sibling().unwrap();
            let title = if title.is::<gtk::Box>() {
                title.first_child().unwrap()
            } else {
                title
            };
            let icon_bounds = icon.compute_bounds(&sidebar).unwrap();
            let title_bounds = title.compute_bounds(&sidebar).unwrap();
            let middle_y = |bounds: gtk::graphene::Rect| bounds.y() + bounds.height() / 2.0;
            assert_eq!(icon.pixel_size(), 16, "{filter:?}");
            assert!(
                (middle_y(icon_bounds) - middle_y(title_bounds)).abs() <= 1.0,
                "{filter:?}"
            );
            assert!(
                (middle_y(count_bounds) - middle_y(title_bounds)).abs() <= 1.0,
                "{filter:?}"
            );
            if nested {
                assert!(
                    icon_bounds.x() > 20.0 && title_bounds.x() > 44.0,
                    "{filter:?}"
                );
            } else {
                assert_eq!(icon_bounds.x(), 20.0, "{filter:?}");
                assert_eq!(title_bounds.x(), 44.0, "{filter:?}");
            }
        }
        window.close();
    }

    /// #296: a squeeze from a shorter window is shown but never saved; the
    /// saved heights come back when the room returns. Only a drag that ends
    /// somewhere else saves a height.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn section_heights_survive_a_squeeze_and_only_a_drag_saves() {
        gtk::init().unwrap();
        let sidebar = expansion_test_sidebar(true);
        let saved = Rc::new(RefCell::new(Vec::new()));
        {
            let saved = saved.clone();
            connect_section_heights_changed(
                &sidebar,
                Rc::new(move |heights| saved.borrow_mut().push(heights)),
            );
        }
        set_section_heights(&sidebar, SectionHeights::saved(Some(150), Some(120)));
        // The spacer takes room from the sidebar the way a shorter window does.
        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
        layout.append(&spacer);
        layout.append(&sidebar);
        let window = gtk::Window::new();
        window.set_default_size(340, 1000);
        window.set_child(Some(&layout));
        window.present();
        settle_sidebar_layout(&sidebar);

        let albums = stored_widget::<gtk::Paned>(&sidebar, SECTION_PANED_KEY).unwrap();
        let folder_share = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
        let folder_scroll =
            stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
        let shown = || {
            (
                albums.position() - albums.min_position(),
                folder_share.max_position() - folder_share.position(),
            )
        };
        assert_eq!(shown(), (150, 120), "saved heights at startup");
        let roomy_folders = folder_scroll.height();

        // Take all of Folders' spare room and 60 px more.
        spacer.set_size_request(-1, roomy_folders - FOLDER_MIN_ROWS_HEIGHT + 60);
        settle_sidebar_layout(&sidebar);
        let (squeezed_albums, squeezed_shared) = shown();
        assert!(
            folder_scroll.height() < roomy_folders,
            "Folders gives way first: {} -> {}",
            roomy_folders,
            folder_scroll.height()
        );
        assert!(
            folder_scroll.height() >= FOLDER_MIN_ROWS_HEIGHT,
            "Folders keeps its two-row minimum: {}",
            folder_scroll.height()
        );
        assert!(
            squeezed_shared < 120 && squeezed_shared >= 40 && squeezed_albums == 150,
            "Shared is squeezed before Albums: albums={squeezed_albums} shared={squeezed_shared}"
        );

        spacer.set_size_request(-1, 0);
        settle_sidebar_layout(&sidebar);
        assert_eq!(
            shown(),
            (150, 120),
            "the room came back, so did the heights"
        );
        assert_eq!(folder_scroll.height(), roomy_folders);
        assert!(saved.borrow().is_empty(), "nothing but a drag saves");

        // A press that does not move the divider saves nothing; one that
        // does saves the height it ended at.
        let gesture = divider_gestures(&albums).into_iter().next().unwrap();
        gesture.emit_by_name::<()>("drag-begin", &[&0.0_f64, &0.0_f64]);
        gesture.emit_by_name::<()>("drag-end", &[&0.0_f64, &0.0_f64]);
        assert!(saved.borrow().is_empty(), "a click is not a choice");
        gesture.emit_by_name::<()>("drag-begin", &[&0.0_f64, &0.0_f64]);
        albums.set_position(albums.min_position() + 200);
        gesture.emit_by_name::<()>("drag-end", &[&0.0_f64, &50.0_f64]);
        assert_eq!(
            saved.borrow().as_slice(),
            &[SectionHeights::saved(Some(200), Some(120))]
        );
        settle_sidebar_layout(&sidebar);
        assert_eq!(shown(), (200, 120), "the dragged height stays");

        window.close();
        settle_sidebar_layout(&sidebar);
    }

    /// Tab jumps between the sidebar and the grid; Shift+Tab steps through
    /// the shown sections, each on its remembered row. Focus moves never
    /// select (so never load), and with no section left the grid keeps focus.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn tab_jumps_to_the_grid_and_shift_tab_steps_through_sections() {
        gtk::init().unwrap();
        let sidebar = expansion_test_sidebar(true);
        let grid = gtk::Button::with_label("grid");
        {
            let target = grid.clone();
            set_keyboard_grid_target(
                &sidebar,
                Rc::new(move || target.clone().upcast()),
                &[grid.clone().upcast()],
            );
        }
        let layout = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        layout.append(&sidebar);
        layout.append(&grid);
        let window = gtk::Window::new();
        window.set_default_size(700, 1000);
        window.set_child(Some(&layout));
        window.present();
        settle_sidebar_layout(&sidebar);

        let library = stored_widget::<gtk::ListBox>(&sidebar, LIBRARY_LIST_KEY).unwrap();
        let folders = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
        let shares = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
        let none = gtk::gdk::ModifierType::empty();
        let shift = gtk::gdk::ModifierType::SHIFT_MASK;
        let focus = || focused_navigation_row(&sidebar);
        let selected = || {
            [&library, &folders, &shares]
                .iter()
                .filter_map(|list| list.selected_row())
                .collect::<Vec<_>>()
        };
        set_active_filter(&sidebar, SidebarFilter::Folder(1));
        let browsing = row_for_filter(&folders, SidebarFilter::Folder(1)).unwrap();
        grid.grab_focus();

        // Back from the grid lands on the destination being browsed.
        return_to_sidebar(&sidebar, gtk::gdk::Key::Tab, none);
        assert_eq!(focus(), Some(browsing.clone()));
        // Tab goes straight to the grid.
        handle_keyboard_navigation(&sidebar, gtk::gdk::Key::Tab, none);
        assert!(grid.has_focus(), "Tab jumps to the grid");
        return_to_sidebar(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
        assert_eq!(focus(), Some(browsing.clone()), "Shift+Tab returns too");

        // Shift+Tab: Folders -> Shared -> Library (wraps), focus only.
        handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
        assert!(focus().is_some_and(|row| row.parent() == Some(shares.clone().upcast())));
        handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
        assert!(focus().is_some_and(|row| row.parent() == Some(library.clone().upcast())));
        assert_eq!(
            selected(),
            vec![browsing.clone()],
            "focus moves load nothing"
        );

        // Down opens the next Library row; that section now remembers it.
        handle_keyboard_navigation(&sidebar, gtk::gdk::Key::Down, none);
        let library_row = focus().unwrap();
        // (The window clears other sections' selection when it navigates;
        // this sidebar's navigation callback does nothing.)
        assert_eq!(library.selected_row(), Some(library_row.clone()));
        // Folders remembers Folder 1, Library its own row.
        handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
        assert_eq!(focus(), Some(browsing.clone()));
        handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
        handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
        assert_eq!(focus(), Some(library_row.clone()));

        // A collapsed section is skipped: Library -> Folders -> Library.
        let share_heading = stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY)
            .unwrap()
            .first_child()
            .unwrap();
        share_heading
            .last_child()
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        settle_sidebar_layout(&sidebar);
        library_row.grab_focus();
        handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
        assert_eq!(focus(), Some(browsing.clone()));
        handle_keyboard_navigation(&sidebar, gtk::gdk::Key::ISO_Left_Tab, shift);
        assert_eq!(
            focus(),
            Some(library_row.clone()),
            "collapsed Shared is skipped"
        );

        // With every section hidden, the grid keeps focus.
        apply_visibility(
            &sidebar,
            SidebarVisibility {
                library: false,
                albums: false,
                folders: false,
                network_shares: false,
                ..SidebarVisibility::default()
            },
        );
        settle_sidebar_layout(&sidebar);
        grid.grab_focus();
        let propagation = return_to_sidebar(&sidebar, gtk::gdk::Key::Tab, none);
        assert_eq!(propagation, glib::Propagation::Stop);
        assert!(
            grid.has_focus(),
            "no section to land in: the grid keeps focus"
        );

        window.close();
        settle_sidebar_layout(&sidebar);
    }

    /// Collapsed sections come back collapsed at startup without being
    /// saved again, and expanding them returns their saved heights.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn collapsed_sections_restore_and_keep_their_heights() {
        gtk::init().unwrap();
        let sidebar = expansion_test_sidebar(true);
        set_section_heights(&sidebar, SectionHeights::saved(Some(100), Some(120)));
        // As at startup: shown before the change handler is connected.
        set_sections_open(
            &sidebar,
            SectionsOpen {
                library: false,
                albums: false,
                folders: true,
                shared: false,
            },
        );
        let reported = Rc::new(RefCell::new(Vec::new()));
        {
            let reported = reported.clone();
            connect_sections_open_changed(
                &sidebar,
                Rc::new(move |open| reported.borrow_mut().push(open)),
            );
        }
        let window = gtk::Window::new();
        window.set_default_size(340, 1000);
        window.set_child(Some(&sidebar));
        window.present();
        settle_sidebar_layout(&sidebar);

        let albums = stored_widget::<gtk::Paned>(&sidebar, SECTION_PANED_KEY).unwrap();
        let folder_share = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
        let library = stored_widget::<gtk::Revealer>(&sidebar, LIBRARY_REVEALER_KEY).unwrap();
        let share_list = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
        let shares = share_list
            .ancestor(gtk::Revealer::static_type())
            .unwrap()
            .downcast::<gtk::Revealer>()
            .unwrap();
        assert!(!library.reveals_child(), "Library restored collapsed");
        assert!(albums.start_child().is_none(), "Albums restored collapsed");
        assert!(!shares.reveals_child(), "Shared restored collapsed");
        assert!(
            folder_share.start_child().is_some(),
            "Folders restored open"
        );
        assert!(reported.borrow().is_empty(), "restoring saves nothing");

        stored_widget::<gtk::Button>(&sidebar, ALBUM_INDICATOR_KEY)
            .unwrap()
            .emit_clicked();
        // settle_sidebar_layout follows the Folders animation only.
        pump_sidebar_frames(u64::from(ALBUM_PANE_ANIMATION_MS) + 150);
        settle_sidebar_layout(&sidebar);
        assert_eq!(
            albums.position() - albums.min_position(),
            100,
            "Albums returns to its saved height"
        );
        let share_heading = stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY)
            .unwrap()
            .first_child()
            .unwrap();
        share_heading
            .last_child()
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        settle_sidebar_layout(&sidebar);
        assert_eq!(
            folder_share.max_position() - folder_share.position(),
            120,
            "Shared returns to its saved height"
        );
        assert_eq!(
            reported.borrow().last(),
            Some(&SectionsOpen {
                library: false,
                albums: true,
                folders: true,
                shared: true,
            }),
            "each expand is saved"
        );

        window.close();
        settle_sidebar_layout(&sidebar);
    }

    /// A divider moved with the keyboard (F8, arrow keys) is a choice too.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_keyboard_divider_move_is_saved() {
        gtk::init().unwrap();
        let sidebar = expansion_test_sidebar(true);
        set_section_heights(&sidebar, SectionHeights::saved(Some(100), Some(120)));
        let saved = Rc::new(RefCell::new(Vec::new()));
        {
            let saved = saved.clone();
            connect_section_heights_changed(
                &sidebar,
                Rc::new(move |heights| saved.borrow_mut().push(heights)),
            );
        }
        let window = gtk::Window::new();
        window.set_default_size(340, 1000);
        window.set_child(Some(&sidebar));
        window.present();
        settle_sidebar_layout(&sidebar);

        let albums = stored_widget::<gtk::Paned>(&sidebar, SECTION_PANED_KEY).unwrap();
        albums.set_focusable(true);
        albums.grab_focus();
        assert!(albums.is_focus(), "the divider takes keyboard focus");
        let handled = albums.emit_by_name::<bool>("move-handle", &[&gtk::ScrollType::StepDown]);
        assert!(handled, "GTK still answers for the key");
        let moved = albums.position() - albums.min_position();
        assert_ne!(moved, 100, "the arrow key moved the divider");
        assert_eq!(
            saved.borrow().last(),
            Some(&SectionHeights::saved(Some(moved), Some(120)))
        );
        settle_sidebar_layout(&sidebar);
        assert_eq!(
            albums.position() - albums.min_position(),
            moved,
            "the keyboard height stays"
        );

        window.close();
        settle_sidebar_layout(&sidebar);
    }

    /// #296: the two-row minimum only applies while the window is
    /// squeezed. Revealing Folders (its toggle, or a search reveal) gives
    /// it all the room Albums and Shared leave, never just two rows.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn revealing_folders_fills_the_remaining_room() {
        gtk::init().unwrap();
        let sidebar = expansion_test_sidebar(true);
        set_section_heights(&sidebar, SectionHeights::saved(Some(100), Some(120)));
        let window = gtk::Window::new();
        window.set_default_size(340, 1000);
        window.set_child(Some(&sidebar));
        window.present();
        settle_sidebar_layout(&sidebar);
        let paned = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
        let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
        let indicator = stored_widget::<gtk::Button>(&sidebar, FOLDER_INDICATOR_KEY).unwrap();
        let open_height = scroll.height();
        assert!(
            open_height > 3 * FOLDER_MIN_ROWS_HEIGHT,
            "Folders starts with the remaining room: {open_height}"
        );

        // Collapse, then reveal with the toggle.
        indicator.emit_clicked();
        settle_sidebar_layout(&sidebar);
        assert!(paned.start_child().is_none());
        indicator.emit_clicked();
        settle_sidebar_layout(&sidebar);
        assert_eq!(
            (paned.max_position() - paned.position(), scroll.height()),
            (120, open_height),
            "the toggle reveals Folders at the remaining room, not two rows"
        );

        // Collapse, then reveal through search.
        indicator.emit_clicked();
        settle_sidebar_layout(&sidebar);
        assert!(paned.start_child().is_none());
        set_active_filter(&sidebar, SidebarFilter::Folder(125));
        scroll_to_folder(&sidebar, 125);
        settle_sidebar_layout(&sidebar);
        assert_eq!(
            (paned.max_position() - paned.position(), scroll.height()),
            (120, open_height),
            "a search reveal opens Folders at the remaining room, not two rows"
        );

        window.close();
        settle_sidebar_layout(&sidebar);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn folder_expansion_scrolls_without_moving_dividers() {
        gtk::init().unwrap();
        for with_shares in [false, true] {
            let sidebar = expansion_test_sidebar(with_shares);
            let window = gtk::Window::new();
            window.set_default_size(340, 1000);
            window.set_child(Some(&sidebar));
            window.present();
            settle_sidebar_layout(&sidebar);
            let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
            let paned = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
            let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
            let old_height = scroll.height();
            let old_position = paned.position();
            set_active_filter(&sidebar, SidebarFilter::Folder(1));
            double_click_folder(&list, 1);
            settle_sidebar_layout(&sidebar);
            // #296: Folders already has the space Albums and Shared leave,
            // so a branch scrolls instead of moving a divider.
            assert_eq!(
                (paned.position(), scroll.height()),
                (old_position, old_height),
                "a branch must not move the Shared divider: shares={with_shares} rows={}",
                folder_rows(&list).len()
            );
            assert_eq!(current_filter(&sidebar), Some(SidebarFilter::Folder(1)));
            assert!(scroll.vadjustment().upper() <= scroll.vadjustment().page_size() + 1.0,
                "a small expanded branch should fit without dragging: shares={with_shares} upper={} page={} height={} measured={:?} rowsum={}", scroll.vadjustment().upper(), scroll.vadjustment().page_size(), scroll.height(), list.measure(gtk::Orientation::Vertical, scroll.width()), list_natural_height_for_rows(&list, usize::MAX));
            double_click_folder(&list, 100);
            settle_sidebar_layout(&sidebar);
            let adjustment = scroll.vadjustment();
            assert!(
                adjustment.upper() > adjustment.page_size(),
                "large trees should scroll"
            );
            let parent = row_for_filter(&list, SidebarFilter::Folder(100)).unwrap();
            let child = row_for_filter(&list, SidebarFilter::Folder(101)).unwrap();
            let parent_bounds = parent.compute_bounds(&scroll).unwrap();
            let child_bounds = child.compute_bounds(&scroll).unwrap();
            assert!(
                parent_bounds.y() >= -1.0,
                "expanded parent must stay visible"
            );
            assert!(
                child_bounds.y() + child_bounds.height() <= scroll.height() as f32 + 1.0,
                "first revealed child must be brought into view"
            );
            let shares = stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY).unwrap();
            assert!(shares.height() > 0, "share heading remains reachable");
            if with_shares {
                let share_list = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
                let share_scroll = share_list
                    .ancestor(gtk::ScrolledWindow::static_type())
                    .unwrap()
                    .downcast::<gtk::ScrolledWindow>()
                    .unwrap();
                let first = share_list.first_child().unwrap();
                let (_, row_height, _, _) = first.measure(gtk::Orientation::Vertical, -1);
                assert!(
                    share_scroll.height() >= row_height * 3 - 1,
                    "populated Network Shares keeps a usable viewport"
                );
            }
            let expanded_height = scroll.height();
            let split = paned.position();
            disclosure_click_folder(&list, 100);
            settle_sidebar_layout(&sidebar);
            assert_eq!(paned.position(), split, "collapse must preserve the split");
            disclosure_click_folder(&list, 100);
            settle_sidebar_layout(&sidebar);
            assert_eq!(
                paned.position(),
                split,
                "the disclosure arrow scrolls too; it never moves a divider"
            );

            // A collapsed shares section should release its viewport to Folders.
            let share_heading = shares.first_child().unwrap();
            share_heading
                .last_child()
                .unwrap()
                .downcast::<gtk::Button>()
                .unwrap()
                .emit_clicked();
            settle_sidebar_layout(&sidebar);
            double_click_folder(&list, 100);
            double_click_folder(&list, 100);
            settle_sidebar_layout(&sidebar);
            assert!(
                scroll.height() > expanded_height,
                "collapsed shares release spare space"
            );
            let shares_bounds = share_heading.compute_bounds(&sidebar).unwrap();
            assert!(shares_bounds.y() + shares_bounds.height() <= sidebar.height() as f32 + 1.0);

            // Reveal All must reattach a collapsed pane and clamp its animation target.
            stored_widget::<gtk::Button>(&sidebar, FOLDER_INDICATOR_KEY)
                .unwrap()
                .emit_clicked();
            settle_sidebar_layout(&sidebar);
            assert!(paned.start_child().is_none());
            reveal_all_folders(&sidebar);
            settle_sidebar_layout(&sidebar);
            assert!(paned.start_child().is_some());
            assert_eq!(folder_rows(&list).len(), 30);
            assert!(scroll.height() > 70);
            assert!(paned.position() <= paned.max_position());

            apply_visibility(
                &sidebar,
                SidebarVisibility {
                    network_shares: false,
                    ..SidebarVisibility::default()
                },
            );
            settle_sidebar_layout(&sidebar);
            double_click_folder(&list, 100);
            double_click_folder(&list, 100);
            settle_sidebar_layout(&sidebar);
            assert!(!shares.is_visible());
            assert!(
                paned.position() >= paned.max_position() - 1,
                "hidden shares release all spare space"
            );

            // A rapid expand/collapse must cancel its pending growth and scroll request.
            double_click_folder(&list, 100);
            settle_sidebar_layout(&sidebar);
            paned.set_position(70);
            settle_sidebar_layout(&sidebar);
            double_click_folder(&list, 100);
            double_click_folder(&list, 100);
            settle_sidebar_layout(&sidebar);
            assert_eq!(paned.position(), 70);
            set_active_filter(&sidebar, SidebarFilter::All);
            set_scroll_location(&sidebar, Some(2));
            settle_sidebar_layout(&sidebar);
            assert!(row_for_filter(&list, SidebarFilter::Folder(2))
                .unwrap()
                .has_css_class("sidebar-scroll-location"));
            double_click_folder(&list, 100);
            settle_sidebar_layout(&sidebar);
            assert_eq!(current_filter(&sidebar), Some(SidebarFilter::All));
            assert!(
                row_for_filter(&list, SidebarFilter::Folder(2))
                    .unwrap()
                    .has_css_class("sidebar-scroll-location"),
                "tree expansion must preserve the passive location marker"
            );
            window.close();
            settle_sidebar_layout(&sidebar);
        }
        let sidebar = expansion_test_sidebar(false);
        let window = gtk::Window::new();
        window.set_default_size(340, 1000);
        window.set_child(Some(&sidebar));
        window.present();
        settle_sidebar_layout(&sidebar);
        // GTK can finish the revealer before the native pane animation (for
        // example with animations disabled). Exercise that timing deterministically.
        stored_widget::<gtk::Revealer>(&sidebar, FOLDER_REVEALER_KEY)
            .unwrap()
            .set_transition_duration(0);
        let indicator = stored_widget::<gtk::Button>(&sidebar, FOLDER_INDICATOR_KEY).unwrap();
        indicator.emit_clicked();
        pump_sidebar_frames(80);
        indicator.emit_clicked();
        let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
        double_click_folder(&list, 1);
        settle_sidebar_layout(&sidebar);
        let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
        assert!(
            scroll.height() > 100,
            "an interrupted section animation must still leave Folders the remaining room: height={}",
            scroll.height()
        );
        window.close();
        settle_sidebar_layout(&sidebar);

        let sidebar = expansion_test_sidebar(true);
        let window = gtk::Window::new();
        window.set_default_size(340, 520);
        window.set_child(Some(&sidebar));
        window.present();
        settle_sidebar_layout(&sidebar);
        let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
        double_click_folder(&list, 100);
        settle_sidebar_layout(&sidebar);
        let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
        let (_, row_height, _, _) = list
            .first_child()
            .unwrap()
            .measure(gtk::Orientation::Vertical, -1);
        assert!(scroll.height() >= row_height,
            "a short window must still leave a usable folder viewport: height={} row={row_height} window={}", scroll.height(), window.height());
        window.close();
        settle_sidebar_layout(&sidebar);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn search_folder_reveal_waits_for_layout_and_expands_collapsed_section() {
        gtk::init().unwrap();
        let sidebar = expansion_test_sidebar(true);
        let window = gtk::Window::new();
        window.set_default_size(340, 1000);
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let search = gtk::SearchEntry::new();
        layout.append(&search);
        layout.append(&sidebar);
        window.set_child(Some(&layout));
        window.present();
        settle_sidebar_layout(&sidebar);
        let indicator = stored_widget::<gtk::Button>(&sidebar, FOLDER_INDICATOR_KEY).unwrap();
        indicator.emit_clicked();
        settle_sidebar_layout(&sidebar);
        let paned = stored_widget::<gtk::Paned>(&sidebar, FOLDER_SHARE_PANED_KEY).unwrap();
        assert!(paned.start_child().is_none());

        gtk::prelude::RootExt::set_focus(&window, None::<&gtk::Widget>);
        // Search establishes the grid destination first, then reveals the sidebar row.
        set_active_filter(&sidebar, SidebarFilter::Folder(125));
        scroll_to_folder(&sidebar, 125);
        settle_sidebar_layout(&sidebar);
        let list = stored_widget::<gtk::ListBox>(&sidebar, FOLDER_LIST_KEY).unwrap();
        let row = row_for_filter(&list, SidebarFilter::Folder(125)).unwrap();
        let scroll = stored_widget::<gtk::ScrolledWindow>(&sidebar, FOLDER_SCROLL_KEY).unwrap();
        assert!(
            scroll.height() > 0,
            "search must reopen a usable folder pane"
        );
        assert_eq!(list.selected_row(), Some(row.clone()));
        let bounds = row.compute_bounds(&scroll).unwrap();
        assert!(
            bounds.y() >= -1.0 && bounds.y() + bounds.height() <= scroll.height() as f32 + 1.0,
            "search target must be visible after expansion settles: y={} height={} viewport={}",
            bounds.y(),
            bounds.height(),
            scroll.height()
        );
        assert_eq!(
            gtk::prelude::RootExt::focus(&window),
            Some(row.clone().upcast::<gtk::Widget>()),
            "search target must receive sidebar focus"
        );
        // Imported-only mode and a superseded search must still focus the latest destination.
        set_folder_display_mode(&sidebar, FolderDisplayMode::ImportedOnly);
        settle_sidebar_layout(&sidebar);
        set_active_filter(&sidebar, SidebarFilter::Folder(2));
        scroll_to_folder(&sidebar, 2);
        set_active_filter(&sidebar, SidebarFilter::Folder(125));
        scroll_to_folder(&sidebar, 125);
        settle_sidebar_layout(&sidebar);
        let latest = row_for_filter(&list, SidebarFilter::Folder(125)).unwrap();
        assert_eq!(list.selected_row(), Some(latest.clone()));
        assert_eq!(
            gtk::prelude::RootExt::focus(&window),
            Some(latest.clone().upcast::<gtk::Widget>())
        );
        assert_eq!(
            sidebar_state(&sidebar)
                .unwrap()
                .borrow()
                .folder_display_mode,
            FolderDisplayMode::Tree
        );
        let bounds = latest.compute_bounds(&scroll).unwrap();
        assert!(bounds.y() >= -1.0 && bounds.y() + bounds.height() <= scroll.height() as f32 + 1.0);
        // A queued destination must not interrupt a new query.
        scroll_to_folder(&sidebar, 2);
        search.grab_focus();
        search.set_text("new query");
        settle_sidebar_layout(&sidebar);
        let focus = gtk::prelude::RootExt::focus(&window).unwrap();
        assert!(focus == search.clone().upcast::<gtk::Widget>() || focus.is_ancestor(&search));
        assert_eq!(search.text(), "new query");
        assert_eq!(
            list.selected_row(),
            row_for_filter(&list, SidebarFilter::Folder(2))
        );
        window.close();
        settle_sidebar_layout(&sidebar);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn progressive_count_update_preserves_sidebar_rows() {
        gtk::init().unwrap();
        let no_args: Rc<dyn Fn()> = Rc::new(|| {});
        let list = gtk::ListBox::new();
        let sidebar = gtk::ScrolledWindow::new();
        unsafe {
            sidebar.set_data(LIBRARY_LIST_KEY, list.clone());
        }
        populate_library(
            &list,
            SidebarCounts {
                photos: 10,
                favorites: 2,
                recently_added: 10,
                ratings: [1, 2, 3, 4, 5],
                history: 0,
            },
            &no_args,
            &no_args,
            &sidebar,
        );
        let all_row = row_for_filter(&list, SidebarFilter::All).unwrap();

        update_library_counts(
            &sidebar,
            SidebarCounts {
                photos: 12_345,
                favorites: 7,
                recently_added: 100,
                ratings: [10, 20, 30, 40, 50],
                history: 0,
            },
        );

        let current_row = {
            let list = stored_widget::<gtk::ListBox>(&sidebar, LIBRARY_LIST_KEY).unwrap();
            row_for_filter(&list, SidebarFilter::All).unwrap()
        };
        assert_eq!(all_row, current_row);
        let count = unsafe {
            current_row
                .data::<gtk::Label>(FILTER_COUNT_LABEL_KEY)
                .unwrap()
        };
        assert_eq!(unsafe { count.as_ref() }.text(), "12,345");
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn rating_rows_are_independent_sidebar_destinations() {
        gtk::init().unwrap();
        let sidebar = gtk::ScrolledWindow::new();
        let main_list = section_list();
        let syncing = Rc::new(Cell::new(false));
        let selected = Rc::new(Cell::new(None));
        let selected_for_callback = selected.clone();
        let on_filter: Rc<dyn Fn(SidebarFilter)> =
            Rc::new(move |filter| selected_for_callback.set(Some(filter)));
        unsafe {
            sidebar.set_data(LIBRARY_LIST_KEY, main_list.clone());
            sidebar.set_data(FILTER_SYNCING_KEY, syncing.clone());
        }
        let noop: Rc<dyn Fn()> = Rc::new(|| {});
        populate_library(
            &main_list,
            SidebarCounts {
                photos: 15,
                favorites: 3,
                recently_added: 15,
                ratings: [1, 2, 3, 4, 5],
                history: 0,
            },
            &noop,
            &noop,
            &sidebar,
        );
        connect_filter_list(&main_list, on_filter, syncing);

        let header = row_for_filter(&main_list, SidebarFilter::Ratings).unwrap();
        assert_eq!(
            header,
            stored_widget::<gtk::ListBoxRow>(&sidebar, RATING_HEADER_KEY).unwrap()
        );
        let header_content = header.child().unwrap().downcast::<gtk::Box>().unwrap();
        let title_area =
            std::iter::successors(header_content.first_child(), |child| child.next_sibling())
                .find(|child| child.has_css_class("sidebar-icon-title"))
                .unwrap();
        let header_icon = title_area
            .first_child()
            .and_then(|slot| slot.first_child())
            .and_downcast::<gtk::Image>()
            .unwrap();
        assert_eq!(header_icon.icon_name().as_deref(), Some("starred-symbolic"));
        for rating in 1..=5_u8 {
            let row = row_for_filter(&main_list, SidebarFilter::Rating(rating)).unwrap();
            let count = unsafe { row.data::<gtk::Label>(FILTER_COUNT_LABEL_KEY).unwrap() };
            assert_eq!(unsafe { count.as_ref() }.text(), rating.to_string());
            assert!(!row.is_visible());
        }

        main_list.select_row(Some(&header));
        assert_eq!(selected.get(), Some(SidebarFilter::Ratings));
        assert!(!stored_rating_expanded(&sidebar).get());
        let header_gesture = title_area
            .observe_controllers()
            .iter::<glib::Object>()
            .filter_map(Result::ok)
            .find_map(|controller| controller.downcast::<gtk::GestureClick>().ok())
            .unwrap();
        header_gesture.emit_by_name::<()>("pressed", &[&2_i32, &0_f64, &0_f64]);
        assert!(stored_rating_expanded(&sidebar).get());
        assert!((1..=5_u8).all(|rating| rating_row(&main_list, rating).unwrap().is_visible()));

        let row_five = row_for_filter(&main_list, SidebarFilter::Rating(5)).unwrap();
        main_list.select_row(Some(&row_five));
        assert_eq!(selected.get(), Some(SidebarFilter::Rating(5)));
        set_active_filter(&sidebar, SidebarFilter::Rating(3));
        assert_eq!(
            main_list.selected_row(),
            row_for_filter(&main_list, SidebarFilter::Rating(3))
        );
        assert_eq!(current_filter(&sidebar), Some(SidebarFilter::Rating(3)));

        update_library_counts(
            &sidebar,
            SidebarCounts {
                photos: 15,
                favorites: 3,
                recently_added: 15,
                ratings: [10, 20, 30, 40, 50],
                history: 0,
            },
        );
        let count = unsafe { row_five.data::<gtk::Label>(FILTER_COUNT_LABEL_KEY).unwrap() };
        assert_eq!(unsafe { count.as_ref() }.text(), "50");
        let arrow = stored_widget::<gtk::Button>(&sidebar, RATING_INDICATOR_KEY).unwrap();
        arrow.emit_by_name::<()>("clicked", &[]);
        assert!(!stored_rating_expanded(&sidebar).get());
        assert_eq!(selected.get(), Some(SidebarFilter::Rating(5)));

        apply_visibility(
            &sidebar,
            SidebarVisibility {
                ratings: false,
                ..SidebarVisibility::default()
            },
        );
        assert!(!header.is_visible());
        arrow.emit_by_name::<()>("clicked", &[]);
        assert!(!row_five.is_visible());
        apply_visibility(&sidebar, SidebarVisibility::default());
        assert!(header.is_visible());
        assert!(row_five.is_visible());
    }

    #[test]
    fn sidebar_visibility_defaults_to_on_and_restores_saved_switches() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();

        assert_eq!(
            SidebarVisibility::from_connection(&connection),
            SidebarVisibility::default()
        );

        crate::db::set_setting(&connection, ALBUMS_VISIBLE_SETTING_KEY, "false").unwrap();
        crate::db::set_setting(&connection, FAVOURITES_VISIBLE_SETTING_KEY, "false").unwrap();
        crate::db::set_setting(&connection, RATINGS_VISIBLE_SETTING_KEY, "false").unwrap();
        crate::db::set_setting(&connection, HISTORY_VISIBLE_SETTING_KEY, "false").unwrap();
        let visibility = SidebarVisibility::from_connection(&connection);
        assert!(!visibility.albums);
        assert!(!visibility.favourites);
        assert!(!visibility.ratings);
        assert!(!visibility.history);
        assert!(visibility.library);
        assert!(visibility.folders);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn saved_network_shares_populate_at_startup_and_use_the_remaining_height() {
        gtk::init().unwrap();

        let folders = vec![
            Folder {
                id: 1,
                path: "smb://server/photos".to_string(),
                name: "photos".to_string(),
                parent_id: None,
                imported_root: true,
                watched: false,
                photo_count: 4,
                subfolder_count: 1,
                available: true,
            },
            Folder {
                id: 2,
                path: "smb://server/photos/album".to_string(),
                name: "album".to_string(),
                parent_id: Some(1),
                imported_root: false,
                watched: false,
                photo_count: 3,
                subfolder_count: 0,
                available: true,
            },
        ];
        let no_args: Rc<dyn Fn()> = Rc::new(|| {});
        let sidebar = build(
            &folders,
            &[],
            SidebarCounts {
                photos: 4,
                favorites: 0,
                recently_added: 0,
                ratings: [0; 5],
                history: 0,
            },
            |_| {},
            no_args.clone(),
            no_args.clone(),
            no_args.clone(),
            no_args.clone(),
            Rc::new(|_| {}),
            no_args.clone(),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
            Rc::new(|_, _| {}),
            Rc::new(|_, _| {}),
            FolderDisplayMode::Tree,
            Rc::new(|_| {}),
            SidebarVisibility::default(),
        );

        let share_list = stored_widget::<gtk::ListBox>(&sidebar, SHARE_LIST_KEY).unwrap();
        assert_eq!(
            share_list.observe_children().iter::<glib::Object>().count(),
            1,
            "a saved share should be the collapsed tree root"
        );
        assert!(unsafe {
            share_list
                .data::<Rc<dyn Fn(Folder)>>(FOLDER_REMOVE_KEY)
                .is_some()
        });

        let share_row = share_list
            .first_child()
            .and_then(|widget| widget.downcast::<gtk::ListBoxRow>().ok())
            .unwrap();
        let controllers = share_row.observe_controllers();
        let has_right_click = (0..controllers.n_items())
            .filter_map(|index| controllers.item(index))
            .filter_map(|controller| controller.downcast::<gtk::GestureClick>().ok())
            .any(|gesture| gesture.button() == 3);
        assert!(
            has_right_click,
            "saved shares should install the folder context menu"
        );

        let state = sidebar_state(&sidebar).unwrap();
        state.borrow_mut().expanded_folders.insert(1);
        let no_unavailable: Rc<dyn Fn()> = Rc::new(|| {});
        refresh_network_shares(&sidebar, &folders, &state, &no_unavailable);
        assert_eq!(
            share_list.observe_children().iter::<glib::Object>().count(),
            2,
            "expanding a share should reveal its indexed child folders"
        );
        let child_row = share_list
            .last_child()
            .and_then(|widget| widget.downcast::<gtk::ListBoxRow>().ok())
            .unwrap();
        assert!(unsafe {
            child_row
                .data::<SidebarFilter>("picasa-filter")
                .is_some_and(|filter| *filter.as_ref() == SidebarFilter::Folder(2))
        });
        let mode_toggle = stored_widget::<gtk::Button>(&sidebar, SHARE_MODE_TOGGLE_KEY).unwrap();
        mode_toggle.emit_clicked();
        assert_eq!(
            share_list.observe_children().iter::<glib::Object>().count(),
            1,
            "the share list mode should show imported roots only"
        );
        mode_toggle.emit_clicked();
        assert_eq!(
            share_list.observe_children().iter::<glib::Object>().count(),
            2,
            "the share tree mode should restore expanded child folders"
        );

        let share_scroll = share_list
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_then(|widget| widget.downcast::<gtk::ScrolledWindow>().ok())
            .unwrap();
        assert!(share_scroll.vexpands());
        assert_eq!(share_scroll.vscrollbar_policy(), gtk::PolicyType::Automatic);
        assert_eq!(share_scroll.max_content_height(), -1);

        let share_revealer = share_scroll
            .ancestor(gtk::Revealer::static_type())
            .and_then(|widget| widget.downcast::<gtk::Revealer>().ok())
            .unwrap();
        assert!(share_revealer.vexpands());

        apply_visibility(
            &sidebar,
            SidebarVisibility {
                library: false,
                albums: false,
                folders: false,
                network_shares: false,
                all_photos: false,
                favourites: true,
                ratings: false,
                recently_added: false,
                history: false,
            },
        );
        assert!(!stored_widget::<gtk::Box>(&sidebar, LIBRARY_HEADING_KEY)
            .unwrap()
            .is_visible());
        assert!(!stored_widget::<gtk::Box>(&sidebar, ALBUM_HEADING_KEY)
            .unwrap()
            .is_visible());
        assert!(!stored_widget::<gtk::Box>(&sidebar, FOLDER_SECTION_KEY)
            .unwrap()
            .is_visible());
        assert!(!stored_widget::<gtk::Box>(&sidebar, SHARE_SECTION_KEY)
            .unwrap()
            .is_visible());

        apply_visibility(
            &sidebar,
            SidebarVisibility {
                library: true,
                all_photos: false,
                favourites: true,
                recently_added: false,
                history: false,
                ..SidebarVisibility::default()
            },
        );
        let library_list = stored_widget::<gtk::ListBox>(&sidebar, LIBRARY_LIST_KEY).unwrap();
        assert!(!row_for_filter(&library_list, SidebarFilter::All)
            .unwrap()
            .is_visible());
        assert!(row_for_filter(&library_list, SidebarFilter::Favorites)
            .unwrap()
            .is_visible());
        assert!(!row_for_filter(&library_list, SidebarFilter::RecentlyAdded)
            .unwrap()
            .is_visible());
        assert!(!row_for_filter(&library_list, SidebarFilter::History)
            .unwrap()
            .is_visible());
    }
}
