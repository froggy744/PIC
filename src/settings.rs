use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk::glib::prelude::IsA;
use gtk4 as gtk;
use libadwaita as adw;
use libadwaita::prelude::*;
use rusqlite::Connection;

use crate::delete_setting::Place;
use crate::window::theme::UserColour;

mod database;
mod honeycomb;
pub(crate) mod library_manager;
mod library_manager_widgets;
pub(crate) mod mouse_over;
mod one_line;
mod shell;
mod shortcuts;
mod theme_designer;
mod theme_preview;
pub(crate) mod tooltips;
mod updates;
pub(crate) use honeycomb::{
    saved_roundness as honeycomb_roundness, saved_width as honeycomb_border_width,
};
#[cfg(test)]
pub(crate) use shortcuts::SHORTCUTS;
pub(crate) use updates::update_rows;
pub(crate) mod menus;

/// Explains the star behind the default option of a list.
const DEFAULT_MARK_HINT: &str = "* = default";

/* A single corner style across photo surfaces and UI chrome. The legacy
 * square-thumbnail preference is read only for migration, so existing
 * users keep their deliberate square look until choosing another style. */
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CornerStyle {
    Rounded,
    Balanced,
    Square,
}

impl From<crate::css::theme_discovery::ThemeCornerStyle> for CornerStyle {
    fn from(style: crate::css::theme_discovery::ThemeCornerStyle) -> Self {
        use crate::css::theme_discovery::ThemeCornerStyle;
        match style {
            ThemeCornerStyle::Rounded => Self::Rounded,
            ThemeCornerStyle::Balanced => Self::Balanced,
            ThemeCornerStyle::Square => Self::Square,
        }
    }
}

impl CornerStyle {
    /// In the order of [`Self::index`].
    const NAMES: [&'static str; 3] = ["Rounded", "Balanced *", "Square"];

    pub(crate) fn saved(connection: &Connection) -> Self {
        match crate::db::setting(connection, crate::db::CORNER_STYLE_SETTING_KEY)
            .ok()
            .flatten()
            .as_deref()
        {
            Some("rounded") => Self::Rounded,
            Some("balanced") => Self::Balanced,
            Some("square") => Self::Square,
            _ => {
                if saved_bool(connection, crate::db::THUMBNAIL_SQUARE_CORNERS_SETTING_KEY)
                    .unwrap_or(false)
                {
                    Self::Square
                } else {
                    Self::Balanced
                }
            }
        }
    }

    fn from_index(index: u32) -> Self {
        match index {
            0 => Self::Rounded,
            2 => Self::Square,
            _ => Self::Balanced,
        }
    }

    fn index(self) -> u32 {
        match self {
            Self::Rounded => 0,
            Self::Balanced => 1,
            Self::Square => 2,
        }
    }

    fn setting_value(self) -> &'static str {
        match self {
            Self::Rounded => "rounded",
            Self::Balanced => "balanced",
            Self::Square => "square",
        }
    }

    pub(crate) fn apply(self, widget: &impl IsA<gtk::Widget>) {
        for class in [
            "corner-style-rounded",
            "corner-style-balanced",
            "corner-style-square",
            "square-corners",
        ] {
            widget.remove_css_class(class);
        }
        let class = match self {
            Self::Rounded => "corner-style-rounded",
            Self::Balanced => "corner-style-balanced",
            Self::Square => "corner-style-square",
        };
        widget.add_css_class(class);
        // Keep the existing Photo Wall/Masonry square-corner rules working.
        if self == Self::Square {
            widget.add_css_class("square-corners");
        }
    }
}

#[derive(Default)]
struct CornerStylePickers {
    interface: RefCell<Option<gtk::glib::WeakRef<gtk::DropDown>>>,
    syncing: Cell<bool>,
}

impl CornerStylePickers {
    fn refresh(&self, _connection: &Connection, engine: &crate::window::theme::ThemeEngine) {
        self.syncing.set(true);
        if let Some(dropdown) = self
            .interface
            .borrow()
            .as_ref()
            .and_then(|item| item.upgrade())
        {
            // A theme with its own corner style decides; the saved default
            // returns when another theme is chosen.
            dropdown.set_selected(engine.effective_corner_style().index());
            let theme_controls_corners = engine.active_corner_style().is_some();
            dropdown.set_sensitive(!theme_controls_corners);
            dropdown.set_tooltip_text(
                Some(if theme_controls_corners {
                    "Corner style follows theme"
                } else {
                    DEFAULT_MARK_HINT
                }),
            );
        }
        self.syncing.set(false);
    }
}

/// Destructive library maintenance actions. The settings window only owns the
/// buttons and their confirmation dialogs; the behaviour lives in the main
/// window (build.rs) where the gallery, filter, and refresh context exist.
#[derive(Clone)]
pub struct LibraryMaintenance {
    pub clear_database: Rc<dyn Fn() -> std::result::Result<(), String>>,
    pub clear_all: Rc<dyn Fn() -> std::result::Result<(), String>>,
    /// Make every missing or too small thumbnail of the open library.
    pub make_thumbnails: Rc<dyn Fn()>,
    /// Show the open library's damaged photos in a window over this one.
    pub show_damaged_photos: Rc<dyn Fn(&adw::Window)>,
    /// Show the open library's missing photos, to tidy their old records.
    pub show_missing_photos: Rc<dyn Fn(&adw::Window)>,
}

#[derive(Clone)]
pub struct DatabaseManagement {
    pub switch_library: Rc<dyn Fn(&str) -> Result<(), String>>,
}

#[derive(Clone, Default)]
pub struct SettingsWindow {
    pub(crate) menu_controls: menus::MenuControls,
    window: Rc<RefCell<glib::WeakRef<adw::Window>>>,
    stack: Rc<RefCell<glib::WeakRef<gtk::Stack>>>,
    /// Rebuilds the Appearance section on the Themes page from a fresh scan
    /// of the themes folder, so themes dropped into the folder appear the next time
    /// the window is presented. Set when the page is first built.
    refresh_appearance: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    sidebar_mode_control: Rc<RefCell<glib::WeakRef<gtk::DropDown>>>,
    start_on_home: StartOnHomeControl,
}

/// The Interface page's "Start on Home" switch, kept so a reopened Settings
/// window shows the active library's value.
#[derive(Clone, Default)]
struct StartOnHomeControl {
    switch: Rc<RefCell<glib::WeakRef<gtk::Switch>>>,
}

impl SettingsWindow {
    /// Show the saved value on the cached Settings page.
    fn set_start_on_home(&self, pinned: bool) {
        if let Some(switch) = self.start_on_home.switch.borrow().upgrade() {
            switch.set_active(pinned);
        }
    }

    /// Drop cached pages after a catalog switch so every control is rebuilt
    /// from the newly selected library the next time Settings opens.
    pub fn reset(&self) {
        if let Some(window) = self.window.borrow().upgrade() {
            window.set_visible(false);
            window.set_content(None::<&gtk::Widget>);
        }
        self.window.borrow_mut().set(None::<&adw::Window>);
        self.stack.borrow_mut().set(None::<&gtk::Stack>);
        self.refresh_appearance.borrow_mut().take();
        self.sidebar_mode_control
            .borrow_mut()
            .set(None::<&gtk::DropDown>);
        self.start_on_home
            .switch
            .borrow_mut()
            .set(None::<&gtk::Switch>);
    }

    pub fn present(
        &self,
        parent: &adw::ApplicationWindow,
        connection: Rc<RefCell<Connection>>,
        formats_changed: Rc<dyn Fn()>,
        theme_changed: Rc<dyn Fn()>,
        thumbnail_changed: Rc<dyn Fn()>,
        zoom_animations_changed: Rc<dyn Fn()>,
        clear_saved_views: Rc<dyn Fn()>,
        sidebar_changed: Rc<dyn Fn()>,
        folder_watch_changed: Rc<dyn Fn()>,
        maintenance: LibraryMaintenance,
        database_management: DatabaseManagement,
        theme_engine: Rc<crate::window::theme::ThemeEngine>,
        initial_page: Option<&str>,
    ) {
        let started = std::time::Instant::now();
        if let Some(window) = self.window.borrow().upgrade() {
            theme_engine.effective_corner_style().apply(&window);
            if let (Some(page), Some(stack)) = (initial_page, self.stack.borrow().upgrade()) {
                stack.set_visible_child_name(page);
            }
            // The pages are built once and reused; rescan the theme folders
            // so newly dropped themes show up on the next open.
            if let Some(refresh) = self.refresh_appearance.borrow().as_ref() {
                refresh();
            }
            if let Some(style) = self.sidebar_mode_control.borrow().upgrade() {
                style.set_selected(sidebar_style_index(&connection.borrow()));
            }
            self.set_start_on_home(crate::db::start_on_home_enabled(&connection.borrow()));
            window.present();
            if settings_trace_enabled() {
                eprintln!(
                    "PIC_SETTINGS stage=present open=warm ms={:.1}",
                    started.elapsed().as_secs_f64() * 1000.0
                );
                trace_first_frame(&window, started, "warm");
            }
            return;
        }

        let window = adw::Window::new();
        window.add_css_class("settings-window");
        theme_engine.effective_corner_style().apply(&window);
        window.set_title(Some("Settings"));
        let saved_size = {
            let connection = connection.borrow();
            let read = |key| {
                crate::db::setting(&connection, key)
                    .ok()
                    .flatten()
                    .and_then(|value| value.parse::<i32>().ok())
            };
            read(shell::SIZE_WIDTH_SETTING_KEY).zip(read(shell::SIZE_HEIGHT_SETTING_KEY))
        };
        let (width, height) = shell::window_size(saved_size, parent.width(), parent.height());
        window.set_default_size(width, height);
        window.set_size_request(shell::MIN_SIZE.0, shell::MIN_SIZE.1);
        // Escape closes Settings. Bubble phase: a focused search field, an
        // inline rename, an open menu or a dialog uses Escape first.
        let escape = gtk::ShortcutController::new();
        escape.set_propagation_phase(gtk::PropagationPhase::Bubble);
        escape.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("Escape"),
            Some(gtk::CallbackAction::new(|widget, _| {
                if let Some(window) = widget.downcast_ref::<gtk::Window>() {
                    window.close();
                }
                glib::Propagation::Stop
            })),
        ));
        window.add_controller(escape);
        window.set_transient_for(Some(parent));
        window.set_destroy_with_parent(true);
        window.set_modal(false);
        // GTK keeps the default size at the window's current (unmaximised)
        // size, so saving it when the window hides or goes away is enough.
        let save_size = {
            let connection = connection.clone();
            move |window: &adw::Window| {
                let (width, height) = window.default_size();
                if width <= 0 || height <= 0 {
                    return;
                }
                if let Ok(connection) = connection.try_borrow() {
                    let _ = crate::db::set_setting(
                        &connection,
                        shell::SIZE_WIDTH_SETTING_KEY,
                        &width.to_string(),
                    );
                    let _ = crate::db::set_setting(
                        &connection,
                        shell::SIZE_HEIGHT_SETTING_KEY,
                        &height.to_string(),
                    );
                }
            }
        };
        {
            let save_size = save_size.clone();
            window.connect_unrealize(move |window| save_size(window));
        }
        // Hide instead of destroy: closing settings must never depend on
        // widget teardown order, and reopening reuses the built pages.
        window.connect_close_request(move |window| {
            crate::window::debug_log("SETTINGS: close requested -> hiding");
            save_size(window);
            window.set_visible(false);
            glib::Propagation::Stop
        });

        let stack = gtk::Stack::new();
        stack.set_hexpand(true);
        stack.set_vexpand(true);
        // GtkStack is homogeneous by default, which makes the widest/tallest
        // hidden page participate in the initial window and Paned allocation.
        // The Database page is wider than the rc7 pages, so that first
        // allocation was clipped until a manual resize triggered another one.
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);
        stack.set_transition_type(gtk::StackTransitionType::None);
        let corner_pickers = Rc::new(CornerStylePickers::default());

        stack.add_titled(
            &interface_page_with_corner_style(
                connection.clone(),
                Some((window.clone(), theme_engine.clone(), corner_pickers.clone())),
                theme_changed.clone(),
                thumbnail_changed.clone(),
                zoom_animations_changed,
                clear_saved_views,
                Some(self.start_on_home.clone()),
                Some(formats_changed.clone()),
            ),
            Some("interface"),
            "Interface",
        );

        stack.add_titled(
            &self.menu_controls.page(connection.clone()),
            Some("menus"),
            "Menus",
        );

        stack.add_titled(&shortcuts::page(), Some("shortcuts"), "Keyboard shortcuts");

        let (themes_page, refresh_appearance) =
            themes_page(theme_engine, connection.clone(), corner_pickers);
        self.refresh_appearance
            .borrow_mut()
            .replace(refresh_appearance);
        stack.add_titled(&themes_page, Some("themes"), "Themes");

        stack.add_titled(
            &sidebar_page(
                connection.clone(),
                sidebar_changed,
                self.sidebar_mode_control.clone(),
            ),
            Some("sidebar"),
            "Sidebar",
        );

        stack.add_titled(
            &albums_page(connection.clone(), theme_changed),
            Some("albums"),
            "Albums",
        );

        stack.add_titled(
            &folders_page(connection.clone(), folder_watch_changed),
            Some("folders"),
            "Folders",
        );

        stack.add_titled(
            &formats_page(connection.clone(), formats_changed.clone()),
            Some("formats"),
            "File formats",
        );

        stack.add_titled(
            &library_page(connection.clone(), formats_changed),
            Some("library"),
            "Stats",
        );

        let open_maintenance: Rc<dyn Fn()> = {
            let stack = stack.downgrade();
            Rc::new(move || {
                if let Some(stack) = stack.upgrade() {
                    stack.set_visible_child_name("maintenance");
                }
            })
        };
        stack.add_titled(
            &library_manager_widgets::page(
                &window,
                database_management,
                open_maintenance,
                connection.clone(),
            ),
            Some("database"),
            "Libraries",
        );
        stack.add_titled(
            &database::maintenance_page(&window, connection.clone(), maintenance),
            Some("maintenance"),
            "Maintenance",
        );
        stack.add_titled(&about_page(), Some("about"), "About");
        if let Some(page) = initial_page {
            stack.set_visible_child_name(page);
        }

        window.set_content(Some(&shell::build(&stack)));

        self.window.borrow_mut().set(Some(&window));
        self.stack.borrow_mut().set(Some(&stack));
        let built_ms = started.elapsed().as_secs_f64() * 1000.0;
        window.present();
        if settings_trace_enabled() {
            eprintln!(
                "PIC_SETTINGS stage=present open=cold build_ms={built_ms:.1} ms={:.1}",
                started.elapsed().as_secs_f64() * 1000.0
            );
            trace_first_frame(&window, started, "cold");
        }
    }
}

/// RAW + JPEG pair display: both files, or only one of each pair.
fn raw_jpeg_pair_picker(
    connection: Rc<RefCell<Connection>>,
    pairs_changed: Rc<dyn Fn()>,
) -> gtk::DropDown {
    let pair_mode = gtk::DropDown::from_strings(&["Show both *", "Prefer JPEG", "Prefer RAW"]);
    let selected = match crate::image_format::raw_jpeg_pair_mode(&connection.borrow()).key() {
        "jpeg" => 1,
        "raw" => 2,
        _ => 0,
    };
    pair_mode.set_selected(selected);
    pair_mode.set_valign(gtk::Align::Center);
    pair_mode.set_tooltip_text(Some(DEFAULT_MARK_HINT));
    {
        let connection = connection.clone();
        let formats_changed = pairs_changed;
        pair_mode.connect_selected_notify(move |dropdown| {
            let mode = match dropdown.selected() {
                1 => crate::image_format::RawJpegPairMode::PreferJpeg,
                2 => crate::image_format::RawJpegPairMode::PreferRaw,
                _ => crate::image_format::RawJpegPairMode::Both,
            };
            if let Err(error) =
                crate::image_format::set_raw_jpeg_pair_mode(&connection.borrow(), mode)
            {
                eprintln!("Could not save RAW + JPEG pair preference: {error}");
                return;
            }
            formats_changed();
        });
    }
    pair_mode
}

