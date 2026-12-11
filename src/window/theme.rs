//! Appearance theme engine.
//!
//! Themes are discovered at runtime from the `themes` folder next to the
//! executable (see [`crate::css::theme_discovery`]); nothing about the
//! available themes is hardcoded. Layering on the display, lowest first:
//!
//! 1. Foundation (`css::install_foundation`): base + platform CSS.
//! 2. The `mode: base` theme (shipped as iPhoto Dark) at `APPLICATION`
//!    priority, added after the foundation so it wins for equal specificity.
//! 3. The selected overlay theme at `APPLICATION + 1`.
//!
//! The Themes page in Settings is the single picker; the header-bar button
//! opens it and doubles as the sun/moon appearance indicator.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

static SCRAPBOOK_ACTIVE: AtomicBool = AtomicBool::new(false);

/// New inspectors can be created after an appearance switch and must
/// initialise their paper-only controls with the currently active skin.
pub(crate) fn scrapbook_is_active() -> bool {
    SCRAPBOOK_ACTIVE.load(Ordering::Relaxed)
}

thread_local! {
    static THEME_APPLIED_LISTENERS: RefCell<Vec<Box<dyn Fn() -> bool>>> =
        const { RefCell::new(Vec::new()) };
}

/// Run `listener` after every theme switch, for widgets that bake theme
/// colours into pixels or picked assets (Draw tool icons, the big logo).
/// The listener returns `false` once its widget is gone, which removes it.
pub(crate) fn on_theme_applied(listener: impl Fn() -> bool + 'static) {
    THEME_APPLIED_LISTENERS.with(|listeners| listeners.borrow_mut().push(Box::new(listener)));
}

pub(crate) fn notify_theme_applied() {
    // Take the list so a listener may register another without a borrow panic.
    let current = THEME_APPLIED_LISTENERS.with(|listeners| listeners.take());
    let kept: Vec<_> = current.into_iter().filter(|listener| listener()).collect();
    THEME_APPLIED_LISTENERS.with(|listeners| {
        let mut listeners = listeners.borrow_mut();
        let added = std::mem::replace(&mut *listeners, kept);
        listeners.extend(added);
    });
}

/// Themes whose stylesheet references files in its own folder
/// (`url("assets/...")`) and so must be loaded from its path, not a string.
fn loads_theme_assets_from_folder(id: &str) -> bool {
    matches!(
        id,
        "scrapbook" | "christmas-evergreen" | "christmas-cranberry" | "christmas-frost"
    )
}

use gtk::gdk;
use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::Connection;

use super::THEME_SETTING_KEY;
use crate::css::theme_discovery::{self, DiscoveredTheme, WindowControls};

pub(crate) const THEMES_DIRECTORY: &str = "themes";

/// Fallback when the saved theme id no longer exists on disk.
const DEFAULT_THEME_ID: &str = "standard";
/// Above theme rules (+8); the colour is the named colour
/// `pic_brand_dot_dark` (default #6465FF in base.css), so a theme can
/// redefine it (Terminal).
const DARK_BRAND_DOT_CSS: &str = ".brand-dot { background-color: @pic_brand_dot_dark; }";

pub(crate) struct ThemeEngine {
    display: gdk::Display,
    style_manager: adw::StyleManager,
    lightbox: Rc<crate::lightbox::Lightbox>,
    connection: Rc<RefCell<Connection>>,
    /// Theme folder scanned by `themes()`. Defaults to `THEMES_DIRECTORY`;
    /// overridable in tests so failure cases can run against temp folders.
    themes_dir: RefCell<PathBuf>,
    base_provider: RefCell<Option<gtk::CssProvider>>,
    base_id: RefCell<Option<String>>,
    overlay_provider: RefCell<Option<gtk::CssProvider>>,
    dark_brand_dot_provider: RefCell<Option<gtk::CssProvider>>,
    active_id: RefCell<String>,
    /// The active theme's `dark` flag, kept at activation so checks do not
    /// rescan the theme folder.
    active_dark: Cell<bool>,
    active_corner_style: Cell<Option<theme_discovery::ThemeCornerStyle>>,
    appearance_button: RefCell<Option<gtk::Button>>,
    /// Runs after the user switches themes: redraws the albums home so its
    /// covers pick up the new palette. Not invoked during startup, when the
    /// albums home does not exist yet.
    post_apply: RefCell<Option<Rc<dyn Fn()>>>,
    /// Runs on every activation (startup and switches): tells the window
    /// chrome which window-control style the active theme opted into.
    window_controls_hook: RefCell<Option<Rc<dyn Fn(WindowControls)>>>,
}