fn formats_page(
    connection: Rc<RefCell<Connection>>,
    formats_changed: Rc<dyn Fn()>,
) -> gtk::ScrolledWindow {
    let content = page_content(
        "File formats",
        "Choose which photo and video file types PIC shows.",
    );
    let standard = settings_list();
    let raw = settings_list();
    let videos = settings_list();
    // One switch for all videos, above a switch per type.
    let show_videos = gtk::Switch::new();
    show_videos.set_valign(gtk::Align::Center);
    show_videos.set_active(crate::clip::enabled(&connection.borrow()));
    {
        let connection = connection.clone();
        let formats_changed = formats_changed.clone();
        show_videos.connect_active_notify(move |toggle| {
            if let Err(error) =
                crate::clip::set_enabled(&connection.borrow(), toggle.is_active())
            {
                eprintln!("Could not save the Videos switch: {error}");
                return;
            }
            formats_changed();
        });
    }
    append_row(
        &videos,
        "Show videos",
        Some("Finds the videos in your folders and shows them among your photos. Off keeps their ratings and albums."),
        Some(show_videos.upcast_ref()),
    );
    for format in crate::image_format::all() {
        let list = match format.decoder {
            crate::image_format::DecoderKind::Raw => &raw,
            crate::image_format::DecoderKind::Video => &videos,
            _ => &standard,
        };
        let extensions = format
            .extensions
            .iter()
            .map(|extension| format!(".{extension}"))
            .collect::<Vec<_>>()
            .join(", ");
        let toggle = gtk::Switch::new();
        toggle.set_valign(gtk::Align::Center);
        toggle.set_active(
            crate::image_format::is_chosen(&connection.borrow(), format).unwrap_or(true),
        );
        if format.decoder == crate::image_format::DecoderKind::Video {
            show_videos
                .bind_property("active", &toggle, "sensitive")
                .sync_create()
                .build();
        }
        let connection = connection.clone();
        let formats_changed = formats_changed.clone();
        toggle.connect_active_notify(move |toggle| {
            if let Err(error) =
                crate::image_format::set_enabled(&connection.borrow(), format, toggle.is_active())
            {
                eprintln!("Could not save {} visibility: {error}", format.name);
                return;
            }
            if format.decoder == crate::image_format::DecoderKind::Video {
                if let Err(error) = crate::clip::follow_switches(&connection.borrow()) {
                    eprintln!("Could not apply {} visibility: {error}", format.name);
                }
            }
            formats_changed();
        });
        append_row(
            list,
            format.name,
            Some(&extensions),
            Some(toggle.upcast_ref()),
        );
    }
    for (title, list) in [
        ("Videos", &videos),
        ("Standard images", &standard),
        ("RAW formats", &raw),
    ] {
        let heading = gtk::Label::new(Some(title));
        heading.set_halign(gtk::Align::Start);
        heading.add_css_class("settings-section-title");
        content.append(&heading);
        content.append(list);
    }
    scroll_page(content)
}

/// The Sidebar style picker's position for the saved mode and rail width.
fn sidebar_style_index(connection: &Connection) -> u32 {
    if !saved_bool(connection, "compact-sidebar-enabled").unwrap_or(false) {
        0
    } else if crate::window::compact_sidebar_shows_titles(connection) {
        1
    } else {
        2
    }
}

fn sidebar_page(
    connection: Rc<RefCell<Connection>>,
    sidebar_changed: Rc<dyn Fn()>,
    sidebar_mode_control: Rc<RefCell<glib::WeakRef<gtk::DropDown>>>,
) -> gtk::ScrolledWindow {
    let content = page_content(
        "Sidebar",
        "Choose which sections and destinations are shown in the sidebar.",
    );
    let list = settings_list();
    // Standard, or the compact rail with titles or icons only (the rail's
    // width decides which; dragging it switches between the two too).
    let style =
        gtk::DropDown::from_strings(&["Standard *", "Compact with titles", "Compact icons only"]);
    style.set_valign(gtk::Align::Center);
    style.set_tooltip_text(Some(DEFAULT_MARK_HINT));
    sidebar_mode_control.borrow_mut().set(Some(&style));
    style.set_selected(sidebar_style_index(&connection.borrow()));
    {
        let connection = connection.clone();
        let sidebar_changed = sidebar_changed.clone();
        style.connect_selected_notify(move |style| {
            let chosen = style.selected();
            // Programmatic syncs on reopening change nothing.
            if chosen == sidebar_style_index(&connection.borrow()) {
                return;
            }
            let connection = connection.borrow();
            let saved = crate::db::set_setting(
                &connection,
                "compact-sidebar-enabled",
                if chosen == 0 { "false" } else { "true" },
            )
            .map_err(|error| error.to_string())
            .and_then(|()| match chosen {
                1 => crate::window::choose_compact_sidebar_titles(&connection, true),
                2 => crate::window::choose_compact_sidebar_titles(&connection, false),
                _ => Ok(()),
            });
            drop(connection);
            if let Err(error) = saved {
                eprintln!("Could not save the sidebar style: {error}");
                return;
            }
            sidebar_changed();
        });
    }
    append_row(
        &list,
        "Sidebar style",
        Some("Standard sidebar, or the compact rail with titles or icons only."),
        Some(style.upcast_ref()),
    );
    prepend_row_icon(&list, Some("sidebar-show-symbolic"));
    content.append(&list);
    // Each option shows the icon the sidebar itself uses for it.
    let sections = [
        (
            "folder-pictures-symbolic",
            "Library",
            "Show the Library section.",
            crate::sidebar::LIBRARY_VISIBLE_SETTING_KEY,
        ),
        (
            "view-grid-symbolic",
            "Albums",
            "Show albums and the Albums section.",
            crate::sidebar::ALBUMS_VISIBLE_SETTING_KEY,
        ),
        (
            "folder-symbolic",
            "Folders",
            "Show imported local folders.",
            crate::sidebar::FOLDERS_VISIBLE_SETTING_KEY,
        ),
        (
            crate::sidebar::SHARED_ICON_NAME,
            "Shared",
            "Show registered network shares.",
            crate::sidebar::NETWORK_SHARES_VISIBLE_SETTING_KEY,
        ),
    ];
    let library_items = [
        (
            "image-x-generic-symbolic",
            "All Photos",
            "Show All Photos in the Library section.",
            crate::sidebar::ALL_PHOTOS_VISIBLE_SETTING_KEY,
        ),
        (
            "x-office-calendar-symbolic",
            "Recent",
            "Show Recent in the Library section.",
            crate::sidebar::RECENTLY_ADDED_VISIBLE_SETTING_KEY,
        ),
        (
            "emote-love-symbolic",
            "Favourites",
            "Show Favourites in the Library section.",
            crate::sidebar::FAVOURITES_VISIBLE_SETTING_KEY,
        ),
        (
            "starred-symbolic",
            "Ratings",
            "Show Ratings in the Library section.",
            crate::sidebar::RATINGS_VISIBLE_SETTING_KEY,
        ),
        (
            "document-open-recent-symbolic",
            "History",
            "Show History in the Library section.",
            crate::sidebar::HISTORY_VISIBLE_SETTING_KEY,
        ),
        (
            crate::toolbar_action::icons::COLLAGE,
            "Collages",
            "Show Collages in the Library section once there is a collage.",
            crate::sidebar::COLLAGES_VISIBLE_SETTING_KEY,
        ),
        (
            crate::toolbar_action::icons::VIDEO,
            "Videos",
            "Show Videos in the Library section once there is a video.",
            crate::sidebar::VIDEOS_VISIBLE_SETTING_KEY,
        ),
    ];
    for (heading, rows) in [
        ("Sections", &sections[..]),
        ("In the Library section", &library_items[..]),
    ] {
        let title = gtk::Label::new(Some(heading));
        title.set_halign(gtk::Align::Start);
        title.add_css_class("settings-section-title");
        content.append(&title);
        let list = settings_list();
        for &(icon, title, subtitle, key) in rows {
            let toggle = gtk::Switch::new();
            toggle.set_valign(gtk::Align::Center);
            toggle.set_active(saved_bool(&connection.borrow(), key).unwrap_or(true));
            {
                let connection = connection.clone();
                let sidebar_changed = sidebar_changed.clone();
                toggle.connect_active_notify(move |toggle| {
                    if let Err(error) = crate::db::set_setting(
                        &connection.borrow(),
                        key,
                        &toggle.is_active().to_string(),
                    ) {
                        eprintln!("Could not save sidebar visibility for {key}: {error}");
                        return;
                    }
                    sidebar_changed();
                });
            }
            append_row(&list, title, Some(subtitle), Some(toggle.upcast_ref()));
            prepend_row_icon(&list, Some(icon));
        }
        content.append(&list);
    }
    scroll_page(content)
}

/// A switch for whether Delete may remove photos kept in `place`.
fn delete_row(
    list: &gtk::ListBox,
    connection: &Rc<RefCell<Connection>>,
    place: Place,
    title: &str,
    subtitle: &str,
) {
    let toggle = gtk::Switch::new();
    toggle.set_valign(gtk::Align::Center);
    toggle.set_active(place.delete_allowed(&connection.borrow()));
    let connection = connection.clone();
    toggle.connect_active_notify(move |toggle| {
        if let Err(error) = place.allow_delete(&connection.borrow(), toggle.is_active()) {
            eprintln!("Could not save the delete setting: {error}");
        }
    });
    append_row(list, title, Some(subtitle), Some(toggle.upcast_ref()));
}

fn folders_page(
    connection: Rc<RefCell<Connection>>,
    folder_watch_changed: Rc<dyn Fn()>,
) -> gtk::ScrolledWindow {
    let content = page_content(
        "Folders",
        "Manage registered folders and choose which folders are watched for changes.",
    );

    let options = settings_list();
    let automatic = gtk::Switch::new();
    automatic.set_valign(gtk::Align::Center);
    automatic.set_active(crate::db::folder_watching_enabled(&connection.borrow()));
    {
        let connection = connection.clone();
        let folder_watch_changed = folder_watch_changed.clone();
        automatic.connect_active_notify(move |toggle| {
            if let Err(error) =
                crate::db::set_folder_watching_enabled(&connection.borrow(), toggle.is_active())
            {
                eprintln!("Could not save automatic folder watching setting: {error}");
                return;
            }
            folder_watch_changed();
        });
    }
    append_row(
        &options,
        "Automatic folder watching",
        Some("Detect changes automatically in folders marked for watching."),
        Some(automatic.upcast_ref()),
    );
    delete_row(
        &options,
        &connection,
        Place::Computer,
        "Delete photos on this computer",
        "Deleted photos go to the system Trash.",
    );
    #[cfg(target_os = "linux")]
    delete_row(
        &options,
        &connection,
        Place::Network,
        "Delete photos on network drives (NFS/SMB)",
        "Network drives have no Trash: deleted photos are erased for good. PIC asks first.",
    );
    content.append(&options);

    let heading = gtk::Label::new(Some("Library folders"));
    heading.set_halign(gtk::Align::Start);
    heading.set_hexpand(true);
    heading.add_css_class("settings-section-title");
    content.append(&heading);

    let tree = settings_list();
    content.append(&tree);

    let folders = Rc::new(crate::db::folders(&connection.borrow()).unwrap_or_default());
    let expanded = Rc::new(RefCell::new(HashSet::<i64>::new()));

    rebuild_settings_folder_tree(
        &tree,
        folders.clone(),
        expanded.clone(),
        automatic.clone(),
        connection.clone(),
        folder_watch_changed,
    );

    let exclusions = gtk::Button::with_label("Manage Excluded folders…");
    exclusions.set_halign(gtk::Align::Start);
    exclusions.set_tooltip_text(Some("Manage excluded folders"));
    exclusions.connect_clicked(move |button| {
        let dialog = adw::Dialog::builder()
            .title("Excluded folders")
            .content_width(560)
            .content_height(420)
            .build();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        content.set_margin_start(16);
        content.set_margin_end(16);
        content.set_margin_top(12);
        content.set_margin_bottom(12);
        let explanation = gtk::Label::new(Some(
            "These folders and all their subfolders are ignored during future scans. Restore a folder to allow importing it again."
        ));
        explanation.set_xalign(0.0);
        explanation.set_wrap(true);
        content.append(&explanation);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_vexpand(true);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 8);
        match crate::db::excluded_folders(&connection.borrow()) {
            Ok(paths) if paths.is_empty() => {
                list.append(&gtk::Label::new(Some("No excluded folders")));
            }
            Ok(paths) => {
                for path in paths {
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    let label = gtk::Label::new(Some(&path));
                    label.set_hexpand(true);
                    label.set_xalign(0.0);
                    label.set_wrap(true);
                    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                    label.set_selectable(true);
                    row.append(&label);
                    let restore = gtk::Button::with_label("Restore");
                    let connection = connection.clone();
                    let list_for_restore = list.clone();
                    let row_for_restore = row.clone();
                    restore.connect_clicked(move |_| {
                        match crate::db::restore_excluded_folder(&connection.borrow(), &path) {
                            Ok(()) => list_for_restore.remove(&row_for_restore),
                            Err(error) => eprintln!("Could not restore excluded folder: {error}"),
                        }
                    });
                    row.append(&restore);
                    list.append(&row);
                }
            }
            Err(error) => {
                list.append(&gtk::Label::new(Some(&format!(
                    "Could not load excluded folders: {error}"
                ))));
            }
        }
        scroll.set_child(Some(&list));
        content.append(&scroll);
        let done = gtk::Button::with_label("Done");
        done.set_halign(gtk::Align::End);
        let dialog_for_done = dialog.downgrade();
        done.connect_clicked(move |_| {
            if let Some(dialog) = dialog_for_done.upgrade() {
                dialog.close();
            }
        });
        content.append(&done);
        dialog.set_child(Some(&content));
        dialog.present(Some(button));
    });
    content.append(&exclusions);

    scroll_page(content)
}

fn rebuild_settings_folder_tree(
    list: &gtk::ListBox,
    folders: Rc<Vec<crate::db::Folder>>,
    expanded: Rc<RefCell<HashSet<i64>>>,
    automatic: gtk::Switch,
    connection: Rc<RefCell<Connection>>,
    folder_watch_changed: Rc<dyn Fn()>,
) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }

    if folders.is_empty() {
        append_empty_state(list, "No library folders", true);
        return;
    }

    let by_id = folders
        .iter()
        .map(|folder| (folder.id, folder))
        .collect::<HashMap<_, _>>();
    let mut children = HashMap::<Option<i64>, Vec<i64>>::new();
    for folder in folders.iter() {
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

    let roots = children.get(&None).cloned().unwrap_or_default();
    for id in roots {
        append_settings_folder_branch(
            list,
            id,
            0,
            &by_id,
            &children,
            folders.clone(),
            expanded.clone(),
            automatic.clone(),
            connection.clone(),
            folder_watch_changed.clone(),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn append_settings_folder_branch(
    list: &gtk::ListBox,
    folder_id: i64,
    depth: usize,
    by_id: &HashMap<i64, &crate::db::Folder>,
    children: &HashMap<Option<i64>, Vec<i64>>,
    folders: Rc<Vec<crate::db::Folder>>,
    expanded: Rc<RefCell<HashSet<i64>>>,
    automatic: gtk::Switch,
    connection: Rc<RefCell<Connection>>,
    folder_watch_changed: Rc<dyn Fn()>,
) {
    let Some(folder) = by_id.get(&folder_id).copied() else {
        return;
    };
    let child_ids = children.get(&Some(folder_id)).cloned().unwrap_or_default();
    let has_children = !child_ids.is_empty();
    let is_expanded = expanded.borrow().contains(&folder_id);

    let row = gtk::ListBoxRow::new();
    row.set_activatable(false);

    let horizontal = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    horizontal.set_hexpand(true);
    horizontal.set_margin_top(8);
    horizontal.set_margin_bottom(8);
    horizontal.set_margin_start(12 + (depth as i32 * 18));
    horizontal.set_margin_end(12);

    let disclosure = if has_children {
        let button = gtk::Button::from_icon_name(if is_expanded {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        });
        button.add_css_class("flat");
        button.set_valign(gtk::Align::Center);
        button.set_tooltip_text(Some(if is_expanded {
            "Collapse folder"
        } else {
            "Expand folder"
        }));

        let list = list.clone();
        let folders = folders.clone();
        let expanded = expanded.clone();
        let automatic = automatic.clone();
        let connection = connection.clone();
        let folder_watch_changed = folder_watch_changed.clone();
        button.connect_clicked(move |_| {
            {
                let mut expanded = expanded.borrow_mut();
                if !expanded.insert(folder_id) {
                    expanded.remove(&folder_id);
                }
            }
            rebuild_settings_folder_tree(
                &list,
                folders.clone(),
                expanded.clone(),
                automatic.clone(),
                connection.clone(),
                folder_watch_changed.clone(),
            );
        });
        Some(button)
    } else {
        None
    };

    if let Some(disclosure) = disclosure.as_ref() {
        horizontal.append(disclosure);
    } else {
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_width_request(30);
        horizontal.append(&spacer);
    }

    let labels = gtk::Box::new(gtk::Orientation::Vertical, 2);
    labels.set_hexpand(true);

    let title = gtk::Label::new(Some(&folder.name));
    title.set_xalign(0.0);
    title.set_hexpand(true);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    labels.append(&title);

    let status = if folder.available {
        "Available"
    } else {
        "Unavailable"
    };
    let subtitle = gtk::Label::new(Some(&format!(
        "{}\n{status} · {} photos",
        folder.path, folder.photo_count
    )));
    subtitle.set_xalign(0.0);
    subtitle.set_hexpand(true);
    subtitle.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    subtitle.add_css_class("dim-label");
    labels.append(&subtitle);
    horizontal.append(&labels);

    let toggle = gtk::Switch::new();
    toggle.set_valign(gtk::Align::Center);
    toggle.set_active(folder.watched);
    automatic
        .bind_property("active", &toggle, "sensitive")
        .sync_create()
        .build();

    {
        let connection = connection.clone();
        let folder_watch_changed = folder_watch_changed.clone();
        toggle.connect_active_notify(move |toggle| {
            match crate::db::set_folder_watched(&connection.borrow(), folder_id, toggle.is_active())
            {
                Ok(true) => folder_watch_changed(),
                Ok(false) => {
                    eprintln!("Could not change watch state for missing folder {folder_id}")
                }
                Err(error) => eprintln!("Could not change folder watch state: {error}"),
            }
        });
    }

    horizontal.append(&toggle);
    row.set_child(Some(&horizontal));
    list.append(&row);

    if has_children && is_expanded {
        for child_id in child_ids {
            append_settings_folder_branch(
                list,
                child_id,
                depth + 1,
                by_id,
                children,
                folders.clone(),
                expanded.clone(),
                automatic.clone(),
                connection.clone(),
                folder_watch_changed.clone(),
            );
        }
    }
}

fn albums_page(
    connection: Rc<RefCell<Connection>>,
    theme_changed: Rc<dyn Fn()>,
) -> gtk::ScrolledWindow {
    let content = page_content(
        "Albums",
        "Customize album presentation and review albums in the current library.",
    );

    append_album_appearance(&content, connection.clone(), theme_changed);

    let heading = gtk::Label::new(Some("Albums in this library"));
    heading.set_halign(gtk::Align::Start);
    heading.set_hexpand(true);
    heading.add_css_class("settings-section-title");
    content.append(&heading);

    let albums = crate::db::album_list(&connection.borrow(), None).unwrap_or_default();
    let list = settings_list();
    for album in &albums {
        append_row(
            &list,
            &album.name,
            Some(&if album.is_smart() {
                "Smart Album".to_string()
            } else {
                format!("{} photos", album.photo_count)
            }),
            None,
        );
    }
    append_empty_state(&list, "No albums", albums.is_empty());
    content.append(&list);
    scroll_page(content)
}

fn append_album_appearance(
    content: &gtk::Box,
    connection: Rc<RefCell<Connection>>,
    theme_changed: Rc<dyn Fn()>,
) {
    let heading = gtk::Label::new(Some("Appearance"));
    heading.set_halign(gtk::Align::Start);
    heading.set_hexpand(true);
    heading.add_css_class("settings-section-title");
    content.append(&heading);

    let list = settings_list();
    let appearance = album_appearance(&connection.borrow());
    let updating = Rc::new(Cell::new(false));

    let bookshelf = gtk::Switch::new();
    bookshelf.set_active(appearance.bookshelf_enabled);
    bookshelf.set_valign(gtk::Align::Center);
    append_row(
        &list,
        "Bookshelf",
        Some("Show the selected wooden background behind albums."),
        Some(bookshelf.upcast_ref()),
    );

    let next_background = gtk::Button::with_label("Next background");
    next_background.set_valign(gtk::Align::Center);
    append_row(
        &list,
        "Bookshelf background",
        Some("Cycle through the available bookshelf images."),
        Some(next_background.upcast_ref()),
    );

    let album_covers = gtk::Switch::new();
    album_covers.set_active(appearance.covers_enabled);
    album_covers.set_valign(gtk::Align::Center);
    append_row(
        &list,
        "Album covers",
        Some("Show decorative covers around album thumbnails."),
        Some(album_covers.upcast_ref()),
    );

    let next_covers = gtk::Button::with_label("Next Album covers");
    next_covers.set_valign(gtk::Align::Center);
    append_row(
        &list,
        "Album cover design",
        Some("Cycle through the available cover themes."),
        Some(next_covers.upcast_ref()),
    );

    let disable_all = gtk::Button::with_label("Disable all themes");
    disable_all.set_valign(gtk::Align::Center);
    disable_all.set_sensitive(appearance.bookshelf_enabled || appearance.covers_enabled);
    append_row(
        &list,
        "Default appearance",
        Some("Turn off the bookshelf and album covers."),
        Some(disable_all.upcast_ref()),
    );

    let reset_all = gtk::Button::with_label("Reset all theme settings");
    reset_all.set_valign(gtk::Align::Center);
    reset_all.add_css_class("reset-all-themes-action");
    append_row(
        &list,
        "Reset themes",
        Some("Clear every saved theme choice, including each album's own cover."),
        Some(reset_all.upcast_ref()),
    );

    {
        let connection = connection.clone();
        let theme_changed = theme_changed.clone();
        let updating = updating.clone();
        let disable_all = disable_all.clone();
        let album_covers = album_covers.clone();
        bookshelf.connect_active_notify(move |bookshelf| {
            if updating.get() {
                return;
            }
            if let Err(error) = set_bookshelf_enabled(&connection.borrow(), bookshelf.is_active()) {
                eprintln!("Could not save bookshelf setting: {error}");
                return;
            }
            disable_all.set_sensitive(bookshelf.is_active() || album_covers.is_active());
            theme_changed();
        });
    }
    {
        let connection = connection.clone();
        let theme_changed = theme_changed.clone();
        let updating = updating.clone();
        let disable_all = disable_all.clone();
        let bookshelf = bookshelf.clone();
        album_covers.connect_active_notify(move |covers| {
            if updating.get() {
                return;
            }
            if let Err(error) = set_covers_enabled(&connection.borrow(), covers.is_active()) {
                eprintln!("Could not save album cover setting: {error}");
                return;
            }
            disable_all.set_sensitive(bookshelf.is_active() || covers.is_active());
            theme_changed();
        });
    }
    {
        let connection = connection.clone();
        let theme_changed = theme_changed.clone();
        let updating = updating.clone();
        let bookshelf = bookshelf.clone();
        let disable_all = disable_all.clone();
        next_background.connect_clicked(move |_| {
            if let Err(error) = next_bookshelf_background(
                &connection.borrow(),
                &crate::albums_view::bookshelf_background_ids(),
            ) {
                eprintln!("Could not save bookshelf background: {error}");
                return;
            }
            if let Err(error) = set_bookshelf_enabled(&connection.borrow(), true) {
                eprintln!("Could not enable bookshelf appearance: {error}");
                return;
            }
            updating.set(true);
            bookshelf.set_active(true);
            updating.set(false);
            disable_all.set_sensitive(true);
            theme_changed();
        });
    }
    {
        let connection = connection.clone();
        let theme_changed = theme_changed.clone();
        let updating = updating.clone();
        let album_covers = album_covers.clone();
        let disable_all = disable_all.clone();
        next_covers.connect_clicked(move |_| {
            if let Err(error) = next_album_covers(
                &connection.borrow(),
                crate::albums_view::album_cover_theme_count(),
            ) {
                eprintln!("Could not save album cover design: {error}");
                return;
            }
            updating.set(true);
            album_covers.set_active(true);
            updating.set(false);
            disable_all.set_sensitive(true);
            theme_changed();
        });
    }
    {
        let connection = connection.clone();
        let theme_changed = theme_changed.clone();
        let updating = updating.clone();
        let bookshelf = bookshelf.clone();
        let album_covers = album_covers.clone();
        disable_all.connect_clicked(move |button| {
            if let Err(error) = disable_all_album_themes(&connection.borrow()) {
                eprintln!("Could not disable album themes: {error}");
                return;
            }
            updating.set(true);
            bookshelf.set_active(false);
            album_covers.set_active(false);
            updating.set(false);
            button.set_sensitive(false);
            theme_changed();
        });
    }
    {
        let connection = connection.clone();
        let theme_changed = theme_changed.clone();
        let updating = updating.clone();
        let bookshelf = bookshelf.clone();
        let album_covers = album_covers.clone();
        let disable_all = disable_all.clone();
        reset_all.connect_clicked(move |_| {
            if let Err(error) = reset_all_album_themes(&connection.borrow()) {
                eprintln!("Could not reset theme settings: {error}");
                return;
            }
            updating.set(true);
            bookshelf.set_active(false);
            album_covers.set_active(false);
            updating.set(false);
            disable_all.set_sensitive(false);
            theme_changed();
        });
    }
    content.append(&list);
}

fn library_page(
    connection: Rc<RefCell<Connection>>,
    recently_added_changed: Rc<dyn Fn()>,
) -> gtk::ScrolledWindow {
    let content = page_content("Stats", "A compact overview of the current library.");

    let options = settings_list();
    let recent_limit = gtk::SpinButton::with_range(1.0, 1_000_000.0, 1.0);
    recent_limit.set_value(crate::db::recently_added_limit(&connection.borrow()) as f64);
    recent_limit.set_numeric(true);
    recent_limit.set_digits(0);
    {
        let connection = connection.clone();
        recent_limit.connect_value_changed(move |spin| {
            let value = spin.value_as_int().max(1);
            if let Err(error) = crate::db::set_setting(
                &connection.borrow(),
                crate::db::RECENTLY_ADDED_LIMIT_SETTING_KEY,
                &value.to_string(),
            ) {
                eprintln!("Could not save Recently Added limit: {error}");
                return;
            }
            recently_added_changed();
        });
    }
    append_row(
        &options,
        "Recently Added limit",
        Some("Maximum number of photos shown in Recently Added."),
        Some(recent_limit.upcast_ref()),
    );
    content.append(&options);

    let counts = crate::db::library_counts(&connection.borrow()).unwrap_or_default();
    let database_size = crate::db::database_size(&connection.borrow()).unwrap_or_default();
    let available = crate::db::setting(
        &connection.borrow(),
        crate::db::LIBRARY_AVAILABLE_SETTING_KEY,
    )
    .ok()
    .flatten()
    .unwrap_or_else(|| "Not calculated yet".to_string());
    let unavailable = crate::db::setting(
        &connection.borrow(),
        crate::db::LIBRARY_UNAVAILABLE_SETTING_KEY,
    )
    .ok()
    .flatten()
    .unwrap_or_else(|| "Not calculated yet".to_string());

    let stats_grid = gtk::Grid::new();
    stats_grid.set_column_spacing(12);
    stats_grid.set_row_spacing(0);
    stats_grid.set_column_homogeneous(true);
    stats_grid.set_hexpand(true);

    let left = settings_list();
    append_row(
        &left,
        "Total photos",
        Some(&format_count(counts.photos.max(0) as u64)),
        None,
    );
    let available_label = append_row(&left, "Originals available", Some(&available), None)
        .expect("availability value row has a value label");
    let unavailable_label = append_row(&left, "Originals unavailable", Some(&unavailable), None)
        .expect("availability value row has a value label");

    let right = settings_list();
    append_row(
        &right,
        "Database size",
        Some(&format_bytes(database_size)),
        None,
    );
    append_row(
        &right,
        "Total albums",
        Some(&format_count(counts.albums.max(0) as u64)),
        None,
    );
    append_row(
        &right,
        "Library folders",
        Some(&format_count(counts.folders.max(0) as u64)),
        None,
    );

    stats_grid.attach(&left, 0, 0, 1, 1);
    stats_grid.attach(&right, 1, 0, 1, 1);
    content.append(&stats_grid);

    let updated = gtk::Label::new(
        crate::db::setting(
            &connection.borrow(),
            crate::db::LIBRARY_STATS_UPDATED_SETTING_KEY,
        )
        .ok()
        .flatten()
        .as_deref(),
    );
    updated.set_xalign(1.0);
    updated.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let update_button = gtk::Button::with_label("Update now");
    update_button.set_valign(gtk::Align::Center);
    let updated_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    updated_row.append(&update_button);
    updated_row.append(&updated);

    let availability = settings_list();
    append_row(
        &availability,
        "Availability stats last updated",
        Some("Recheck original-file availability only when needed."),
        Some(updated_row.upcast_ref()),
    );
    content.append(&availability);

    let thumbnail_heading = gtk::Label::new(Some("Thumbnail cache"));
    thumbnail_heading.set_halign(gtk::Align::Start);
    thumbnail_heading.set_hexpand(true);
    thumbnail_heading.add_css_class("settings-section-title");
    content.append(&thumbnail_heading);

    let thumbnail_grid = gtk::Grid::new();
    thumbnail_grid.set_column_spacing(12);
    thumbnail_grid.set_row_spacing(0);
    thumbnail_grid.set_column_homogeneous(true);
    thumbnail_grid.set_hexpand(true);

    let thumbnail_left = settings_list();
    let cached_label = stat_row(&thumbnail_left, "Cached thumbnails");
    let required_label = stat_row(&thumbnail_left, "Required thumbnails");

    let thumbnail_right = settings_list();
    let unused_label = stat_row(&thumbnail_right, "Unused thumbnails");
    let cache_size_label = stat_row(&thumbnail_right, "Thumbnail cache size");

    thumbnail_grid.attach(&thumbnail_left, 0, 0, 1, 1);
    thumbnail_grid.attach(&thumbnail_right, 1, 0, 1, 1);
    content.append(&thumbnail_grid);

    refresh_thumbnail_cache_stats(
        connection.clone(),
        cached_label,
        required_label,
        unused_label,
        cache_size_label,
    );

    let stats_running = Rc::new(Cell::new(false));
    {
        let connection = connection.clone();
        let available_label = available_label.clone();
        let unavailable_label = unavailable_label.clone();
        let updated = updated.clone();
        let button_for_click = update_button.clone();
        let stats_running = stats_running.clone();
        button_for_click.connect_clicked(move |button| {
            if stats_running.replace(true) {
                return;
            }
            button.set_sensitive(false);
            updated.set_text("Updating…");
            schedule_availability_stats(
                connection.clone(),
                available_label.clone(),
                unavailable_label.clone(),
                updated.clone(),
                button.clone(),
                stats_running.clone(),
            );
        });
    }

    scroll_page(content)
}

/// Destructive-action confirmation dialog parented to the settings window.
fn confirm_destructive(parent: &adw::Window, title: &str, message: &str, action: Rc<dyn Fn()>) {
    let dialog = adw::AlertDialog::builder()
        .heading(title)
        .body(message)
        .close_response("cancel")
        .default_response("cancel")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("continue", "Continue");
    dialog.set_response_appearance("continue", adw::ResponseAppearance::Destructive);
    dialog.connect_response(Some("continue"), move |_, _| action());
    dialog.present(Some(parent));
}

/// Load the thumbnail cache statistics in the background and fill the Library
/// page labels when the measurement finishes. Everything runs on a worker with
/// its own connection: the keys alone take 0.2 s for 100,000 photos.
fn refresh_thumbnail_cache_stats(
    connection: Rc<RefCell<Connection>>,
    cached: gtk::Label,
    required: gtk::Label,
    unused: gtk::Label,
    size: gtk::Label,
) {
    let database = crate::db::connection_path(&connection.borrow());
    crate::background_job::run(
        move || {
            let connection = crate::db::open_existing(&database?)?;
            crate::thumbnail::cache_stats(&crate::thumbnail::valid_cache_paths(&connection)?)
        },
        move |result| match result {
            Ok(stats) => {
                cached.set_text(&format_count(stats.cached));
                required.set_text(&format_count(stats.required));
                unused.set_text(&format_count(stats.unused()));
                size.set_text(&format_bytes(stats.bytes));
            }
            Err(error) => {
                eprintln!("Could not measure thumbnail cache: {error}");
                for label in [&cached, &required, &unused, &size] {
                    label.set_text("Unavailable");
                }
            }
        },
    );
}

fn cleanup_result_text(cleanup: &crate::thumbnail::CacheCleanup) -> String {
    let removed = if cleanup.removed == 0 {
        "No unused thumbnails".to_string()
    } else {
        format!(
            "Removed {} unused thumbnail{}",
            format_count(cleanup.removed as u64),
            if cleanup.removed == 1 { "" } else { "s" }
        )
    };
    if cleanup.bytes_freed > 0 {
        format!("{removed} · Freed {}", format_bytes(cleanup.bytes_freed))
    } else {
        removed
    }
}

/// Progress of an availability count, as the worker reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AvailabilityCount {
    Progress {
        available: i64,
        unavailable: i64,
    },
    Done {
        available: i64,
        unavailable: i64,
        updated: String,
    },
    Failed(String),
}

/// Count which photos of the library at `database` can be reached, a page at
/// a time, reporting after every page, then save the totals as the library's
/// availability stats. Call it on a worker thread: one check can block for a
/// long time on removable or network storage. Settings > Stats > Update and
/// the refresh after an import both use it.
fn count_library_availability(
    database: &std::path::Path,
    is_available: impl Fn(&str) -> bool,
    report: impl Fn(AvailabilityCount),
) {
    const PAGE_SIZE: usize = 512;
    let connection = match crate::db::open_existing(database) {
        Ok(connection) => connection,
        Err(error) => {
            report(AvailabilityCount::Failed(format!("{error:#}")));
            return;
        }
    };
    let mut offset = 0usize;
    let mut available = 0i64;
    let mut unavailable = 0i64;
    loop {
        let page = match crate::db::photo_availability_page(&connection, PAGE_SIZE, offset) {
            Ok(page) => page,
            Err(error) => {
                report(AvailabilityCount::Failed(format!("{error:#}")));
                return;
            }
        };
        if page.is_empty() {
            break;
        }
        for (path, _folder_path) in &page {
            if is_available(path) {
                available += 1;
            } else {
                unavailable += 1;
            }
        }
        offset += page.len();
        report(AvailabilityCount::Progress {
            available,
            unavailable,
        });
    }
    let updated = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    for (key, value) in [
        (
            crate::db::LIBRARY_AVAILABLE_SETTING_KEY,
            available.to_string(),
        ),
        (
            crate::db::LIBRARY_UNAVAILABLE_SETTING_KEY,
            unavailable.to_string(),
        ),
        (
            crate::db::LIBRARY_STATS_UPDATED_SETTING_KEY,
            updated.clone(),
        ),
    ] {
        if let Err(error) = crate::db::set_setting(&connection, key, &value) {
            eprintln!("Could not save library stat {key}: {error}");
        }
    }
    report(AvailabilityCount::Done {
        available,
        unavailable,
        updated,
    });
}

/// Settings > Stats > Update: count on a worker and show its progress. The
/// labels are polled only while the count runs.
fn schedule_availability_stats(
    connection: Rc<RefCell<Connection>>,
    available_label: gtk::Label,
    unavailable_label: gtk::Label,
    updated: gtk::Label,
    update_button: gtk::Button,
    stats_running: Rc<Cell<bool>>,
) {
    let finish = move |button: &gtk::Button| {
        stats_running.set(false);
        button.set_sensitive(true);
    };
    let database = match crate::db::connection_path(&connection.borrow()) {
        Ok(database) => database,
        Err(error) => {
            eprintln!("Could not update library availability stats: {error:#}");
            updated.set_text("Could not update");
            finish(&update_button);
            return;
        }
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        count_library_availability(&database, crate::source::cached_file_available, |count| {
            let _ = sender.send(count);
        });
    });
    glib::timeout_add_local(std::time::Duration::from_millis(100), move || loop {
        match receiver.try_recv() {
            Ok(AvailabilityCount::Progress {
                available,
                unavailable,
            }) => {
                available_label.set_text(&available.to_string());
                unavailable_label.set_text(&unavailable.to_string());
            }
            Ok(AvailabilityCount::Done {
                available,
                unavailable,
                updated: timestamp,
            }) => {
                available_label.set_text(&available.to_string());
                unavailable_label.set_text(&unavailable.to_string());
                updated.set_text(&timestamp);
                finish(&update_button);
                return glib::ControlFlow::Break;
            }
            Ok(AvailabilityCount::Failed(error)) => {
                eprintln!("Could not update library availability stats: {error}");
                updated.set_text("Could not update");
                finish(&update_button);
                return glib::ControlFlow::Break;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                updated.set_text("Could not update");
                finish(&update_button);
                return glib::ControlFlow::Break;
            }
        }
    });
}

/// Refresh cached availability values after an import or refresh without
/// requiring the Settings window to be open. Filesystem/GIO probing is done on
/// a worker thread; doing even paginated existence checks on GTK can hang when
/// removable or network sources are slow.
pub fn refresh_library_availability_stats(connection: Rc<RefCell<Connection>>) {
    let database = match crate::db::connection_path(&connection.borrow()) {
        Ok(database) => database,
        Err(error) => {
            eprintln!("Could not open database for library availability stats: {error:#}");
            return;
        }
    };
    std::thread::spawn(move || {
        count_library_availability(&database, crate::source::cached_file_available, |count| {
            if let AvailabilityCount::Failed(error) = count {
                eprintln!("Could not refresh library availability stats: {error}");
            }
        });
    });
}

// Keep the original key so existing bookshelf preferences survive the theme expansion.
pub(crate) const BOOKSHELF_SETTING_KEY: &str = "iphone-bookshelf-albums";
pub(crate) const ALBUM_VIEW_STYLE_SETTING_KEY: &str = "albums-home-style";
pub(crate) const ALBUM_LAYOUT_SETTING_KEY: &str = "albums-index-layout";
pub(crate) const ALBUM_BOOKSHELF_ENABLED_SETTING_KEY: &str = "albums-bookshelf-enabled";
pub(crate) const ALBUM_COVERS_ENABLED_SETTING_KEY: &str = "albums-covers-enabled";
pub(crate) const ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY: &str = "albums-bookshelf-background";
pub(crate) const ALBUM_COVER_FRAME_SETTING_KEY: &str = "albums-cover-frame";
pub(crate) const ALBUM_BOOKSHELF_COVER_FRAME_SETTING_KEY: &str = "albums-bookshelf-cover-frame";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AlbumAppearance {
    pub bookshelf_enabled: bool,
    pub covers_enabled: bool,
    /// Shifts the design every album without its own frame is drawn with in
    /// Grid; Bookshelf keeps a separate cover index.
    pub cover_index: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AlbumLayout {
    #[default]
    Grid,
    Bookshelf,
    CoverFlow,
}

impl AlbumLayout {
    pub(crate) fn index(self) -> u32 {
        match self {
            Self::Grid => 0,
            Self::Bookshelf => 1,
            Self::CoverFlow => 2,
        }
    }
    pub(crate) fn from_index(index: u32) -> Self {
        match index {
            1 => Self::Bookshelf,
            2 => Self::CoverFlow,
            _ => Self::Grid,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Grid => "grid",
            Self::Bookshelf => "bookshelf",
            Self::CoverFlow => "coverflow",
        }
    }
}

pub(crate) fn album_layout(connection: &Connection) -> AlbumLayout {
    match crate::db::setting(connection, ALBUM_LAYOUT_SETTING_KEY)
        .ok()
        .flatten()
        .as_deref()
    {
        Some("grid") => AlbumLayout::Grid,
        Some("bookshelf") => AlbumLayout::Bookshelf,
        Some("coverflow") => AlbumLayout::CoverFlow,
        _ if album_appearance(connection).bookshelf_enabled => AlbumLayout::Bookshelf,
        _ => AlbumLayout::Grid,
    }
}

pub(crate) fn set_album_layout(connection: &Connection, layout: AlbumLayout) -> anyhow::Result<()> {
    crate::db::set_setting(connection, ALBUM_LAYOUT_SETTING_KEY, layout.key())?;
    if layout == AlbumLayout::Bookshelf {
        set_bookshelf_enabled(connection, true)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AlbumViewStyle {
    #[default]
    Default,
    Bookshelf,
    AlbumCovers,
}

#[cfg(test)]
impl AlbumViewStyle {
    fn setting_value(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Bookshelf => "bookshelf",
            Self::AlbumCovers => "album-covers",
        }
    }
}

pub(crate) fn album_view_style(connection: &Connection) -> AlbumViewStyle {
    match crate::db::setting(connection, ALBUM_VIEW_STYLE_SETTING_KEY)
        .ok()
        .flatten()
        .as_deref()
    {
        Some("bookshelf") => AlbumViewStyle::Bookshelf,
        Some("album-covers") => AlbumViewStyle::AlbumCovers,
        Some("default") => AlbumViewStyle::Default,
        _ if crate::db::setting(connection, BOOKSHELF_SETTING_KEY)
            .ok()
            .flatten()
            .as_deref()
            == Some("true") =>
        {
            AlbumViewStyle::Bookshelf
        }
        _ => AlbumViewStyle::Default,
    }
}

/// `PIC_SETTINGS_TRACE` (or the `PICASA_TRACE` master switch): Settings
/// opening times, cold (pages built) and warm (window reused).
pub(crate) fn settings_trace_enabled() -> bool {
    std::env::var_os("PIC_SETTINGS_TRACE").is_some() || std::env::var_os("PICASA_TRACE").is_some()
}

/// Log the time from `started` to the window's first painted frame.
fn trace_first_frame(window: &adw::Window, started: std::time::Instant, kind: &'static str) {
    let Some(clock) = window.frame_clock() else {
        return;
    };
    let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::new(RefCell::new(None));
    let handler_for_paint = handler.clone();
    let clock_for_paint = clock.clone();
    let id = clock.connect_after_paint(move |_| {
        eprintln!(
            "PIC_SETTINGS stage=first_frame open={kind} ms={:.1}",
            started.elapsed().as_secs_f64() * 1000.0
        );
        if let Some(id) = handler_for_paint.borrow_mut().take() {
            clock_for_paint.disconnect(id);
        }
    });
    handler.replace(Some(id));
}

pub(crate) fn saved_bool(connection: &Connection, key: &str) -> Option<bool> {
    crate::db::setting(connection, key)
        .ok()
        .flatten()
        .and_then(|value| match value.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        })
}

pub(crate) fn album_appearance(connection: &Connection) -> AlbumAppearance {
    let legacy_style = album_view_style(connection);
    AlbumAppearance {
        bookshelf_enabled: saved_bool(connection, ALBUM_BOOKSHELF_ENABLED_SETTING_KEY)
            .unwrap_or(legacy_style == AlbumViewStyle::Bookshelf),
        covers_enabled: saved_bool(connection, ALBUM_COVERS_ENABLED_SETTING_KEY)
            .unwrap_or(legacy_style != AlbumViewStyle::Default),
        cover_index: crate::db::setting(connection, ALBUM_COVER_FRAME_SETTING_KEY)
            .ok()
            .flatten()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0),
    }
}

pub(crate) fn bookshelf_cover_index(connection: &Connection) -> usize {
    crate::db::setting(connection, ALBUM_BOOKSHELF_COVER_FRAME_SETTING_KEY)
        .ok()
        .flatten()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or_else(crate::albums_view::default_bookshelf_cover_index)
}

pub(crate) fn set_bookshelf_enabled(connection: &Connection, enabled: bool) -> anyhow::Result<()> {
    crate::db::set_setting(
        connection,
        ALBUM_BOOKSHELF_ENABLED_SETTING_KEY,
        if enabled { "true" } else { "false" },
    )
}

pub(crate) fn set_covers_enabled(connection: &Connection, enabled: bool) -> anyhow::Result<()> {
    crate::db::set_setting(
        connection,
        ALBUM_COVERS_ENABLED_SETTING_KEY,
        if enabled { "true" } else { "false" },
    )
}

/// Saves the background after the current one in `ids` (the folder ids in
/// display order) and returns its id. The setting stores the id, not a list
/// position, so new folders never change a user's shelf.
pub(crate) fn next_bookshelf_background(
    connection: &Connection,
    ids: &[String],
) -> anyhow::Result<String> {
    if ids.is_empty() {
        anyhow::bail!("no bookshelf backgrounds are available");
    }
    let saved = crate::db::setting(connection, ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY)
        .ok()
        .flatten();
    let current = crate::albums_view::bookshelf_background_position(ids, saved.as_deref());
    let next = ids[(current + 1) % ids.len()].clone();
    crate::db::set_setting(connection, ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY, &next)?;
    Ok(next)
}

pub(crate) fn next_album_covers(
    connection: &Connection,
    frame_count: usize,
) -> anyhow::Result<usize> {
    if frame_count == 0 {
        anyhow::bail!("no album cover frames are available");
    }
    let next = (album_appearance(connection).cover_index + 1) % frame_count;
    crate::db::set_setting(connection, ALBUM_COVER_FRAME_SETTING_KEY, &next.to_string())?;
    set_covers_enabled(connection, true)?;
    Ok(next)
}

pub(crate) fn next_bookshelf_covers(
    connection: &Connection,
    frame_count: usize,
) -> anyhow::Result<usize> {
    if frame_count == 0 {
        anyhow::bail!("no album cover frames are available");
    }
    let next = (bookshelf_cover_index(connection) + 1) % frame_count;
    crate::db::set_setting(
        connection,
        ALBUM_BOOKSHELF_COVER_FRAME_SETTING_KEY,
        &next.to_string(),
    )?;
    Ok(next)
}

pub(crate) fn disable_all_album_themes(connection: &Connection) -> anyhow::Result<()> {
    set_bookshelf_enabled(connection, false)?;
    set_covers_enabled(connection, false)
}

pub(crate) fn reset_bookshelf_theme(connection: &Connection) -> anyhow::Result<()> {
    match crate::albums_view::default_bookshelf_background_id() {
        Some(default) => {
            crate::db::set_setting(connection, ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY, &default)?
        }
        None => crate::db::delete_setting(connection, ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY)?,
    }
    let default_cover = crate::albums_view::default_bookshelf_cover_index();
    crate::db::set_setting(
        connection,
        ALBUM_BOOKSHELF_COVER_FRAME_SETTING_KEY,
        &default_cover.to_string(),
    )
}

/// Forget every theme choice: the switches, both page indexes, the legacy
/// style keys and each album's own cover, so the albums view falls back to its
/// shipped defaults.
pub(crate) fn reset_all_album_themes(connection: &Connection) -> anyhow::Result<()> {
    for key in [
        ALBUM_BOOKSHELF_ENABLED_SETTING_KEY,
        ALBUM_COVERS_ENABLED_SETTING_KEY,
        ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY,
        ALBUM_COVER_FRAME_SETTING_KEY,
        ALBUM_BOOKSHELF_COVER_FRAME_SETTING_KEY,
        ALBUM_VIEW_STYLE_SETTING_KEY,
        BOOKSHELF_SETTING_KEY,
    ] {
        crate::db::delete_setting(connection, key)?;
    }
    crate::db::clear_all_album_cover_frames(connection)?;
    crate::db::clear_all_album_cover_photos(connection)?;
    Ok(())
}

#[cfg(test)]
fn set_album_view_style(connection: &Connection, style: AlbumViewStyle) -> anyhow::Result<()> {
    crate::db::set_setting(
        connection,
        ALBUM_VIEW_STYLE_SETTING_KEY,
        style.setting_value(),
    )
}

fn themes_page(
    theme_engine: Rc<crate::window::theme::ThemeEngine>,
    connection: Rc<RefCell<Connection>>,
    corner_pickers: Rc<CornerStylePickers>,
) -> (gtk::ScrolledWindow, Rc<dyn Fn()>) {
    let content = page_content("Themes", "Customize theme options.");

    // Corner style lives in Interface > Thumbnails; a theme change only
    // refreshes that picker.
    let refresh_corner_style: Rc<dyn Fn()> = {
        let engine = theme_engine.clone();
        let connection = connection.clone();
        let pickers = corner_pickers.clone();
        Rc::new(move || pickers.refresh(&connection.borrow(), &engine))
    };

    // Appearance: one radio row per theme folder found in the themes folder. The
    // section is rebuilt from a fresh scan every time the settings window is
    // presented, so new folders appear without a restart.
    let appearance_section = gtk::Box::new(gtk::Orientation::Vertical, 8);
    appearance_section.set_hexpand(true);
    content.append(&appearance_section);
    let rebuild_appearance: Rc<dyn Fn()> = {
        let engine = theme_engine.clone();
        let section = appearance_section.clone();
        let refresh_corner_style = refresh_corner_style.clone();
        let photos = theme_designer::PreviewPhotos::default();
        Rc::new(move || {
            refresh_corner_style();
            while let Some(child) = section.first_child() {
                section.remove(&child);
            }

            let heading = gtk::Label::new(Some("Appearance"));
            heading.set_halign(gtk::Align::Start);
            heading.set_hexpand(true);
            heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
            heading.add_css_class("settings-section-title");
            section.append(&heading);

            let mut main_themes = Vec::new();
            let mut own_themes = Vec::new();
            let mut christmas_themes = Vec::new();
            let mut light_themes = Vec::new();
            let mut dark_themes = Vec::new();
            // Each theme's header names its section and its place there
            // (`picker-group`, `picker-order`); the rest go to Light or Dark.
            use crate::css::theme_discovery::PickerGroup;
            for theme in engine.themes() {
                // Themes with colours to pick have a section of their own.
                if UserColour::offered_by(&theme).next().is_some() {
                    own_themes.push(theme);
                    continue;
                }
                match theme.manifest.picker.group {
                    PickerGroup::Main => main_themes.push(theme),
                    PickerGroup::Christmas => christmas_themes.push(theme),
                    PickerGroup::ByPalette if theme.manifest.dark => dark_themes.push(theme),
                    PickerGroup::ByPalette => light_themes.push(theme),
                }
            }
            let placed_first = |theme: &crate::css::theme_discovery::DiscoveredTheme| {
                theme.manifest.picker.order.unwrap_or(u32::MAX)
            };
            main_themes.sort_by_key(placed_first);
            own_themes.sort_by_key(placed_first);
            christmas_themes.sort_by_key(placed_first);
            light_themes.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            dark_themes.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            let groups = [
                ("Main", main_themes),
                ("Christmas collection", christmas_themes),
                ("Light", light_themes),
                ("Dark", dark_themes),
            ];
            let has_themes =
                !own_themes.is_empty() || groups.iter().any(|(_, themes)| !themes.is_empty());
            // Compact selector: per category a heading over a flow of small
            // tiles, two columns where they fit and one when narrow.
            let mut group_leader: Option<gtk::CheckButton> = None;
            for (index, (title, themes)) in groups.into_iter().enumerate() {
                // "Design your own" comes second, after Main.
                if index == 1 && !own_themes.is_empty() {
                    section.append(&theme_designer::section(
                        &engine,
                        &own_themes,
                        &mut group_leader,
                        &photos,
                        connection.borrow().path().map(std::path::PathBuf::from),
                        &refresh_corner_style,
                    ));
                }
                if themes.is_empty() {
                    continue;
                }
                let heading = gtk::Label::new(Some(title));
                heading.set_halign(gtk::Align::Start);
                heading.add_css_class("settings-section-title");
                section.append(&heading);
                let flow = gtk::FlowBox::new();
                flow.add_css_class("settings-theme-list");
                flow.set_selection_mode(gtk::SelectionMode::None);
                flow.set_homogeneous(true);
                flow.set_min_children_per_line(1);
                flow.set_max_children_per_line(2);
                flow.set_column_spacing(8);
                flow.set_row_spacing(8);
                flow.set_activate_on_single_click(true);
                let mut tiles = Vec::new();
                for theme in &themes {
                    // Radio indicator only: the tile already shows the name.
                    let check = gtk::CheckButton::new();
                    check.set_valign(gtk::Align::Center);
                    // One keyboard stop per theme, on the tile.
                    check.set_focusable(false);
                    check.set_can_target(false);
                    check.set_tooltip_text(Some(&theme.id));
                    if let Some(leader) = group_leader.as_ref() {
                        check.set_group(Some(leader));
                    } else {
                        group_leader = Some(check.clone());
                    }
                    // Set the active state before connecting the handler so a
                    // rebuild never re-applies the already-active theme.
                    check.set_active(theme.id == engine.active_id());
                    let name = gtk::Label::new(Some(&theme.name));
                    name.set_xalign(0.0);
                    name.set_hexpand(true);
                    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    // A capped natural width: every category then switches
                    // between two columns and one at the same page width.
                    name.set_max_width_chars(14);
                    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                    let swatch = theme_swatch(theme.css.clone(), theme.manifest.dark);
                    tile.append(&swatch);
                    tile.append(&name);
                    tile.append(&check);
                    let child = gtk::FlowBoxChild::new();
                    child.set_child(Some(&tile));
                    child.add_css_class("theme-option-row");
                    child.set_size_request(240, -1);
                    child.update_property(&[gtk::accessible::Property::Label(&theme.name)]);
                    if check.is_active() {
                        child.add_css_class("theme-active");
                    }
                    {
                        let engine = engine.clone();
                        let theme = theme.clone();
                        let child = child.downgrade();
                        let refresh_corner_style = refresh_corner_style.clone();
                        check.connect_toggled(move |button| {
                            if let Some(child) = child.upgrade() {
                                if button.is_active() {
                                    child.add_css_class("theme-active");
                                } else {
                                    child.remove_css_class("theme-active");
                                }
                            }
                            if button.is_active() {
                                engine.select(&theme);
                                refresh_corner_style();
                            }
                        });
                    }
                    flow.append(&child);
                    tiles.push((child, check));
                }
                // Click, Enter or Space on a tile chooses its theme.
                flow.connect_child_activated(move |_, activated| {
                    if let Some((_, check)) = tiles.iter().find(|(child, _)| child == activated) {
                        check.set_active(true);
                    }
                });
                section.append(&flow);
            }
            if !has_themes {
                let empty = gtk::Label::new(Some("No themes found in the themes folder"));
                empty.set_halign(gtk::Align::Start);
                empty.add_css_class("dim-label");
                section.append(&empty);
            }
        })
    };
    rebuild_appearance();

    (scroll_page(content), rebuild_appearance)
}

/// A theme's stylesheet with the user's colours for it, if any, on top.
fn themed_css(
    engine: &crate::window::theme::ThemeEngine,
    theme: &crate::css::theme_discovery::DiscoveredTheme,
) -> String {
    let mut css = theme.css.clone();
    if let Some(picked) = engine.user_colours(theme) {
        css.push('\n');
        css.push_str(&picked.stylesheet);
    }
    css
}

/// A theme's preview colours from its own `@define-color` lines: accent,
/// header bar and window background. Neutral defaults stand in for any the
/// theme leaves to GTK.
fn theme_swatch_colors(css: &str, dark: bool) -> [gtk::gdk::RGBA; 3] {
    use crate::css::theme_discovery::defined_color;
    let fallback = |light: &str, dark_value: &str| {
        gtk::gdk::RGBA::parse(if dark { dark_value } else { light }).expect("valid colour")
    };
    [
        defined_color(
            css,
            &["accent_bg_color", "pic_button_color", "accent_color"],
        )
        .unwrap_or_else(|| fallback("#3584e4", "#3584e4")),
        defined_color(css, &["headerbar_bg_color", "pic_bar_color"])
            .unwrap_or_else(|| fallback("#ebebeb", "#303030")),
        defined_color(
            css,
            &["window_bg_color", "pic_background_color", "view_bg_color"],
        )
        .unwrap_or_else(|| fallback("#fafafa", "#242424")),
    ]
}

/// A small rounded preview: an accent band beside the bar and window colours.
fn theme_swatch(css: String, dark: bool) -> gtk::DrawingArea {
    let swatch = gtk::DrawingArea::new();
    swatch.set_content_width(26);
    swatch.set_content_height(18);
    swatch.set_valign(gtk::Align::Center);
    swatch.add_css_class("theme-swatch");
    swatch.set_draw_func(move |_, cr, width, height| {
        let [accent, bar, window] = theme_swatch_colors(&css, dark);
        let (w, h) = (f64::from(width), f64::from(height));
        let r = 4.0;
        cr.new_sub_path();
        cr.arc(w - r, r, r, -std::f64::consts::FRAC_PI_2, 0.0);
        cr.arc(w - r, h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
        cr.arc(
            r,
            h - r,
            r,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
        );
        cr.arc(r, r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
        cr.close_path();
        cr.clip_preserve();
        let band = |color: &gtk::gdk::RGBA, x: f64, width: f64, y: f64, height: f64| {
            cr.set_source_rgba(
                f64::from(color.red()),
                f64::from(color.green()),
                f64::from(color.blue()),
                f64::from(color.alpha()),
            );
            cr.rectangle(x, y, width, height);
            let _ = cr.fill();
        };
        band(&window, 0.0, w, 0.0, h);
        band(&bar, w * 0.38, w, 0.0, h * 0.34);
        band(&accent, 0.0, w * 0.38, 0.0, h);
        cr.set_source_rgba(0.5, 0.5, 0.5, 0.35);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    });
    swatch
}

fn apply_coverflow_corner_style(widget: &gtk::Widget, style: CornerStyle) {
    if widget.has_css_class("albums-coverflow-canvas") {
        style.apply(widget);
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        child = current.next_sibling();
        apply_coverflow_corner_style(&current, style);
    }
}

#[cfg(test)]
fn interface_page(
    connection: Rc<RefCell<Connection>>,
    theme_changed: Rc<dyn Fn()>,
    thumbnail_changed: Rc<dyn Fn()>,
    zoom_animations_changed: Rc<dyn Fn()>,
    clear_saved_views: Rc<dyn Fn()>,
) -> gtk::ScrolledWindow {
    interface_page_with_corner_style(
        connection,
        None,
        theme_changed,
        thumbnail_changed,
        zoom_animations_changed,
        clear_saved_views,
        None,
        None,
    )
}

/// How Library Home shows its photos (issue #327). Help has this choice too.
pub(crate) fn index_page_choice(connection: &Rc<RefCell<Connection>>) -> gtk::DropDown {
    use crate::library_home::look::{self, IndexPage};
    const PAGES: [(IndexPage, &str); 2] = [
        (IndexPage::Honeycomb, "Honeycomb *"),
        (IndexPage::Blocks, "Blocks"),
    ];
    let choice = gtk::DropDown::from_strings(&PAGES.map(|(_, name)| name));
    choice.set_valign(gtk::Align::Center);
    choice.set_tooltip_text(Some(DEFAULT_MARK_HINT));
    let saved = look::saved(&connection.borrow());
    let selected = PAGES.iter().position(|(page, _)| *page == saved);
    choice.set_selected(selected.unwrap_or(0) as u32);
    let connection = connection.clone();
    choice.connect_selected_notify(move |dropdown| {
        let (page, _) = PAGES[dropdown.selected() as usize];
        if let Err(error) = look::save(&connection.borrow(), page) {
            eprintln!("Could not save the index page: {error}");
        }
    });
    choice
}

/// Filenames below the thumbnails. Help has this choice too.
pub(crate) fn file_names_switch(
    connection: &Rc<RefCell<Connection>>,
    thumbnail_changed: &Rc<dyn Fn()>,
) -> gtk::Switch {
    let show_file_names = gtk::Switch::new();
    show_file_names.set_valign(gtk::Align::Center);
    show_file_names.set_active(
        saved_bool(
            &connection.borrow(),
            crate::db::THUMBNAIL_FILE_NAMES_SETTING_KEY,
        )
        .unwrap_or(false),
    );
    {
        let connection = connection.clone();
        let thumbnail_changed = thumbnail_changed.clone();
        show_file_names.connect_active_notify(move |toggle| {
            let state = toggle.is_active();
            crate::window::debug_log(&format!("SETTINGS: thumbnail filenames switch -> {state}"));
            if let Err(error) = crate::db::set_setting(
                &connection.borrow(),
                crate::db::THUMBNAIL_FILE_NAMES_SETTING_KEY,
                &state.to_string(),
            ) {
                eprintln!("Could not save thumbnail filename setting: {error}");
                return;
            }
            thumbnail_changed();
        });
    }
    show_file_names
}

/// How large thumbnails are made. Help has this choice too.
pub(crate) fn quality_choice(
    connection: &Rc<RefCell<Connection>>,
    thumbnail_changed: &Rc<dyn Fn()>,
) -> gtk::DropDown {
    let qualities = crate::thumbnail::ThumbnailQuality::ALL;
    let quality =
        gtk::DropDown::from_strings(&["Standard (320 px) *", "High (640 px)", "Extra (1024 px)"]);
    quality.set_valign(gtk::Align::Center);
    quality.set_tooltip_text(Some(DEFAULT_MARK_HINT));
    let saved = crate::db::thumbnail_quality(&connection.borrow());
    quality.set_selected(qualities.iter().position(|quality| *quality == saved).unwrap_or(0) as u32);
    {
        let connection = connection.clone();
        let thumbnail_changed = thumbnail_changed.clone();
        quality.connect_selected_notify(move |dropdown| {
            let Some(quality) = qualities.get(dropdown.selected() as usize) else {
                return;
            };
            crate::window::debug_log(&format!("SETTINGS: thumbnail quality -> {quality:?}"));
            if let Err(error) = crate::db::set_thumbnail_quality(&connection.borrow(), *quality) {
                eprintln!("Could not save thumbnail quality setting: {error}");
                return;
            }
            thumbnail_changed();
        });
    }
    quality
}

fn append_index_page(list: &gtk::ListBox, connection: &Rc<RefCell<Connection>>) {
    let choice = index_page_choice(connection);
    append_row(
        list,
        "Index page",
        Some("Honeycomb shows your photos in hexagons, Blocks in rectangles. The Scrapbook theme has its own page."),
        Some(choice.upcast_ref()),
    );
}

fn interface_page_with_corner_style(
    connection: Rc<RefCell<Connection>>,
    corner_context: Option<(
        adw::Window,
        Rc<crate::window::theme::ThemeEngine>,
        Rc<CornerStylePickers>,
    )>,
    theme_changed: Rc<dyn Fn()>,
    thumbnail_changed: Rc<dyn Fn()>,
    zoom_animations_changed: Rc<dyn Fn()>,
    clear_saved_views: Rc<dyn Fn()>,
    start_on_home: Option<StartOnHomeControl>,
    pairs_changed: Option<Rc<dyn Fn()>>,
) -> gtk::ScrolledWindow {
    let content = page_content("Interface", "Customize thumbnails and interface effects.");

    // Shown in the Thumbnails section below.
    let mut corner_row: Option<gtk::DropDown> = None;
    if let Some((settings_window, theme_engine, corner_pickers)) = corner_context {
        let corner_style = gtk::DropDown::from_strings(&CornerStyle::NAMES);
        corner_style.set_valign(gtk::Align::Center);
        *corner_pickers.interface.borrow_mut() = Some(corner_style.downgrade());
        corner_pickers.refresh(&connection.borrow(), &theme_engine);
        {
            let connection = connection.clone();
            let settings_window = settings_window.clone();
            let theme_engine = theme_engine.clone();
            let pickers = corner_pickers.clone();
            let thumbnail_changed = thumbnail_changed.clone();
            corner_style.connect_selected_notify(move |dropdown| {
                if pickers.syncing.get() {
                    return;
                }
                let style = CornerStyle::from_index(dropdown.selected());
                if let Err(error) = crate::db::set_setting(
                    &connection.borrow(),
                    crate::db::CORNER_STYLE_SETTING_KEY,
                    style.setting_value(),
                ) {
                    eprintln!("Could not save corner style: {error}");
                    return;
                }
                let effective = theme_engine.effective_corner_style();
                effective.apply(&settings_window);
                if let Some(parent) = settings_window.transient_for() {
                    apply_coverflow_corner_style(parent.upcast_ref(), effective);
                }
                pickers.refresh(&connection.borrow(), &theme_engine);
                thumbnail_changed();
            });
        }
        corner_row = Some(corner_style);
    }

    if let Some(control) = start_on_home {
        let start_list = settings_list();
        let start_switch = gtk::Switch::new();
        start_switch.set_valign(gtk::Align::Center);
        start_switch.set_active(crate::db::start_on_home_enabled(&connection.borrow()));
        control.switch.borrow_mut().set(Some(&start_switch));
        {
            let connection = connection.clone();
            start_switch.connect_active_notify(move |toggle| {
                let pinned = toggle.is_active();
                if crate::db::start_on_home_enabled(&connection.borrow()) == pinned {
                    return;
                }
                if let Err(error) = crate::db::set_start_on_home(&connection.borrow(), pinned) {
                    eprintln!("Could not save Start on Home: {error}");
                }
            });
        }
        append_row(
            &start_list,
            "Start on Home",
            Some("Open this library on Home instead of the last view."),
            Some(start_switch.upcast_ref()),
        );
        append_index_page(&start_list, &connection);
        content.append(&start_list);
    }

    // Thumbnail appearance toggles apply live and are re-read at startup.
    let thumbnail_heading = gtk::Label::new(Some("Thumbnails"));
    thumbnail_heading.set_halign(gtk::Align::Start);
    thumbnail_heading.set_hexpand(true);
    thumbnail_heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
    thumbnail_heading.add_css_class("settings-section-title");
    content.append(&thumbnail_heading);

    let thumbnail_list = settings_list();
    if let Some(corner_style) = &corner_row {
        append_row(
            &thumbnail_list,
            "Corner style",
            Some("Shape of thumbnails and panels for themes without a corner preference. Terminal uses Square."),
            Some(corner_style.upcast_ref()),
        );
    }
    if let Some(pairs_changed) = pairs_changed {
        append_row(
            &thumbnail_list,
            "RAW + JPEG pairs",
            Some("When both files share the same folder and filename stem."),
            Some(raw_jpeg_pair_picker(connection.clone(), pairs_changed).upcast_ref()),
        );
    }
    let fit_whole_photo = gtk::Switch::new();
    fit_whole_photo.set_valign(gtk::Align::Center);
    fit_whole_photo.set_active(
        saved_bool(
            &connection.borrow(),
            crate::db::THUMBNAIL_FIT_WHOLE_PHOTO_SETTING_KEY,
        )
        .unwrap_or(false),
    );
    {
        let connection = connection.clone();
        let thumbnail_changed = thumbnail_changed.clone();
        let theme_changed = theme_changed.clone();
        fit_whole_photo.connect_active_notify(move |toggle| {
            let state = toggle.is_active();
            crate::window::debug_log(&format!("SETTINGS: fit whole photo switch -> {state}"));
            if let Err(error) = crate::db::set_setting(
                &connection.borrow(),
                crate::db::THUMBNAIL_FIT_WHOLE_PHOTO_SETTING_KEY,
                &state.to_string(),
            ) {
                eprintln!("Could not save thumbnail photo fit: {error}");
                return;
            }
            thumbnail_changed();
            theme_changed();
        });
    }
    append_row(
        &thumbnail_list,
        "Show entire photo in thumbnails",
        Some("Letterbox landscape and portrait photos instead of cropping them to the tile."),
        Some(fit_whole_photo.upcast_ref()),
    );

    let show_file_names = file_names_switch(&connection, &thumbnail_changed);
    append_row(
        &thumbnail_list,
        "Show filenames below thumbnails",
        Some("Display each photo's filename in a single clipped line."),
        Some(show_file_names.upcast_ref()),
    );

    let quality = quality_choice(&connection, &thumbnail_changed);
    append_row(
        &thumbnail_list,
        "Thumbnail quality",
        Some("Larger thumbnails are sharper at big zoom levels but use more disk space. Extra suits a Grid of two or three columns."),
        Some(quality.upcast_ref()),
    );
    let honeycomb_border = gtk::DropDown::from_strings(&[
        "None",
        "2 px",
        "3 px",
        "4 px",
        "5 px *",
        "6 px",
        "7 px",
        "8 px",
        "9 px",
        "10 px",
        "12 px",
        "16 px",
    ]);
    honeycomb_border.set_valign(gtk::Align::Center);
    honeycomb_border.set_tooltip_text(Some(DEFAULT_MARK_HINT));
    let saved = honeycomb::saved_width(&connection.borrow());
    honeycomb_border.set_selected(
        honeycomb::WIDTHS
            .iter()
            .position(|width| *width == saved)
            .unwrap_or(4) as u32,
    );
    {
        let connection = connection.clone();
        let changed = thumbnail_changed.clone();
        honeycomb_border.connect_selected_notify(move |dropdown| {
            let Some(&width) = honeycomb::WIDTHS.get(dropdown.selected() as usize) else {
                return;
            };
            if let Err(error) = honeycomb::save_width(&connection.borrow(), width) {
                eprintln!("Could not save Honeycomb border: {error}");
                return;
            }
            changed();
        });
    }
    append_row(
        &thumbnail_list,
        "Honeycomb border",
        Some("Theme-colored separation between hexagonal photos. None makes photos touch."),
        Some(honeycomb_border.upcast_ref()),
    );
    let roundness = gtk::DropDown::from_strings(&honeycomb::ROUNDNESS.map(|(_, name)| name));
    roundness.set_valign(gtk::Align::Center);
    roundness.set_tooltip_text(Some(DEFAULT_MARK_HINT));
    let saved = honeycomb::saved_roundness(&connection.borrow());
    roundness.set_selected(
        honeycomb::ROUNDNESS
            .iter()
            .position(|(percent, _)| *percent == saved)
            .unwrap_or(0) as u32,
    );
    {
        let connection = connection.clone();
        let changed = thumbnail_changed.clone();
        roundness.connect_selected_notify(move |dropdown| {
            let Some((percent, _)) = honeycomb::ROUNDNESS.get(dropdown.selected() as usize) else {
                return;
            };
            if let Err(error) = honeycomb::save_roundness(&connection.borrow(), *percent) {
                eprintln!("Could not save Honeycomb roundness: {error}");
                return;
            }
            changed();
        });
    }
    append_row(
        &thumbnail_list,
        "Honeycomb roundness",
        Some("How round the corners of hexagonal photos are. Circle makes photos round."),
        Some(roundness.upcast_ref()),
    );
    content.append(&thumbnail_list);

    let effects_heading = gtk::Label::new(Some("Effects"));
    effects_heading.set_halign(gtk::Align::Start);
    effects_heading.set_hexpand(true);
    effects_heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
    effects_heading.add_css_class("settings-section-title");
    content.append(&effects_heading);

    let effects_list = settings_list();
    let zoom_animations = gtk::Switch::new();
    zoom_animations.set_valign(gtk::Align::Center);
    zoom_animations.set_active(crate::db::zoom_animations_enabled(&connection.borrow()));
    {
        let connection = connection.clone();
        zoom_animations.connect_active_notify(move |toggle| {
            let enabled = toggle.is_active();
            if let Err(error) = crate::db::set_setting(
                &connection.borrow(),
                crate::db::ZOOM_ANIMATIONS_ENABLED_SETTING_KEY,
                &enabled.to_string(),
            ) {
                eprintln!("Could not save zoom animation setting: {error}");
                return;
            }
            zoom_animations_changed();
        });
    }
    append_row(
        &effects_list,
        "Zoom transition animations",
        Some("Animate thumbnails when zooming in or out."),
        Some(zoom_animations.upcast_ref()),
    );
    let show_tooltips = tooltips::switch(connection.clone());
    append_row(
        &effects_list,
        "Show tooltips",
        Some("Show hints when you hover over controls and photos."),
        Some(show_tooltips.upcast_ref()),
    );
    let photo_loading = gtk::Switch::new();
    photo_loading.set_valign(gtk::Align::Center);
    photo_loading.set_active(crate::photo_loading::saved(&connection.borrow()));
    {
        let connection = connection.clone();
        photo_loading.connect_active_notify(move |toggle| {
            if let Err(error) = crate::photo_loading::save(&connection.borrow(), toggle.is_active())
            {
                eprintln!("Could not save the loading animation setting: {error}");
            }
        });
    }
    append_row(
        &effects_list,
        "Photo loading animation",
        Some("Show moving dots while a photo loads."),
        Some(photo_loading.upcast_ref()),
    );
    let photostrip = gtk::Switch::new();
    photostrip.set_valign(gtk::Align::Center);
    photostrip.set_active(crate::photostrip::saved(&connection.borrow()));
    {
        let connection = connection.clone();
        photostrip.connect_active_notify(move |toggle| {
            if let Err(error) = crate::photostrip::save(&connection.borrow(), toggle.is_active()) {
                eprintln!("Could not save the photostrip setting: {error}");
            }
        });
    }
    append_row(
        &effects_list,
        "Photostrip",
        Some("Show a row of thumbnails under the open photo (Shift+T)."),
        Some(photostrip.upcast_ref()),
    );
    let scroll_label = gtk::Switch::new();
    scroll_label.set_valign(gtk::Align::Center);
    scroll_label.set_active(crate::window::scroll_label::saved(&connection.borrow()));
    {
        let connection = connection.clone();
        scroll_label.connect_active_notify(move |toggle| {
            let saved = crate::window::scroll_label::save(&connection.borrow(), toggle.is_active());
            if let Err(error) = saved {
                eprintln!("Could not save the scroll label setting: {error}");
            }
        });
    }
    append_row(
        &effects_list,
        "Scroll label",
        Some("Show the date and folder beside the scrollbar while you drag it."),
        Some(scroll_label.upcast_ref()),
    );
    content.append(&effects_list);

    mouse_over::append(&content, &connection);

    let views_list = settings_list();
    let clear_views = gtk::Button::with_label("Clear all saved views");
    clear_views.set_valign(gtk::Align::Center);
    clear_views.connect_clicked(move |_| clear_saved_views());
    append_row(
        &views_list,
        "Saved gallery views",
        Some("Reset the view for every section to Grid."),
        Some(clear_views.upcast_ref()),
    );
    content.append(&views_list);

    scroll_page(content)
}

/// The project's public pages (verified 2026-12-07: repository, releases,
/// issue tracker with issues enabled, MIT licence file, contributors).
pub(crate) const PROJECT_URL: &str = "https://github.com/froggy744/PIC";
pub(crate) const WEBSITE_URL: &str = "https://froggy744.github.io/PIC/";

pub(crate) fn open_link(widget: &impl IsA<gtk::Widget>, url: &str) {
    let parent = widget.root().and_downcast::<gtk::Window>();
    gtk::UriLauncher::new(url).launch(parent.as_ref(), None::<&gio::Cancellable>, |result| {
        if let Err(error) = result {
            eprintln!("Could not open link: {error}");
        }
    });
}

fn about_page() -> gtk::ScrolledWindow {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 16);
    content.add_css_class("settings-page-body");
    content.add_css_class("about-page");
    content.update_property(&[gtk::accessible::Property::Label("About PIC")]);
    {
        let margin = 24;
        content.set_margin_top(margin);
        content.set_margin_bottom(margin);
        content.set_margin_start(margin);
        content.set_margin_end(margin);
    }
    let centred = |text: &str, classes: &[&str]| {
        let label = gtk::Label::new(Some(text));
        label.set_justify(gtk::Justification::Center);
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        for class in classes {
            label.add_css_class(class);
        }
        label
    };

    // Identity: logo, name, tagline, version.
    let identity = gtk::Box::new(gtk::Orientation::Vertical, 4);
    identity.set_halign(gtk::Align::Center);
    // The PIC logo, in the variant that suits the page colour (as on Home).
    let brand = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    brand.set_halign(gtk::Align::Center);
    brand.set_margin_bottom(8);
    let mut logos = Vec::new();
    for (svg, white) in [
        (include_bytes!("../logo/logo-big-SVG.svg").as_slice(), true),
        (
            include_bytes!("../logo/logo-big-PNG-dark.svg").as_slice(),
            false,
        ),
    ] {
        let picture = gtk::Picture::new();
        crate::library_home::set_brand_logo(&picture, svg, 144);
        picture.set_can_shrink(false);
        picture.set_accessible_role(gtk::AccessibleRole::Presentation);
        picture.set_visible(white == libadwaita::StyleManager::default().is_dark());
        brand.append(&picture);
        logos.push((picture.downgrade(), white));
    }
    // Light text means a dark page. Settings sits on the window colour, not
    // the photo page colour Home checks. Checked whenever the page shows,
    // again once its styles settle, and when the system switches between
    // light and dark while Settings is open.
    let pick: Rc<dyn Fn(&gtk::Box)> = Rc::new(move |brand| {
        let text = brand.color();
        let dark = 0.2126 * text.red() + 0.7152 * text.green() + 0.0722 * text.blue() > 0.5;
        for (picture, white) in &logos {
            if let Some(picture) = picture.upgrade() {
                picture.set_visible(*white == dark);
            }
        }
    });
    {
        let pick = pick.clone();
        brand.connect_map(move |brand| {
            pick(brand);
            let pick = pick.clone();
            let brand = brand.downgrade();
            glib::idle_add_local_once(move || {
                if let Some(brand) = brand.upgrade() {
                    pick(&brand);
                }
            });
        });
    }
    {
        let brand = brand.downgrade();
        libadwaita::StyleManager::default().connect_dark_notify(move |_| {
            let pick = pick.clone();
            let brand = brand.clone();
            // After the new colours apply.
            glib::idle_add_local_once(move || {
                if let Some(brand) = brand.upgrade() {
                    pick(&brand);
                }
            });
        });
    }
    // The logo artwork already spells out "Personal Image Catalogue".
    brand.update_property(&[gtk::accessible::Property::Label(
        "PIC — Personal Image Catalogue",
    )]);
    identity.append(&brand);
    identity.append(&centred("Rediscover your photography.", &["dim-label"]));
    let version = gtk::Label::new(Some(&format!(
        "Version {}",
        crate::update_check::current_version()
    )));
    version.set_halign(gtk::Align::Center);
    version.set_margin_top(4);
    version.add_css_class("about-version");
    identity.append(&version);
    content.append(&identity);

    let description = centred(
        "A fast, lightweight, open-source photo manager and editor for Linux. \
         Inspired by Picasa and classic iPhoto, built for today.",
        &[],
    );
    description.set_max_width_chars(72);
    description.set_halign(gtk::Align::Center);
    content.append(&description);

    // The website has its own row: a fourth button beside the project links
    // would widen the Settings window's minimum size.
    let website = gtk::Button::new();
    let website_content = adw::ButtonContent::new();
    website_content.set_icon_name("go-home-symbolic");
    website_content.set_label("froggy744.github.io/PIC");
    website.set_child(Some(&website_content));
    website.add_css_class("pill");
    website.add_css_class("about-link-button");
    website.add_css_class("suggested-action");
    website.set_halign(gtk::Align::Center);
    website.set_tooltip_text(Some(WEBSITE_URL));
    website.update_property(&[gtk::accessible::Property::Label("PIC website")]);
    website.connect_clicked(|button| open_link(button, WEBSITE_URL));
    content.append(&website);

    // Project links.
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_halign(gtk::Align::Center);
    for (icon, label, path) in [
        ("web-browser-symbolic", "GitHub", ""),
        ("package-x-generic-symbolic", "Releases", "/releases"),
        ("dialog-warning-symbolic", "Report issue", "/issues/new"),
    ] {
        let button = gtk::Button::new();
        let inner = adw::ButtonContent::new();
        inner.set_icon_name(icon);
        inner.set_label(label);
        button.set_child(Some(&inner));
        button.add_css_class("pill");
        button.add_css_class("about-link-button");
        let url = format!("{PROJECT_URL}{path}");
        button.set_tooltip_text(Some(&url));
        button.connect_clicked(move |button| open_link(button, &url));
        actions.append(&button);
    }
    content.append(&actions);
    content.append(&update_rows());
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

    // Build information: aligned label/value rows and one copy action.
    let build_title = gtk::Label::new(Some("Build information"));
    build_title.set_xalign(0.0);
    build_title.add_css_class("settings-section-title");
    build_title.set_accessible_role(gtk::AccessibleRole::Heading);
    content.append(&build_title);
    let version_text = crate::update_check::current_version();
    let facts = [
        ("Version", version_text.as_str()),
        ("Build", env!("PIC_BUILD_REVISION")),
        ("Build date", env!("PIC_BUILD_DATE")),
        ("Package", crate::update_check::Package::current().label()),
        ("Architecture", std::env::consts::ARCH),
        ("Framework", "Rust · GTK4 · libadwaita"),
    ];
    let grid = gtk::Grid::new();
    grid.set_row_spacing(4);
    grid.set_column_spacing(16);
    for (row, (caption, value)) in facts.iter().enumerate() {
        let caption = gtk::Label::new(Some(caption));
        caption.set_xalign(0.0);
        caption.set_hexpand(true);
        caption.add_css_class("dim-label");
        let value = gtk::Label::new(Some(value));
        value.set_xalign(1.0);
        value.set_selectable(true);
        value.add_css_class("numeric");
        grid.attach(&caption, 0, row as i32, 1, 1);
        grid.attach(&value, 1, row as i32, 1, 1);
    }
    let copy = gtk::Button::new();
    let copy_content = adw::ButtonContent::new();
    copy_content.set_icon_name("edit-copy-symbolic");
    copy_content.set_label("Copy build information");
    copy.set_child(Some(&copy_content));
    copy.add_css_class("flat");
    copy.set_halign(gtk::Align::End);
    {
        let text = facts
            .iter()
            .map(|(caption, value)| format!("{caption}: {value}"))
            .collect::<Vec<_>>()
            .join("\n");
        let copy_content = copy_content.downgrade();
        copy.connect_clicked(move |button| {
            button.clipboard().set_text(&text);
            if let Some(label) = copy_content.upgrade() {
                label.set_label("Copied");
                let label = label.downgrade();
                glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
                    if let Some(label) = label.upgrade() {
                        label.set_label("Copy build information");
                    }
                });
            }
        });
    }
    let build = gtk::Box::new(gtk::Orientation::Vertical, 8);
    build.add_css_class("about-build");
    build.append(&grid);
    build.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    build.append(&copy);
    content.append(&build);

    // Licence and community.
    let links = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    links.set_halign(gtk::Align::Center);
    let link_items = [
        ("Source code", PROJECT_URL.to_owned()),
        ("MIT licence", format!("{PROJECT_URL}/blob/main/LICENSE")),
        ("Contributors", format!("{PROJECT_URL}/graphs/contributors")),
        ("Issues", format!("{PROJECT_URL}/issues")),
    ];
    for (index, (label, url)) in link_items.iter().enumerate() {
        if index > 0 {
            let dot = gtk::Label::new(Some("·"));
            dot.add_css_class("dim-label");
            links.append(&dot);
        }
        let link = gtk::LinkButton::with_label(url, label);
        link.set_tooltip_text(Some(url));
        links.append(&link);
    }
    content.append(&links);
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

    // Closing line and the independent-project disclaimer.
    let footer = gtk::Box::new(gtk::Orientation::Vertical, 4);
    footer.set_halign(gtk::Align::Center);
    let love = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    love.set_halign(gtk::Align::Center);
    love.append(&gtk::Image::from_icon_name("emote-love-symbolic"));
    love.append(&gtk::Label::new(Some("Built for the love of photography.")));
    footer.append(&love);
    footer.append(&centred("Free · Open source · Local-first", &["dim-label"]));
    footer.append(&centred(
        "Independent project. Not affiliated with Google or Apple.",
        &["dim-label"],
    ));
    content.append(&footer);

    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(640);
    clamp.set_child(Some(&content));
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_child(Some(&clamp));
    scroller
}