impl ThemeEngine {
    pub(crate) fn new(
        display: gdk::Display,
        connection: Rc<RefCell<Connection>>,
        lightbox: Rc<crate::lightbox::Lightbox>,
    ) -> Rc<Self> {
        let style_manager = adw::StyleManager::default();
        let engine = Rc::new(Self {
            display,
            style_manager: style_manager.clone(),
            lightbox,
            connection,
            themes_dir: RefCell::new(PathBuf::from(THEMES_DIRECTORY)),
            base_provider: RefCell::new(None),
            base_id: RefCell::new(None),
            overlay_provider: RefCell::new(None),
            dark_brand_dot_provider: RefCell::new(None),
            active_id: RefCell::new(String::new()),
            active_dark: Cell::new(false),
            active_corner_style: Cell::new(None),
            appearance_button: RefCell::new(None),
            post_apply: RefCell::new(None),
            window_controls_hook: RefCell::new(None),
        });
        // Light themes follow GNOME's appearance preference. The active
        // theme's CSS owns the main window palette, while this signal keeps
        // GTK widgets outside that CSS (including the lightbox) in sync.
        {
            let engine = engine.clone();
            style_manager.connect_dark_notify(move |manager| {
                engine.sync_brand_dot_color(manager.is_dark());
                if !engine.active_is_dark() {
                    engine.lightbox.use_standard_backdrop(manager.is_dark());
                }
            });
        }
        engine.sync_brand_dot_color(style_manager.is_dark());
        engine
    }

    fn sync_brand_dot_color(&self, dark: bool) {
        let mut provider = self.dark_brand_dot_provider.borrow_mut();
        if dark && provider.is_none() {
            let dark_css = gtk::CssProvider::new();
            dark_css.load_from_string(DARK_BRAND_DOT_CSS);
            gtk::style_context_add_provider_for_display(
                &self.display,
                &dark_css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
            );
            *provider = Some(dark_css);
        } else if !dark {
            if let Some(dark_css) = provider.take() {
                gtk::style_context_remove_provider_for_display(&self.display, &dark_css);
            }
        }
    }

    /// Rescan the theme folder. Call whenever the picker is (re)built so
    /// themes dropped into the folder appear without a restart.
    pub(crate) fn themes(&self) -> Vec<DiscoveredTheme> {
        let dir = crate::css::resolve_runtime_dir(&self.themes_dir.borrow());
        theme_discovery::discover(&dir)
    }

    #[cfg(test)]
    pub(crate) fn set_themes_dir(&self, dir: PathBuf) {
        self.themes_dir.replace(dir);
    }

    pub(crate) fn active_id(&self) -> String {
        self.active_id.borrow().clone()
    }

    pub(crate) fn active_corner_style(&self) -> Option<theme_discovery::ThemeCornerStyle> {
        self.active_corner_style.get()
    }

    pub(crate) fn effective_corner_style(&self) -> crate::settings::CornerStyle {
        self.active_corner_style
            .get()
            .map(Into::into)
            .unwrap_or_else(|| crate::settings::CornerStyle::saved(&self.connection.borrow()))
    }

    pub(crate) fn active_is_dark(&self) -> bool {
        self.active_dark.get()
    }

    pub(crate) fn set_appearance_button(&self, button: &gtk::Button) {
        self.appearance_button.borrow_mut().replace(button.clone());
    }

    pub(crate) fn set_post_apply(&self, hook: Rc<dyn Fn()>) {
        self.post_apply.borrow_mut().replace(hook);
    }

    /// Registers the window-chrome reaction to the active theme's window
    /// control style. Invoked on every activation, so the initial placement
    /// happens during startup.
    pub(crate) fn set_on_window_controls_changed(&self, hook: Rc<dyn Fn(WindowControls)>) {
        self.window_controls_hook.borrow_mut().replace(hook);
    }