/// A Settings page body. The page title is shown by the window's content
/// header (`shell::PAGES`); the body opens with the page's description.
fn page_content(title: &str, subtitle: &str) -> gtk::Box {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 16);
    content.add_css_class("settings-page-body");
    content.set_hexpand(true);
    content.set_margin_top(24);
    content.set_margin_bottom(24);
    content.set_margin_start(24);
    content.set_margin_end(24);
    content.update_property(&[gtk::accessible::Property::Label(title)]);
    let subtitle = gtk::Label::new(Some(subtitle));
    subtitle.set_xalign(0.0);
    subtitle.set_hexpand(true);
    subtitle.set_wrap(true);
    subtitle.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    subtitle.add_css_class("dim-label");
    subtitle.add_css_class("settings-page-description");
    content.append(&subtitle);
    content
}

fn settings_list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.set_hexpand(true);
    list.add_css_class("boxed-list");
    list
}

/// Put `icon` at the start of the list's last row, so an option shows the
/// icon of the control it is about. `None` keeps the space, so titles align.
fn prepend_row_icon(list: &gtk::ListBox, icon: Option<&str>) {
    let Some(row_box) = list
        .last_child()
        .and_downcast::<gtk::ListBoxRow>()
        .and_then(|row| row.child())
        .and_downcast::<gtk::Box>()
    else {
        return;
    };
    let image = gtk::Image::new();
    if let Some(icon) = icon {
        image.set_icon_name(Some(icon));
    }
    image.set_pixel_size(16);
    // Level with the title line, with or without a subtitle below it.
    image.set_valign(gtk::Align::Start);
    image.set_margin_top(1);
    image.add_css_class("settings-row-icon");
    image.set_accessible_role(gtk::AccessibleRole::Presentation);
    row_box.prepend(&image);
}

fn append_row(
    list: &gtk::ListBox,
    title: &str,
    subtitle: Option<&str>,
    action: Option<&gtk::Widget>,
) -> Option<gtk::Label> {
    let row = gtk::ListBoxRow::new();
    row.set_activatable(false);
    let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    box_.set_hexpand(true);
    box_.set_margin_top(12);
    box_.set_margin_bottom(12);
    box_.set_margin_start(12);
    box_.set_margin_end(12);
    let labels = gtk::Box::new(gtk::Orientation::Vertical, 2);
    labels.set_hexpand(true);
    let title = gtk::Label::new(Some(title));
    title.set_xalign(0.0);
    title.set_hexpand(true);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    labels.append(&title);
    let subtitle_label = if let Some(subtitle) = subtitle {
        let subtitle = gtk::Label::new(Some(subtitle));
        subtitle.set_xalign(0.0);
        subtitle.set_hexpand(true);
        subtitle.set_wrap(true);
        subtitle.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        subtitle.set_selectable(true);
        subtitle.add_css_class("dim-label");
        labels.append(&subtitle);
        Some(subtitle)
    } else {
        None
    };
    box_.append(&labels);
    if let Some(action) = action {
        action.set_valign(gtk::Align::Center);
        box_.append(action);
    }
    row.set_child(Some(&box_));
    list.append(&row);
    subtitle_label
}