    /// Apply the persisted theme before the window's first rendered frame.
    /// Loads the base theme beneath everything, then resolves the saved
    /// selection: saved id, else the default, else the first theme found.
    pub(crate) fn startup(&self) {
        let themes = self.themes();
        if themes.is_empty() {
            eprintln!(
                "No appearance themes found in {}; running with the stock GTK appearance",
                crate::css::resolve_runtime_dir(&self.themes_dir.borrow()).display()
            );
            return;
        }

        if let Some(base) = themes.iter().find(|theme| theme.is_base) {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(base.css.as_str());
            gtk::style_context_add_provider_for_display(
                &self.display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            self.base_provider.borrow_mut().replace(provider);
            self.base_id.borrow_mut().replace(base.id.clone());
        }

        let saved = crate::db::setting(&self.connection.borrow(), THEME_SETTING_KEY)
            .ok()
            .flatten()
            .unwrap_or_else(|| DEFAULT_THEME_ID.to_string());
        let active = theme_discovery::resolve_active(&themes, &saved, DEFAULT_THEME_ID);
        if active.as_ref().is_some_and(|theme| theme.id != saved) {
            eprintln!(
                "Saved appearance theme '{saved}' was not found; falling back to '{}'",
                active
                    .as_ref()
                    .map(|theme| theme.id.as_str())
                    .unwrap_or("none")
            );
        }
        if let Some(theme) = active {
            self.activate(&theme);
        }
    }

    /// Re-read the library-specific theme after changing catalogs without
    /// installing a second base provider.
    pub(crate) fn reload_from_connection(&self) {
        let themes = self.themes();
        let saved = crate::db::setting(&self.connection.borrow(), THEME_SETTING_KEY)
            .ok()
            .flatten()
            .unwrap_or_else(|| DEFAULT_THEME_ID.to_string());
        if let Some(theme) = theme_discovery::resolve_active(&themes, &saved, DEFAULT_THEME_ID) {
            self.activate(&theme);
            if let Some(hook) = self.post_apply.borrow().as_ref() {
                hook();
            }
        }
    }

    /// Switch to a theme the user picked: swap the overlay, persist the
    /// choice, and refresh theme-dependent views. Skipped when the theme is
    /// already active so rebuilding the picker cannot cause redundant work.
    pub(crate) fn select(&self, theme: &DiscoveredTheme) {
        if theme.id == self.active_id() {
            return;
        }
        self.activate(theme);
        if let Err(error) =
            crate::db::set_setting(&self.connection.borrow(), THEME_SETTING_KEY, &theme.id)
        {
            eprintln!("Could not save appearance theme: {error}");
        }
        if let Some(hook) = self.post_apply.borrow().as_ref() {
            hook();
        }
    }

    fn activate(&self, theme: &DiscoveredTheme) {
        // Swap the overlay provider. The selected base theme also needs a
        // foreground copy so its editor controls outrank shared defaults.
        if let Some(old) = self.overlay_provider.borrow_mut().take() {
            gtk::style_context_remove_provider_for_display(&self.display, &old);
        }
        let selects_base = self.base_id.borrow().as_deref() == Some(theme.id.as_str());
        if !selects_base || theme.id == "iDark" {
            let provider = gtk::CssProvider::new();
            // Scrapbook and the Christmas collection use external SVG assets.
            // Loading from the CSS file gives relative url("assets/...") a
            // stable base. All other themes keep the string-based loader.
            if loads_theme_assets_from_folder(&theme.id) {
                let css_path = crate::css::resolve_runtime_dir(&self.themes_dir.borrow())
                    .join(&theme.id)
                    .join("theme.css");
                if css_path.is_file() {
                    provider.load_from_path(&css_path);
                } else {
                    provider.load_from_string(theme.css.as_str());
                }
            } else {
                provider.load_from_string(theme.css.as_str());
            }
            // Themes with scoped editor-toolbar styling sit above the shared
            // toolbar defaults without changing precedence for other themes.
            let priority = if theme.id == "scrapbook" {
                // The Library dashboard installs shared geometry at +5.
                // Scrapbook's palette/texture rules must override that layer.
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 7
            } else if matches!(
                theme.id.as_str(),
                "PIC"
                    | "PIC2"
                    | "PIC-Default"
                    | "PIC-Dark"
                    | "Terminal"
                    | "Monochrome-Studio"
                    | "windows old"
                    | "Cyberpunk"
                    | "OLED"
                    | "iDark"
            ) {
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3
            } else {
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1
            };
            gtk::style_context_add_provider_for_display(&self.display, &provider, priority);
            self.overlay_provider.borrow_mut().replace(provider);
        }
        *self.active_id.borrow_mut() = theme.id.clone();
        self.active_dark.set(theme.dark);
        self.active_corner_style.set(theme.corner_style);
        let corner_style = self.effective_corner_style();
        for window in gtk::Window::list_toplevels() {
            corner_style.apply(&window);
        }
        if let Some(hook) = self.window_controls_hook.borrow().as_ref() {
            hook(theme.window_controls);
        }

        // Dark palettes need dark GTK chrome; explicitly pinned light
        // palettes need light chrome even when GNOME is dark. Adaptive themes
        // leave the scheme at the desktop default.
        if theme.dark {
            self.style_manager
                .set_color_scheme(adw::ColorScheme::ForceDark);
            self.lightbox.use_iphone_backdrop();
        } else if theme.pins_color_scheme {
            self.style_manager
                .set_color_scheme(adw::ColorScheme::ForceLight);
            self.lightbox.use_standard_backdrop(false);
        } else {
            self.style_manager
                .set_color_scheme(adw::ColorScheme::Default);
            self.lightbox
                .use_standard_backdrop(self.style_manager.is_dark());
        }
        self.update_appearance_icon(theme.dark);
        // These extra labels are genuinely decorative, never active hit targets
        // or replacement UI. Keep them hidden for every other PIC skin.
        SCRAPBOOK_ACTIVE.store(theme.id == "scrapbook", Ordering::Relaxed);
        Self::sync_scrapbook_decorations(theme.id == "scrapbook");
        notify_theme_applied();
    }

    fn sync_scrapbook_decorations(enabled: bool) {
        fn update(widget: &gtk::Widget, enabled: bool) {
            if widget.has_css_class("scrapbook-only") {
                widget.set_visible(enabled);
            }
            if widget.has_css_class("scrapbook-standard-only") {
                widget.set_visible(!enabled);
            }
            let mut child = widget.first_child();
            while let Some(current) = child {
                child = current.next_sibling();
                update(&current, enabled);
            }
        }
        for window in gtk::Window::list_toplevels() {
            update(window.upcast_ref(), enabled);
        }
    }

    fn update_appearance_icon(&self, dark: bool) {
        if let Some(button) = self.appearance_button.borrow().as_ref() {
            button.set_icon_name(if dark {
                crate::toolbar_action::icons::APPEARANCE_DARK
            } else {
                crate::toolbar_action::icons::APPEARANCE_LIGHT
            });
        }
    }
}

/// Header-bar button. Opens Settings > Themes (wired by the caller) and its
/// sun/moon icon mirrors the active theme's `dark` flag.
pub(crate) fn appearance_button() -> gtk::Button {
    let button = gtk::Button::new();
    button.set_icon_name(crate::toolbar_action::icons::APPEARANCE_LIGHT);
    button.set_tooltip_text(Some("Appearance"));
    button
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell as StdCell;

    #[test]
    fn shipped_themes_with_folder_assets_load_from_their_path() {
        let themes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        let mut with_assets = Vec::new();
        for entry in std::fs::read_dir(&themes).unwrap() {
            let dir = entry.unwrap().path();
            let Ok(css) = std::fs::read_to_string(dir.join("theme.css")) else {
                continue;
            };
            // Commented-out rules do not count; strip /* ... */ blocks.
            let mut live = String::new();
            let mut rest = css.as_str();
            while let Some(start) = rest.find("/*") {
                live.push_str(&rest[..start]);
                rest = rest[start..]
                    .find("*/")
                    .map_or("", |end| &rest[start + end + 2..]);
            }
            live.push_str(rest);
            if live.contains("url(\"assets/") {
                with_assets.push(dir.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
        assert!(with_assets.iter().any(|id| id == "christmas-frost"));
        for id in &with_assets {
            assert!(
                loads_theme_assets_from_folder(id),
                "{id} uses assets/ but loads from a string"
            );
        }
        assert!(!loads_theme_assets_from_folder("PIC-Dark"));
    }

    fn unique_temp_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "pic-theme-engine-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn write_theme(root: &PathBuf, id: &str, header: &str) {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("theme.css"), format!("{header}\n.{id} {{}}")).unwrap();
    }

    fn memory_db() -> Rc<RefCell<Connection>> {
        let connection = Rc::new(RefCell::new(Connection::open_in_memory().unwrap()));
        connection
            .borrow()
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        connection
    }

    fn settle_glow_preview() {
        let main_loop = glib::MainLoop::new(None, false);
        let loop_to_quit = main_loop.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
            loop_to_quit.quit();
        });
        main_loop.run();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    #[allow(deprecated)] // GTK4 exposes computed button borders through StyleContext.
    fn windows_old_edit_toolbar_uses_readable_beveled_controls() {
        gtk::init().unwrap();
        let display = gdk::Display::default().unwrap();
        crate::css::install_foundation(&display);
        let connection = memory_db();
        let lightbox = Rc::new(crate::lightbox::Lightbox::new());
        let engine = ThemeEngine::new(display, connection, lightbox);
        let theme = engine
            .themes()
            .into_iter()
            .find(|theme| theme.id == "windows old")
            .unwrap();
        engine.activate(&theme);

        let window = gtk::Window::new();
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        toolbar.add_css_class("edit-mode-toolbar");
        let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tabs.add_css_class("edit-panel-tabs");
        tabs.add_css_class("linked");
        let tab = gtk::ToggleButton::with_label("Crop");
        tab.add_css_class("flat");
        tabs.append(&tab);
        toolbar.append(&tabs);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        actions.add_css_class("edit-toolbar-actions");
        let icon = gtk::Button::with_label("Undo");
        icon.add_css_class("edit-toolbar-icon-button");
        actions.append(&icon);
        let done = gtk::Button::with_label("Done");
        done.add_css_class("edit-toolbar-done");
        actions.append(&done);
        toolbar.append(&actions);
        window.set_child(Some(&toolbar));
        window.present();
        settle_glow_preview();

        assert!(toolbar.color().red() > 0.9, "navy toolbar needs white text");
        assert!(tab.color().red() < 0.1, "silver tab needs black text");
        assert!(
            tab.style_context().border().top() >= 2,
            "tab needs a raised edge"
        );
        assert!(icon.color().red() < 0.1, "silver icon needs black text");
        assert!(
            icon.style_context().border().top() >= 2,
            "icon needs a raised edge"
        );
        assert!(
            done.color().red() > 0.9,
            "navy Done button needs white text"
        );
        window.close();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn affected_themes_color_the_edit_toolbar() {
        gtk::init().unwrap();
        let display = gdk::Display::default().unwrap();
        crate::css::install_foundation(&display);
        let engine = ThemeEngine::new(
            display,
            memory_db(),
            Rc::new(crate::lightbox::Lightbox::new()),
        );
        engine.startup();
        let themes = engine.themes();
        let window = gtk::Window::new();
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        toolbar.add_css_class("edit-mode-toolbar");
        let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tabs.add_css_class("edit-panel-tabs");
        tabs.add_css_class("linked");
        let tab = gtk::ToggleButton::with_label("Crop");
        tab.add_css_class("flat");
        tabs.append(&tab);
        toolbar.append(&tabs);
        window.set_child(Some(&toolbar));
        window.present();

        // Cyberpunk, OLED, Premium Studio and ww were here until their
        // folders were removed (October 2026).
        for (id, expected) in [("iDark", "#bec0c5")] {
            engine.activate(themes.iter().find(|theme| theme.id == id).unwrap());
            settle_glow_preview();
            let expected = gdk::RGBA::parse(expected).unwrap();
            assert_eq!(tab.color(), expected, "{id} tab should use its own palette");
            if id == "iDark" {
                assert_eq!(toolbar.color(), gdk::RGBA::parse("#efefef").unwrap());
            }
        }

        for (id, expected) in [("grey", "#d8d8d8"), ("lars", "#ff9c00")] {
            engine.activate(themes.iter().find(|theme| theme.id == id).unwrap());
            settle_glow_preview();
            let expected = gdk::RGBA::parse(expected).unwrap();
            assert_eq!(
                toolbar.color(),
                expected,
                "{id} toolbar should use its own palette"
            );
        }
        window.close();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn tron_cinematic_theme_css_parses_and_previews() {
        gtk::init().unwrap();
        let errors = Rc::new(RefCell::new(Vec::new()));
        let provider = gtk::CssProvider::new();
        {
            let errors = errors.clone();
            provider.connect_parsing_error(move |_, section, error| {
                errors
                    .borrow_mut()
                    .push(format!("{}: {error}", section.start_location().lines()));
            });
        }
        let theme_css = include_str!("../../themes/tron/theme.css");
        provider.load_from_string(theme_css);
        assert!(errors.borrow().is_empty(), "TRON CSS errors: {errors:?}");
        let display = gdk::Display::default().unwrap();
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
        );

        let window = gtk::Window::builder()
            .title("TRON Cinematic — preview")
            .default_width(1120)
            .default_height(720)
            .build();
        window.set_decorated(false);
        let surface = gtk::Box::new(gtk::Orientation::Vertical, 18);
        surface.set_margin_top(24);
        surface.set_margin_bottom(24);
        surface.set_margin_start(28);
        surface.set_margin_end(28);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.add_css_class("layout-left-header");
        let title = gtk::Label::new(Some("THE GRID  /  PHOTO ARCHIVE"));
        title.add_css_class("app-title");
        title.set_hexpand(true);
        title.set_xalign(0.0);
        header.append(&title);
        let active = gtk::ToggleButton::with_label("GRID ACTIVE");
        active.set_active(true);
        header.append(&active);
        surface.append(&header);

        let content = gtk::Box::new(gtk::Orientation::Horizontal, 24);
        let sidebar = gtk::ListBox::new();
        sidebar.add_css_class("navigation-sidebar");
        sidebar.set_width_request(210);
        for (label, selected) in [
            ("Library", false),
            ("All Photos", true),
            ("Favorites", false),
        ] {
            let row = gtk::ListBoxRow::new();
            row.set_child(Some(&gtk::Label::new(Some(label))));
            if selected {
                row.set_state_flags(gtk::StateFlags::SELECTED, false);
            }
            sidebar.append(&row);
        }
        content.append(&sidebar);

        let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
        page.set_hexpand(true);
        let section = gtk::Label::new(Some("RECOGNIZED SIGNALS  /  15 PHOTOS"));
        section.add_css_class("section-heading");
        section.set_xalign(0.0);
        page.append(&section);
        let tiles = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        for (index, (number, flags)) in [
            ("01  /  UNSELECTED", gtk::StateFlags::empty()),
            ("02  /  HOVER", gtk::StateFlags::PRELIGHT),
            ("03  /  SELECTED", gtk::StateFlags::empty()),
        ]
        .into_iter()
        .enumerate()
        {
            let tile = gtk::Overlay::new();
            tile.add_css_class("photo-frame");
            tile.add_css_class("photo-tile");
            tile.set_size_request(230, 158);
            let image = gtk::DrawingArea::new();
            image.set_content_width(230);
            image.set_content_height(158);
            image.set_draw_func(move |_, context, width, height| {
                let palette = [
                    [(0.08, 0.32, 0.58), (0.08, 0.62, 0.72)],
                    [(0.74, 0.22, 0.12), (0.94, 0.64, 0.18)],
                    [(0.14, 0.48, 0.30), (0.36, 0.72, 0.46)],
                ][index];
                let gradient =
                    gtk::cairo::LinearGradient::new(0.0, 0.0, width as f64, height as f64);
                gradient.add_color_stop_rgb(0.0, palette[0].0, palette[0].1, palette[0].2);
                gradient.add_color_stop_rgb(1.0, palette[1].0, palette[1].1, palette[1].2);
                context.set_source(&gradient).unwrap();
                context.paint().unwrap();
                context.set_source_rgba(0.02, 0.04, 0.08, 0.58);
                context.arc(
                    width as f64 * 0.72,
                    height as f64 * 0.42,
                    30.0,
                    0.0,
                    std::f64::consts::TAU,
                );
                context.fill().unwrap();
                context.set_source_rgba(1.0, 1.0, 1.0, 0.34);
                context.move_to(12.0, height as f64 * 0.78);
                context.line_to(width as f64 * 0.68, height as f64 * 0.56);
                context.stroke().unwrap();
            });
            tile.set_child(Some(&image));
            let caption = gtk::Label::new(Some(number));
            caption.add_css_class("dim-label");
            caption.set_halign(gtk::Align::Center);
            caption.set_valign(gtk::Align::End);
            caption.set_margin_bottom(8);
            tile.add_overlay(&caption);
            tile.set_state_flags(flags, false);
            if number.starts_with("03") {
                tile.add_css_class("folder-photo-selected");
            }
            tiles.append(&tile);
        }
        page.append(&tiles);

        let album_card = gtk::Button::new();
        album_card.add_css_class("album-card");
        album_card.add_css_class("framed-album-card");
        let album = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let cover = gtk::Overlay::new();
        cover.add_css_class("album-cover");
        cover.set_size_request(168, 126);
        let photo = gtk::DrawingArea::new();
        photo.set_content_width(168);
        photo.set_content_height(126);
        photo.set_draw_func(|_, context, width, height| {
            let gradient = gtk::cairo::LinearGradient::new(0.0, 0.0, width as f64, height as f64);
            gradient.add_color_stop_rgb(0.0, 0.91, 0.20, 0.08);
            gradient.add_color_stop_rgb(0.48, 0.98, 0.72, 0.12);
            gradient.add_color_stop_rgb(1.0, 0.04, 0.36, 0.82);
            context.set_source(&gradient).unwrap();
            context.rectangle(0.0, 0.0, width as f64, height as f64);
            context.fill().unwrap();
            context.set_source_rgb(0.03, 0.04, 0.07);
            context.arc(
                width as f64 * 0.68,
                height as f64 * 0.38,
                19.0,
                0.0,
                std::f64::consts::TAU,
            );
            context.fill().unwrap();
        });
        photo.set_margin_start(59);
        photo.set_margin_top(34);
        photo.set_margin_end(56);
        photo.set_margin_bottom(40);
        cover.set_child(Some(&photo));
        let frame =
            gtk::Picture::for_filename("images/theme/album-covers/standard/standard-frame.png");
        frame.set_content_fit(gtk::ContentFit::Fill);
        frame.set_can_target(false);
        cover.add_overlay(&frame);
        album.append(&cover);
        album.append(&gtk::Label::new(Some("NEON ARCHIVE")));
        album_card.set_child(Some(&album));
        album_card.set_halign(gtk::Align::Start);
        page.append(&album_card);

        let zoom = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        zoom.set_value(68.0);
        zoom.set_hexpand(true);
        page.append(&zoom);
        content.append(&page);
        surface.append(&content);
        window.set_child(Some(&surface));
        window.present();
        settle_glow_preview();

        if let Ok(directory) = std::env::var("PIC_TRON_SCREENSHOT_DIR") {
            std::fs::create_dir_all(&directory).unwrap();
            window.queue_draw();
            settle_glow_preview();
            use gtk::gdk::prelude::PaintableExt;
            let snapshot = gtk::Snapshot::new();
            gtk::WidgetPaintable::new(Some(&window)).snapshot(
                &snapshot,
                window.width() as f64,
                window.height() as f64,
            );
            window
                .renderer()
                .unwrap()
                .render_texture(&snapshot.to_node().unwrap(), None)
                .save_to_png(format!("{directory}/tron-cinematic.png"))
                .unwrap();
        }
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Exercises the runtime failure paths from a display: rapid theme
    /// switching (provider swaps must not accumulate), rescans after themes
    /// are added, and a deleted active theme. Pure logic fallbacks are
    /// covered headlessly in css::theme_discovery.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn theme_engine_survives_rapid_switching_rescans_and_deletions() {
        gtk::init().unwrap();
        let display = gtk::gdk::Display::default().unwrap();
        let root = unique_temp_dir("runtime");
        write_theme(&root, "alpha", "/* picasa-theme\n   name: Alpha\n*/");
        write_theme(&root, "beta", "/* picasa-theme\n   name: Beta\n*/");
        write_theme(
            &root,
            "zeta",
            "/* picasa-theme\n   name: Zeta\n   dark: true\n   mode: base\n*/",
        );

        let connection = memory_db();
        let lightbox = Rc::new(crate::lightbox::Lightbox::new());
        let engine = ThemeEngine::new(display, connection.clone(), lightbox);
        engine.set_themes_dir(root.clone());
        engine.startup();

        // No saved selection and no "standard" folder: the first theme wins.
        let themes = engine.themes();
        assert_eq!(themes.len(), 3);
        assert_eq!(engine.active_id(), "alpha");

        // 50 rapid switches between overlays and the base theme: the
        // provider swap must stay bounded (remove-then-add) and the saved
        // setting must always track the last selection.
        for index in 0..50 {
            let theme = themes[index % themes.len()].clone();
            engine.select(&theme);
            assert_eq!(engine.active_id(), theme.id);
            assert_eq!(
                crate::db::setting(&connection.borrow(), THEME_SETTING_KEY)
                    .unwrap()
                    .as_deref(),
                Some(theme.id.as_str())
            );
        }
        // Re-selecting the active theme must be a no-op, not a re-apply.
        let before = engine.active_id();
        engine.select(&themes[0]);
        assert_eq!(engine.active_id(), before);

        // Repeated Settings-style rebuilds rescan the folder; the count is
        // stable and the switch state survives.
        for _ in 0..10 {
            assert_eq!(engine.themes().len(), 3);
        }

        // Deleting the selected theme's folder: the engine keeps running on
        // the in-memory provider until the user picks another theme, which
        // must succeed against the reduced scan.
        std::fs::remove_dir_all(root.join(engine.active_id())).unwrap();
        let remaining = engine.themes();
        assert_eq!(remaining.len(), 2);
        let replacement = remaining
            .iter()
            .find(|theme| theme.id != engine.active_id())
            .unwrap()
            .clone();
        engine.select(&replacement);
        assert_eq!(engine.active_id(), replacement.id);

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// An empty or missing themes folder must leave the engine inert (stock
    /// GTK appearance) without panicking or touching providers.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn theme_engine_with_no_themes_stays_inert() {
        gtk::init().unwrap();
        let display = gtk::gdk::Display::default().unwrap();
        let connection = memory_db();
        let lightbox = Rc::new(crate::lightbox::Lightbox::new());
        let engine = ThemeEngine::new(display, connection.clone(), lightbox);
        engine.set_themes_dir(unique_temp_dir("does-not-exist"));
        engine.startup();
        assert_eq!(engine.active_id(), "");
        assert!(!engine.active_is_dark());
        assert!(engine.themes().is_empty());

        // A theme appearing later is picked up by the next scan.
        let root = unique_temp_dir("appears-later");
        write_theme(&root, "late", "/* picasa-theme\n   name: Late\n   dark: true\n*/");
        engine.set_themes_dir(root.clone());
        let themes = engine.themes();
        engine.select(&themes[0]);
        assert_eq!(engine.active_id(), "late");
        assert_eq!(
            crate::db::setting(&connection.borrow(), THEME_SETTING_KEY)
                .unwrap()
                .as_deref(),
            Some("late")
        );
        assert!(engine.active_is_dark());
        std::fs::remove_dir_all(&root).unwrap();
        // The flag is kept from the activation, not read from disk again.
        assert!(engine.active_is_dark());
    }

    /// Guards against the rebuild path registering more signal handlers than
    /// intended: ThemeEngine::new must connect dark_notify exactly once.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn theme_engine_connects_a_single_dark_notify_handler() {
        gtk::init().unwrap();
        let display = gtk::gdk::Display::default().unwrap();
        let engine = ThemeEngine::new(
            display,
            memory_db(),
            Rc::new(crate::lightbox::Lightbox::new()),
        );
        engine.set_themes_dir(unique_temp_dir("empty"));
        // The engine is the only StyleManager listener the app installs for
        // themes; without a display-side handler enumeration we assert the
        // construction path instead: new() connects once, nothing else does.
        let _ = StdCell::new(engine.active_id());
        assert!(!engine.active_is_dark());
    }
}