fn append_empty_state(list: &gtk::ListBox, message: &str, empty: bool) {
    if empty {
        append_row(list, message, None, None);
    }
}

/// A statistics row whose value starts as "…" and is filled in once the
/// measurement behind it finishes.
fn stat_row(list: &gtk::ListBox, name: &str) -> gtk::Label {
    append_row(list, name, Some("…"), None).expect("statistic value row has a value label")
}

fn scroll_page(content: gtk::Box) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new();
    // Vertical scrolling only: horizontal space is whatever the pane has.
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_hexpand(true);
    scroll.set_vexpand(true);
    // Form pages keep a readable line length on wide screens.
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(880);
    clamp.set_tightening_threshold(640);
    clamp.set_child(Some(&content));
    scroll.set_child(Some(&clamp));
    scroll
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn format_count(value: u64) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.bytes().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit as char);
    }
    grouped
}

#[cfg(test)]
mod tests {
    use super::{
        cleanup_result_text, count_library_availability, format_bytes, format_count,
        AvailabilityCount,
    };
    use std::cell::RefCell;

    #[test]
    #[ignore = "requires a GTK display; verifies the real Settings controls"]
    fn the_option_marked_as_default_is_the_one_used_when_nothing_is_saved() {
        use gtk4::{glib, prelude::*};
        fn collect(widget: &gtk4::Widget, chosen: &mut Vec<String>) {
            if let Some(dropdown) = widget.downcast_ref::<gtk4::DropDown>() {
                let item = dropdown.selected_item().and_downcast::<gtk4::StringObject>();
                chosen.push(item.unwrap().string().into());
                return;
            }
            let mut child = widget.first_child();
            while let Some(widget) = child {
                collect(&widget, chosen);
                child = widget.next_sibling();
            }
        }
        libadwaita::init().unwrap();
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")
            .unwrap();
        let corners = super::CornerStyle::saved(&connection).index();
        let connection = std::rc::Rc::new(RefCell::new(connection));
        let nothing = || std::rc::Rc::new(|| {}) as std::rc::Rc<dyn Fn()>;
        let mut chosen = vec![super::CornerStyle::NAMES[corners as usize].to_owned()];
        let pairs = super::raw_jpeg_pair_picker(connection.clone(), nothing());
        collect(pairs.upcast_ref(), &mut chosen);
        let sidebar = super::sidebar_page(
            connection.clone(),
            nothing(),
            std::rc::Rc::new(RefCell::new(glib::WeakRef::new())),
        );
        collect(sidebar.upcast_ref(), &mut chosen);
        let interface =
            super::interface_page(connection, nothing(), nothing(), nothing(), nothing());
        collect(interface.upcast_ref(), &mut chosen);
        assert_eq!(
            chosen,
            [
                "Balanced *",
                "Show both *",
                "Standard *",
                "Standard (320 px) *",
                "5 px *",
                "Standard *",
                "Zoom *",
                "Standard *",
            ]
        );
    }

    #[test]
    fn theme_swatch_reads_colours_followed_by_a_comment() {
        let css = "@define-color ink #1A1A1A;   /* text; selection */\n\
                   @define-color accent_bg_color @ink;\n\
                   @define-color headerbar_bg_color #FFFFFF; /* bars */\n\
                   @define-color window_bg_color #FAFAFA;";
        let expected =
            ["#1A1A1A", "#FFFFFF", "#FAFAFA"].map(|c| gtk4::gdk::RGBA::parse(c).unwrap());
        assert_eq!(super::theme_swatch_colors(css, false), expected);
    }

    #[test]
    fn availability_count_reports_each_page_and_saves_the_totals() {
        let database =
            std::env::temp_dir().join(format!("pic-availability-count-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&database);
        {
            let connection = crate::db::open(&database).unwrap();
            for index in 0..600 {
                let path = format!("/photos/{index}.jpg");
                crate::db::upsert_photo(
                    &connection,
                    std::path::Path::new(&path),
                    None,
                    &Default::default(),
                )
                .unwrap();
            }
        }
        let reports = RefCell::new(Vec::new());
        // Every third photo is "offline".
        count_library_availability(
            &database,
            |path| {
                let number: u32 = path
                    .trim_start_matches("/photos/")
                    .trim_end_matches(".jpg")
                    .parse()
                    .unwrap();
                number % 3 != 0
            },
            |count| reports.borrow_mut().push(count),
        );
        let reports = reports.into_inner();
        assert_eq!(
            reports[0],
            AvailabilityCount::Progress {
                available: 341,
                unavailable: 171
            },
            "first page of 512"
        );
        let Some(AvailabilityCount::Done {
            available,
            unavailable,
            ..
        }) = reports.last().cloned()
        else {
            panic!("count did not finish: {reports:?}");
        };
        assert_eq!((available, unavailable), (400, 200));
        let connection = crate::db::open_existing(&database).unwrap();
        assert_eq!(
            crate::db::setting(&connection, crate::db::LIBRARY_AVAILABLE_SETTING_KEY)
                .unwrap()
                .as_deref(),
            Some("400")
        );
        assert_eq!(
            crate::db::setting(&connection, crate::db::LIBRARY_UNAVAILABLE_SETTING_KEY)
                .unwrap()
                .as_deref(),
            Some("200")
        );
        drop(connection);
        let _ = std::fs::remove_file(&database);
    }

    #[test]
    fn availability_count_reports_a_missing_library_as_failed() {
        let reports = RefCell::new(Vec::new());
        count_library_availability(
            std::path::Path::new("/nonexistent/pic-library.db"),
            |_| true,
            |count| reports.borrow_mut().push(count),
        );
        assert!(matches!(
            reports.into_inner().as_slice(),
            [AvailabilityCount::Failed(_)]
        ));
    }

    #[test]
    fn byte_sizes_are_human_readable() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
    }

    #[test]
    fn counts_use_thousands_separators() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1_000), "1,000");
        assert_eq!(format_count(66_037), "66,037");
        assert_eq!(format_count(71_867_123), "71,867,123");
    }

    #[test]
    fn cleanup_results_are_reported_as_a_receipt() {
        use crate::thumbnail::CacheCleanup;

        assert_eq!(
            cleanup_result_text(&CacheCleanup {
                valid: 66_037,
                removed: 5_830,
                bytes_freed: 84_300_000,
            }),
            "Removed 5,830 unused thumbnails · Freed 80.4 MB"
        );
        assert_eq!(
            cleanup_result_text(&CacheCleanup {
                valid: 1,
                removed: 1,
                bytes_freed: 1_048_576,
            }),
            "Removed 1 unused thumbnail · Freed 1.0 MB"
        );
        assert_eq!(
            cleanup_result_text(&CacheCleanup {
                valid: 66_037,
                removed: 0,
                bytes_freed: 0,
            }),
            "No unused thumbnails"
        );
    }

    #[test]
    fn album_view_style_defaults_and_migrates_the_bookshelf_toggle() {
        use super::*;

        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        assert_eq!(album_view_style(&connection), AlbumViewStyle::Default);

        crate::db::set_setting(&connection, BOOKSHELF_SETTING_KEY, "true").unwrap();
        assert_eq!(album_view_style(&connection), AlbumViewStyle::Bookshelf);

        set_album_view_style(&connection, AlbumViewStyle::AlbumCovers).unwrap();
        assert_eq!(album_view_style(&connection), AlbumViewStyle::AlbumCovers);
        assert_eq!(
            crate::db::setting(&connection, ALBUM_VIEW_STYLE_SETTING_KEY)
                .unwrap()
                .as_deref(),
            Some("album-covers"),
        );

        set_album_view_style(&connection, AlbumViewStyle::Default).unwrap();
        assert_eq!(album_view_style(&connection), AlbumViewStyle::Default);
    }

    #[test]
    fn album_appearance_migrates_existing_styles_to_independent_options() {
        use super::*;

        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();

        crate::db::set_setting(&connection, ALBUM_VIEW_STYLE_SETTING_KEY, "bookshelf").unwrap();
        assert_eq!(
            album_appearance(&connection),
            AlbumAppearance {
                bookshelf_enabled: true,
                covers_enabled: true,
                cover_index: 0,
            }
        );

        crate::db::set_setting(&connection, ALBUM_VIEW_STYLE_SETTING_KEY, "album-covers").unwrap();
        assert_eq!(
            album_appearance(&connection),
            AlbumAppearance {
                bookshelf_enabled: false,
                covers_enabled: true,
                cover_index: 0,
            }
        );
    }

    #[test]
    fn bookshelf_and_covers_can_be_changed_independently() {
        use super::*;

        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();

        set_bookshelf_enabled(&connection, true).unwrap();
        set_covers_enabled(&connection, false).unwrap();
        assert_eq!(
            album_appearance(&connection),
            AlbumAppearance {
                bookshelf_enabled: true,
                covers_enabled: false,
                cover_index: 0,
            }
        );

        set_bookshelf_enabled(&connection, false).unwrap();
        set_covers_enabled(&connection, true).unwrap();
        assert_eq!(
            album_appearance(&connection),
            AlbumAppearance {
                bookshelf_enabled: false,
                covers_enabled: true,
                cover_index: 0,
            }
        );
    }

    fn test_background_ids() -> Vec<String> {
        ["a", "b", "c", "darkwood"].map(String::from).to_vec()
    }

    #[test]
    fn next_bookshelf_background_wraps_without_changing_appearance_flags() {
        use super::*;

        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();

        let ids = test_background_ids();
        crate::db::set_setting(&connection, ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY, "a").unwrap();
        set_bookshelf_enabled(&connection, false).unwrap();
        set_covers_enabled(&connection, true).unwrap();

        assert_eq!(next_bookshelf_background(&connection, &ids).unwrap(), "b");
        let appearance = album_appearance(&connection);
        assert!(!appearance.bookshelf_enabled);
        assert!(appearance.covers_enabled);
        assert_eq!(next_bookshelf_background(&connection, &ids).unwrap(), "c");
        assert_eq!(
            next_bookshelf_background(&connection, &ids).unwrap(),
            "darkwood"
        );
        assert_eq!(next_bookshelf_background(&connection, &ids).unwrap(), "a");
    }

    #[test]
    fn reset_bookshelf_theme_preserves_other_appearance_settings() {
        use super::*;

        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        set_bookshelf_enabled(&connection, false).unwrap();
        set_covers_enabled(&connection, true).unwrap();
        crate::db::set_setting(&connection, ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY, "3").unwrap();
        crate::db::set_setting(&connection, ALBUM_COVER_FRAME_SETTING_KEY, "2").unwrap();
        crate::db::set_setting(&connection, ALBUM_BOOKSHELF_COVER_FRAME_SETTING_KEY, "3").unwrap();

        reset_bookshelf_theme(&connection).unwrap();

        assert_eq!(
            crate::db::setting(&connection, ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY).unwrap(),
            crate::albums_view::default_bookshelf_background_id()
        );
        let appearance = album_appearance(&connection);
        assert!(!appearance.bookshelf_enabled);
        assert!(appearance.covers_enabled);
        assert_eq!(appearance.cover_index, 2);
        assert_eq!(
            bookshelf_cover_index(&connection),
            crate::albums_view::default_bookshelf_cover_index()
        );
        let ids = test_background_ids();
        crate::db::set_setting(
            &connection,
            ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY,
            "darkwood",
        )
        .unwrap();
        assert_eq!(next_bookshelf_background(&connection, &ids).unwrap(), "a");
    }

    #[test]
    fn bookshelf_and_global_cover_indexes_advance_independently() {
        use super::*;

        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();

        let shelf_default = crate::albums_view::default_bookshelf_cover_index();
        let frame_count = crate::albums_view::album_cover_theme_count();
        let shelf_next = (shelf_default + 1) % frame_count;
        assert!(!album_appearance(&connection).covers_enabled);
        assert_eq!(
            next_bookshelf_covers(&connection, frame_count).unwrap(),
            shelf_next
        );
        assert_eq!(bookshelf_cover_index(&connection), shelf_next);
        assert_eq!(album_appearance(&connection).cover_index, 0);
        assert!(!album_appearance(&connection).covers_enabled);

        assert_eq!(next_album_covers(&connection, 3).unwrap(), 1);
        let appearance = album_appearance(&connection);
        assert!(appearance.covers_enabled);
        assert_eq!(appearance.cover_index, 1);
        assert_eq!(next_album_covers(&connection, 3).unwrap(), 2);
        assert_eq!(next_album_covers(&connection, 3).unwrap(), 0);

        assert_eq!(
            next_bookshelf_covers(&connection, frame_count).unwrap(),
            (shelf_next + 1) % frame_count
        );
        assert_eq!(
            next_bookshelf_covers(&connection, frame_count).unwrap(),
            (shelf_next + 2) % frame_count
        );
        assert_eq!(album_appearance(&connection).cover_index, 0);

        assert!(next_album_covers(&connection, 0).is_err());
        assert!(next_bookshelf_covers(&connection, 0).is_err());
    }

    #[test]
    fn disabling_all_themes_preserves_the_selected_designs() {
        use super::*;

        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();

        set_bookshelf_enabled(&connection, true).unwrap();
        set_covers_enabled(&connection, true).unwrap();
        let selected_background =
            next_bookshelf_background(&connection, &test_background_ids()).unwrap();
        next_album_covers(&connection, 4).unwrap();
        disable_all_album_themes(&connection).unwrap();

        assert_eq!(
            album_appearance(&connection),
            AlbumAppearance {
                bookshelf_enabled: false,
                covers_enabled: false,
                cover_index: 1,
            }
        );
        assert_eq!(
            crate::db::setting(&connection, ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY).unwrap(),
            Some(selected_background)
        );
    }

    #[test]
    fn resetting_all_themes_clears_every_custom_choice() {
        use super::*;

        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 CREATE TABLE albums (
                   id INTEGER PRIMARY KEY,
                   name TEXT NOT NULL,
                   created_at INTEGER NOT NULL,
                   cover_frame TEXT,
                   cover_photo_id INTEGER
                 );
                 INSERT INTO albums (id, name, created_at, cover_frame, cover_photo_id)
                 VALUES (1, 'Styled', 0, 'vintage/blue-frame.png', 4);",
            )
            .unwrap();

        set_bookshelf_enabled(&connection, true).unwrap();
        set_covers_enabled(&connection, true).unwrap();
        next_bookshelf_background(&connection, &test_background_ids()).unwrap();
        next_album_covers(&connection, 4).unwrap();
        set_album_view_style(&connection, AlbumViewStyle::Bookshelf).unwrap();
        crate::db::set_setting(&connection, BOOKSHELF_SETTING_KEY, "true").unwrap();

        reset_all_album_themes(&connection).unwrap();

        assert_eq!(album_appearance(&connection), AlbumAppearance::default());
        assert_eq!(album_view_style(&connection), AlbumViewStyle::Default);
        for key in [
            ALBUM_BOOKSHELF_ENABLED_SETTING_KEY,
            ALBUM_COVERS_ENABLED_SETTING_KEY,
            ALBUM_BOOKSHELF_BACKGROUND_SETTING_KEY,
            ALBUM_COVER_FRAME_SETTING_KEY,
            ALBUM_VIEW_STYLE_SETTING_KEY,
            BOOKSHELF_SETTING_KEY,
        ] {
            assert_eq!(crate::db::setting(&connection, key).unwrap(), None, "{key}");
        }
        assert_eq!(
            connection
                .query_row("SELECT cover_frame FROM albums WHERE id = 1", [], |row| {
                    row.get::<_, Option<String>>(0)
                })
                .unwrap(),
            None
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT cover_photo_id FROM albums WHERE id = 1",
                    [],
                    |row| { row.get::<_, Option<i64>>(0) }
                )
                .unwrap(),
            None
        );
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn album_appearance_controls_persist_and_notify() {
        use super::*;

        fn find_controls(
            widget: &gtk::Widget,
            switches: &mut Vec<gtk::Switch>,
            buttons: &mut Vec<gtk::Button>,
        ) {
            if let Some(switch) = widget.downcast_ref::<gtk::Switch>() {
                switches.push(switch.clone());
            }
            if let Some(button) = widget.downcast_ref::<gtk::Button>() {
                buttons.push(button.clone());
            }
            let mut child = widget.first_child();
            while let Some(widget) = child {
                find_controls(&widget, switches, buttons);
                child = widget.next_sibling();
            }
        }

        gtk::init().unwrap();
        let path = std::env::temp_dir().join(format!(
            "pic-bookshelf-setting-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let connection = Rc::new(RefCell::new(Connection::open(&path).unwrap()));
        connection
            .borrow()
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 CREATE TABLE IF NOT EXISTS albums (
                   id INTEGER PRIMARY KEY,
                   name TEXT NOT NULL,
                   created_at INTEGER NOT NULL,
                   cover_frame TEXT,
                   cover_photo_id INTEGER
                 );",
            )
            .unwrap();
        let notified = Rc::new(Cell::new(0));
        let notified_for_callback = notified.clone();
        let animation_notified = Rc::new(Cell::new(0));
        let animation_notified_for_callback = animation_notified.clone();
        let page = interface_page(
            connection.clone(),
            Rc::new(move || notified_for_callback.set(notified_for_callback.get() + 1)),
            Rc::new(|| {}),
            Rc::new(move || {
                animation_notified_for_callback.set(animation_notified_for_callback.get() + 1)
            }),
            Rc::new(|| {}),
        );
        let mut switches = Vec::new();
        let mut buttons = Vec::new();
        find_controls(page.upcast_ref(), &mut switches, &mut buttons);
        assert_eq!(
            buttons
                .iter()
                .filter_map(|button| button.label())
                .collect::<Vec<_>>(),
            [
                "Next background",
                "Next Album covers",
                "Disable all themes",
                "Reset all theme settings",
            ],
        );
        // Switch order: three thumbnail toggles, zoom animations, tooltips, then
        // bookshelf and album covers at the end.
        assert_eq!(switches.len(), 7);
        assert!(switches[3].is_active());
        switches[3].set_active(false);
        assert_eq!(animation_notified.get(), 1);
        assert!(!crate::db::zoom_animations_enabled(&connection.borrow()));
        let album_switches = &switches[switches.len() - 2..];
        assert_eq!(album_switches.len(), 2);
        assert!(!album_switches[0].is_active());
        assert!(!album_switches[1].is_active());

        album_switches[1].set_active(true);
        assert_eq!(notified.get(), 1);
        buttons[0].emit_clicked();
        assert_eq!(notified.get(), 2);
        assert!(album_switches[0].is_active());
        assert_eq!(
            album_appearance(&connection.borrow()),
            AlbumAppearance {
                bookshelf_enabled: true,
                covers_enabled: true,
                cover_index: 0,
            }
        );
        buttons[1].emit_clicked();
        assert_eq!(notified.get(), 3);
        assert_eq!(
            album_appearance(&connection.borrow()),
            AlbumAppearance {
                bookshelf_enabled: true,
                covers_enabled: true,
                cover_index: 1,
            }
        );
        buttons[2].emit_clicked();
        assert_eq!(notified.get(), 4);
        assert!(!buttons[2].is_sensitive());

        buttons[3].emit_clicked();
        assert_eq!(notified.get(), 5);
        assert!(!album_switches[0].is_active());
        assert!(!album_switches[1].is_active());
        assert_eq!(
            album_appearance(&connection.borrow()),
            AlbumAppearance::default()
        );
        drop(page);
        drop(connection);

        let reopened = Connection::open(&path).unwrap();
        assert_eq!(album_appearance(&reopened), AlbumAppearance::default());
        drop(reopened);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn interface_clear_saved_views_invokes_only_the_reset_callback() {
        use super::*;
        fn find_reset(widget: &gtk::Widget) -> Option<gtk::Button> {
            if let Some(button) = widget.downcast_ref::<gtk::Button>() {
                if button.label().as_deref() == Some("Clear all saved views") {
                    return Some(button.clone());
                }
            }
            let mut child = widget.first_child();
            while let Some(widget) = child {
                if let Some(button) = find_reset(&widget) {
                    return Some(button);
                }
                child = widget.next_sibling();
            }
            None
        }
        gtk::init().unwrap();
        let connection = Rc::new(RefCell::new(Connection::open_in_memory().unwrap()));
        connection
            .borrow()
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        crate::db::set_setting(&connection.borrow(), "grid-thumbnail-size", "219").unwrap();
        let resets = Rc::new(Cell::new(0));
        let resets_for_callback = resets.clone();
        let page = interface_page(
            connection.clone(),
            Rc::new(|| panic!("reset changed theme settings")),
            Rc::new(|| panic!("reset changed thumbnails")),
            Rc::new(|| panic!("reset changed animations")),
            Rc::new(move || resets_for_callback.set(resets_for_callback.get() + 1)),
        );
        find_reset(page.upcast_ref())
            .expect("Interface reset button missing")
            .emit_clicked();
        assert_eq!(resets.get(), 1);
        assert_eq!(
            crate::db::setting(&connection.borrow(), "grid-thumbnail-size")
                .unwrap()
                .as_deref(),
            Some("219")
        );
    }

    #[test]
    fn album_layout_persists_separately_from_bookshelf_appearance() {
        use super::*;
        use rusqlite::Connection;
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        assert_eq!(album_layout(&connection), AlbumLayout::Grid);
        set_bookshelf_enabled(&connection, true).unwrap();
        assert_eq!(album_layout(&connection), AlbumLayout::Bookshelf);
        set_album_layout(&connection, AlbumLayout::CoverFlow).unwrap();
        assert_eq!(album_layout(&connection), AlbumLayout::CoverFlow);
        assert!(album_appearance(&connection).bookshelf_enabled);
    }
}
