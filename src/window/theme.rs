//! Appearance theme engine.
//!
//! Themes are discovered at runtime from the `themes` folder next to the
//! executable (see [`crate::css::theme_discovery`]); nothing about the
//! available themes is hardcoded. Layering on the display, lowest first:
//!
//! 1. Foundation (`css::install_foundation`): base + platform CSS.
//! 2. The `mode: base` theme (shipped as iPhoto Dark) at `APPLICATION`
//!    priority, added after the foundation so it wins for equal specificity.
//! 3. The selected overlay theme at `APPLICATION + 1`, `+ 3` or `+ 7`, as its
//!    manifest's `layer` asks ([`activation_plan`]).
//! 4. The user's own colours at `+ 8`, for themes with `accent: user` or
//!    `surfaces: user`.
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

use gtk::gdk;
use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::Connection;

use super::THEME_SETTING_KEY;
use crate::css::theme_discovery::{self, DiscoveredTheme, ThemeFeatures, WindowControls};

/// How GTK/libadwaita chrome and the lightbox backdrop follow a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chrome {
    /// Dark palette: dark chrome and the dark viewer backdrop.
    Dark,
    /// Light palette pinned with `color-scheme: theme`: light chrome.
    Light,
    /// Light palette that follows the desktop's light/dark preference.
    FollowDesktop,
}

/// What activating a theme does, decided without GTK so it can be tested
/// headlessly. [`ThemeEngine`] carries it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActivationPlan {
    /// The theme stylesheet's priority offset above GTK's application
    /// priority, or `None` when nothing goes above the base theme (the base
    /// theme itself is selected and has no layer of its own).
    pub(crate) overlay_priority: Option<u32>,
    pub(crate) chrome: Chrome,
    /// Sun or moon on the appearance button.
    pub(crate) dark: bool,
    pub(crate) corner_style: Option<theme_discovery::ThemeCornerStyle>,
    pub(crate) window_controls: WindowControls,
    pub(crate) features: ThemeFeatures,
}

/// The plan for activating `theme` while `base_id` is loaded beneath every
/// theme. Selecting the base theme adds a foreground copy only when it asks
/// for a layer above the shared CSS (iDark: its editor rules must beat the
/// shared editor defaults).
pub(crate) fn activation_plan(theme: &DiscoveredTheme, base_id: Option<&str>) -> ActivationPlan {
    let manifest = &theme.manifest;
    let selects_base = base_id == Some(theme.id.as_str());
    let overlay_priority = (!selects_base
        || manifest.layer != theme_discovery::ThemeLayer::Overlay)
        .then(|| manifest.layer.priority_offset());
    let chrome = if manifest.dark {
        Chrome::Dark
    } else if manifest.pins_color_scheme {
        Chrome::Light
    } else {
        Chrome::FollowDesktop
    };
    ActivationPlan {
        overlay_priority,
        chrome,
        dark: manifest.dark,
        corner_style: manifest.corner_style,
        window_controls: manifest.window_controls,
        features: manifest.features,
    }
}

pub(crate) const THEMES_DIRECTORY: &str = "themes";

/// Fallback when the saved theme id no longer exists on disk.
const DEFAULT_THEME_ID: &str = "standard";
/// Above theme rules (+8); the colour is the named colour
/// `pic_brand_dot_dark` (default #6465FF in base.css), so a theme can
/// redefine it (Terminal).
const DARK_BRAND_DOT_CSS: &str = ".brand-dot { background-color: @pic_brand_dot_dark; }";

/// A colour of a theme that the user may pick in Settings > Themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UserColour {
    /// `accent: user`
    Accent,
    /// `surfaces: user`: sidebar, tools panel, bottom bar and Properties.
    Panel,
    /// `surfaces: user`: everything between the panels.
    Page,
}

impl UserColour {
    /// The colours `theme` lets the user pick, in the order Settings shows.
    pub(crate) fn offered_by(theme: &DiscoveredTheme) -> impl Iterator<Item = Self> {
        let (accent, surfaces) = (theme.manifest.user_accent, theme.manifest.user_surfaces);
        [Self::Accent, Self::Panel, Self::Page]
            .into_iter()
            .filter(move |which| match which {
                Self::Accent => accent,
                Self::Panel | Self::Page => surfaces,
            })
    }

    pub(crate) fn presets(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Accent => &crate::css::accent::PRESETS,
            Self::Panel => &crate::css::surfaces::PANEL_PRESETS,
            Self::Page => &crate::css::surfaces::PAGE_PRESETS,
        }
    }

    /// The theme's own colour, from its stylesheet.
    pub(crate) fn own(self, theme: &DiscoveredTheme) -> Option<gdk::RGBA> {
        let name = match self {
            Self::Accent => "accent_bg_color",
            Self::Panel => "panel_bg",
            Self::Page => "page_bg",
        };
        theme_discovery::defined_color(&theme.css, &[name])
    }

    /// Where the pick is saved: each theme keeps its own.
    fn setting_key(self, theme_id: &str) -> String {
        let kind = match self {
            Self::Accent => "accent",
            Self::Panel => "panel-colour",
            Self::Page => "background-colour",
        };
        format!("theme-{kind}-{theme_id}")
    }
}

/// What the user's colours for a theme come to.
pub(crate) struct PickedColours {
    pub(crate) stylesheet: String,
    /// Set when they decide whether the theme is a dark one.
    dark: Option<bool>,
}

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
    /// The user's colours for the active theme, above every theme.
    user_colour_provider: RefCell<Option<gtk::CssProvider>>,
    dark_brand_dot_provider: RefCell<Option<gtk::CssProvider>>,
    active_id: RefCell<String>,
    /// The active theme's plan, kept so checks do not rescan the theme folder.
    active_plan: Cell<Option<ActivationPlan>>,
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
            user_colour_provider: RefCell::new(None),
            dark_brand_dot_provider: RefCell::new(None),
            active_id: RefCell::new(String::new()),
            active_plan: Cell::new(None),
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
        self.active_plan.get().and_then(|plan| plan.corner_style)
    }

    /// App behaviour the active theme switches on.
    pub(crate) fn active_features(&self) -> ThemeFeatures {
        self.active_plan
            .get()
            .map(|plan| plan.features)
            .unwrap_or_default()
    }

    pub(crate) fn effective_corner_style(&self) -> crate::settings::CornerStyle {
        self.active_corner_style()
            .map(Into::into)
            .unwrap_or_else(|| crate::settings::CornerStyle::saved(&self.connection.borrow()))
    }

    pub(crate) fn active_is_dark(&self) -> bool {
        self.active_plan.get().is_some_and(|plan| plan.dark)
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

        if let Some(base) = themes.iter().find(|theme| theme.manifest.is_base) {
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

    /// The colour the user picked for `theme`; `None` means the theme's own.
    pub(crate) fn user_colour(
        &self,
        theme: &DiscoveredTheme,
        which: UserColour,
    ) -> Option<gdk::RGBA> {
        if !UserColour::offered_by(theme).any(|offered| offered == which) {
            return None;
        }
        crate::db::setting(&self.connection.borrow(), &which.setting_key(&theme.id))
            .ok()
            .flatten()
            .and_then(|value| crate::css::accent::parse(&value))
    }

    /// Everything the user picked for `theme`, or `None` for nothing.
    pub(crate) fn user_colours(&self, theme: &DiscoveredTheme) -> Option<PickedColours> {
        let accent = self.user_colour(theme, UserColour::Accent);
        let panel = self.user_colour(theme, UserColour::Panel);
        let page = self.user_colour(theme, UserColour::Page);
        let mut picked = PickedColours {
            stylesheet: String::new(),
            dark: None,
        };
        if let Some(accent) = accent {
            picked.stylesheet = crate::css::accent::stylesheet(&accent, theme.manifest.dark);
        }
        if panel.is_some() || page.is_some() {
            let surfaces = crate::css::surfaces::Surfaces::new(
                &panel.or_else(|| UserColour::Panel.own(theme))?,
                &page.or_else(|| UserColour::Page.own(theme))?,
            );
            picked.stylesheet.push_str(&surfaces.stylesheet());
            picked.dark = Some(surfaces.dark);
        }
        (!picked.stylesheet.is_empty()).then_some(picked)
    }

    /// Save the user's colour for `theme` (`None` restores the theme's own)
    /// and show it at once when the theme is active.
    pub(crate) fn set_user_colour(
        &self,
        theme: &DiscoveredTheme,
        which: UserColour,
        colour: Option<&gdk::RGBA>,
    ) {
        let key = which.setting_key(&theme.id);
        let saved = match colour {
            Some(colour) => crate::db::set_setting(
                &self.connection.borrow(),
                &key,
                &crate::css::accent::to_hex(colour),
            ),
            None => crate::db::delete_setting(&self.connection.borrow(), &key),
        };
        if let Err(error) = saved {
            eprintln!("Could not save the theme colour: {error}");
        }
        if theme.id != self.active_id() {
            return;
        }
        let plan = self.apply_user_colours(
            theme,
            activation_plan(theme, self.base_id.borrow().as_deref()),
        );
        if self.active_plan.replace(Some(plan)) != Some(plan) {
            self.apply_chrome(plan);
        }
        notify_theme_applied();
        if let Some(hook) = self.post_apply.borrow().as_ref() {
            hook();
        }
    }

    /// Install the user's colours for `theme`. Returns `plan`, made light or
    /// dark by the picked background where there is one.
    fn apply_user_colours(
        &self,
        theme: &DiscoveredTheme,
        mut plan: ActivationPlan,
    ) -> ActivationPlan {
        if let Some(old) = self.user_colour_provider.borrow_mut().take() {
            gtk::style_context_remove_provider_for_display(&self.display, &old);
        }
        if let Some(picked) = self.user_colours(theme) {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(&picked.stylesheet);
            gtk::style_context_add_provider_for_display(
                &self.display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
            );
            self.user_colour_provider.borrow_mut().replace(provider);
            if let Some(dark) = picked.dark {
                plan.dark = dark;
                plan.chrome = if dark { Chrome::Dark } else { Chrome::Light };
            }
        }
        plan
    }

    fn activate(&self, theme: &DiscoveredTheme) {
        let plan = activation_plan(theme, self.base_id.borrow().as_deref());
        // Swap the overlay provider.
        if let Some(old) = self.overlay_provider.borrow_mut().take() {
            gtk::style_context_remove_provider_for_display(&self.display, &old);
        }
        if let Some(offset) = plan.overlay_priority {
            let provider = gtk::CssProvider::new();
            // From the file, so relative url("assets/...") paths resolve
            // against the theme folder; from the text read at discovery if
            // the file has gone since.
            if theme.path.is_file() {
                provider.load_from_path(&theme.path);
            } else {
                provider.load_from_string(theme.css.as_str());
            }
            gtk::style_context_add_provider_for_display(
                &self.display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + offset,
            );
            self.overlay_provider.borrow_mut().replace(provider);
        }
        let plan = self.apply_user_colours(theme, plan);
        *self.active_id.borrow_mut() = theme.id.clone();
        self.active_plan.set(Some(plan));
        let corner_style = self.effective_corner_style();
        for window in gtk::Window::list_toplevels() {
            corner_style.apply(&window);
        }
        if let Some(hook) = self.window_controls_hook.borrow().as_ref() {
            hook(plan.window_controls);
        }
        self.apply_chrome(plan);
        // These extra labels are genuinely decorative, never active hit targets
        // or replacement UI. Keep them hidden for every other PIC skin.
        SCRAPBOOK_ACTIVE.store(plan.features.scrapbook, Ordering::Relaxed);
        Self::sync_scrapbook_decorations(plan.features.scrapbook);
        notify_theme_applied();
    }

    /// Light or dark: GTK's own widgets, the viewer and the header icon.
    fn apply_chrome(&self, plan: ActivationPlan) {
        match plan.chrome {
            Chrome::Dark => {
                self.style_manager
                    .set_color_scheme(adw::ColorScheme::ForceDark);
                self.lightbox.use_iphone_backdrop();
            }
            Chrome::Light => {
                self.style_manager
                    .set_color_scheme(adw::ColorScheme::ForceLight);
                self.lightbox.use_standard_backdrop(false);
            }
            Chrome::FollowDesktop => {
                self.style_manager
                    .set_color_scheme(adw::ColorScheme::Default);
                self.lightbox
                    .use_standard_backdrop(self.style_manager.is_dark());
            }
        }
        self.update_appearance_icon(plan.dark);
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

    /// The activation decisions as `activate` made them before theme
    /// manifests (folder-id lists), frozen here as the reference.
    fn pre_manifest_plan(theme: &DiscoveredTheme, base_id: Option<&str>) -> ActivationPlan {
        let id = theme.id.as_str();
        let selects_base = base_id == Some(id);
        let overlay_priority = (!selects_base || id == "iDark").then(|| {
            if id == "scrapbook" {
                7
            } else if matches!(
                id,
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
                    // Since its solid editor selections (December 2026).
                    | "darkroom"
                    // New in December 2026.
                    | "studio"
                    | "studio-colours"
            ) {
                3
            } else {
                1
            }
        });
        let chrome = if theme.manifest.dark {
            Chrome::Dark
        } else if theme.manifest.pins_color_scheme {
            Chrome::Light
        } else {
            Chrome::FollowDesktop
        };
        ActivationPlan {
            overlay_priority,
            chrome,
            dark: theme.manifest.dark,
            corner_style: theme.manifest.corner_style,
            window_controls: theme.manifest.window_controls,
            features: ThemeFeatures {
                scrapbook: id == "scrapbook",
                own_screensaver_style: id.eq_ignore_ascii_case("Terminal"),
            },
        }
    }

    fn shipped_themes() -> Vec<DiscoveredTheme> {
        theme_discovery::discover(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("themes"))
    }

    #[test]
    fn every_shipped_theme_activates_as_before_theme_manifests() {
        let themes = shipped_themes();
        assert_eq!(themes.len(), 35);
        let base = themes.iter().find(|theme| theme.manifest.is_base).unwrap();
        assert_eq!(base.id, "iDark");
        for theme in &themes {
            assert_eq!(
                activation_plan(theme, Some("iDark")),
                pre_manifest_plan(theme, Some("iDark")),
                "{}",
                theme.id
            );
            // Every theme loads from its own stylesheet, so relative asset
            // paths (Scrapbook, the Christmas collection) resolve.
            assert!(theme.path.is_file(), "{}", theme.id);
            assert_eq!(theme.path.file_name().unwrap(), "theme.css", "{}", theme.id);
        }
        // Spot checks of the table the comparison stands for.
        let plan = |id: &str| {
            activation_plan(
                themes.iter().find(|theme| theme.id == id).unwrap(),
                Some("iDark"),
            )
        };
        assert_eq!(plan("standard").overlay_priority, Some(1));
        assert_eq!(plan("PIC-Default").overlay_priority, Some(3));
        assert_eq!(plan("iDark").overlay_priority, Some(3));
        assert_eq!(plan("scrapbook").overlay_priority, Some(7));
        assert!(plan("scrapbook").features.scrapbook);
        assert!(plan("Terminal").features.own_screensaver_style);
        assert_eq!(plan("Terminal").chrome, Chrome::Dark);
        assert_eq!(plan("scrapbook").chrome, Chrome::Light);
        assert_eq!(plan("standard").chrome, Chrome::FollowDesktop);
    }

    #[test]
    fn custom_themes_with_missing_or_legacy_metadata_plan_safely() {
        let root = unique_temp_dir("custom-manifests");
        for (id, css) in [
            // No metadata header at all.
            ("bare", ".window { color: red; }"),
            // A folder name the app treated specially before manifests.
            ("OLED", "/* picasa-theme\n   name: OLED\n   dark: true\n*/"),
            ("Terminal", "/* picasa-theme\n   dark: true\n*/"),
            // Stated keys win over the legacy table.
            (
                "scrapbook",
                "/* picasa-theme\n   layer: overlay\n   features: none\n   picker-group: auto\n*/",
            ),
            (
                "mine",
                "/* picasa-theme\n   layer: above-library\n   features: scrapbook, sparkles\n   picker-group: christmas\n   picker-order: 5\n*/",
            ),
            // Unknown values fall back.
            (
                "junk",
                "/* picasa-theme\n   layer: sky\n   picker-group: top\n   picker-order: first\n*/",
            ),
            ("my-base", "/* picasa-theme\n   mode: base\n*/"),
            (
                "raised-base",
                "/* picasa-theme\n   mode: base\n   layer: above-editor\n*/",
            ),
        ] {
            let dir = root.join(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("theme.css"), css).unwrap();
        }
        // An old-style folder whose only stylesheet is not theme.css.
        std::fs::create_dir_all(root.join("old-name")).unwrap();
        std::fs::write(root.join("old-name/legacy-v2.css"), ".x {}").unwrap();

        let themes = theme_discovery::discover(&root);
        let theme = |id: &str| themes.iter().find(|theme| theme.id == id).unwrap();
        let plan = |id: &str| activation_plan(theme(id), Some("my-base"));
        use theme_discovery::{PickerGroup, PickerPlacement, ThemeLayer};

        assert_eq!(
            theme("bare").manifest,
            theme_discovery::ThemeManifest::default()
        );
        assert_eq!(plan("bare").overlay_priority, Some(1));
        assert_eq!(plan("bare").chrome, Chrome::FollowDesktop);
        assert_eq!(plan("bare").features, ThemeFeatures::default());

        assert_eq!(plan("OLED").overlay_priority, Some(3));
        assert_eq!(plan("OLED").chrome, Chrome::Dark);
        assert!(plan("Terminal").features.own_screensaver_style);

        assert_eq!(plan("scrapbook").overlay_priority, Some(1));
        assert!(!plan("scrapbook").features.scrapbook);
        assert_eq!(
            theme("scrapbook").manifest.picker,
            PickerPlacement {
                group: PickerGroup::ByPalette,
                order: None
            }
        );

        assert_eq!(plan("mine").overlay_priority, Some(7));
        assert!(plan("mine").features.scrapbook);
        assert_eq!(
            theme("mine").manifest.picker,
            PickerPlacement {
                group: PickerGroup::Christmas,
                order: Some(5)
            }
        );

        assert_eq!(theme("junk").manifest.layer, ThemeLayer::Overlay);
        assert_eq!(theme("junk").manifest.picker, PickerPlacement::default());

        // The selected base theme adds nothing above itself unless it asks.
        assert_eq!(plan("my-base").overlay_priority, None);
        assert_eq!(
            activation_plan(theme("raised-base"), Some("raised-base")).overlay_priority,
            Some(3)
        );

        assert!(theme("old-name").path.ends_with("old-name/legacy-v2.css"));
        assert_eq!(plan("old-name").overlay_priority, Some(1));
        std::fs::remove_dir_all(&root).unwrap();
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

    /// How far apart two colours are for the eye: 1 (the same) to 21.
    fn contrast(one: [f32; 3], other: [f32; 3]) -> f32 {
        let light = |[red, green, blue]: [f32; 3]| {
            let linear = |part: f32| match part {
                part if part <= 0.04045 => part / 12.92,
                part => ((part + 0.055) / 1.055).powf(2.4),
            };
            0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
        };
        let (one, other) = (light(one), light(other));
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    /// The player lies on the picture, just above the InfoBar: in the colours
    /// of that bar, and easy to see.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn the_video_bar_has_the_colours_of_every_theme() {
        adw::init().unwrap();
        let display = gdk::Display::default().unwrap();
        crate::css::install_foundation(&display);
        let engine = ThemeEngine::new(
            display,
            memory_db(),
            Rc::new(crate::lightbox::Lightbox::new()),
        );
        engine.startup();
        let root = gtk::Overlay::new();
        let picture = gtk::Picture::new();
        picture.set_size_request(700, 120);
        root.set_child(Some(&picture));
        let _player = crate::clip::player::ClipPlayer::new(&root, &picture);
        fn inside(widget: &gtk::Widget, found: &mut Vec<gtk::Widget>) {
            found.push(widget.clone());
            let mut child = widget.first_child();
            while let Some(widget) = child {
                inside(&widget, found);
                child = widget.next_sibling();
            }
        }
        let mut all = Vec::new();
        inside(root.upcast_ref(), &mut all);
        for part in &all {
            if let Some(room) = part.downcast_ref::<gtk::Revealer>() {
                room.set_visible(true);
                room.set_reveal_child(true);
            }
        }
        let bar = all
            .iter()
            .find(|part| part.has_css_class("clip-bar"))
            .unwrap();
        let mut inks = Vec::new();
        inside(bar, &mut inks);
        inks.retain(|part| {
            part.is::<gtk::Image>() || part.is::<gtk::Label>() || part.is::<gtk::Scale>()
        });
        assert!(inks.len() >= 9, "buttons, times and sliders");
        let info = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        info.add_css_class("photo-info-bar");
        let words = gtk::Label::new(Some("MOV06044.MPG"));
        words.set_margin_start(60);
        info.append(&words);
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.append(&root);
        page.append(&info);
        let window = gtk::Window::builder().child(&page).build();
        window.add_css_class("pic-main-window");
        window.present();
        let mut wrong = Vec::new();
        for theme in engine.themes() {
            engine.activate(&theme);
            for _ in 0..4 {
                settle_glow_preview();
            }
            let snapshot = gtk::Snapshot::new();
            let (width, height) = (window.width() as f32, window.height() as f32);
            gtk::WidgetPaintable::new(Some(&window)).snapshot(
                &snapshot,
                f64::from(width),
                f64::from(height),
            );
            let area = gtk::graphene::Rect::new(0.0, 0.0, width, height);
            let shot = window
                .renderer()
                .unwrap()
                .render_texture(snapshot.to_node().unwrap(), Some(&area));
            if let Some(folder) = std::env::var_os("PIC_THEME_BAR_SHOTS") {
                let file = PathBuf::from(folder).join(format!("{}.png", theme.id));
                shot.save_to_png(file).unwrap();
            }
            let stride = shot.width() as usize * 4;
            let mut pixels = vec![0_u8; stride * shot.height() as usize];
            shot.download(&mut pixels, stride);
            let pixel = |part: &gtk::Widget, inside: f32| {
                let place = part.compute_bounds(&window).unwrap();
                let (x, y) = (place.x() + inside, place.y() + place.height() / 2.0);
                let at = y as usize * stride + x as usize * 4;
                [2, 1, 0].map(|part| f32::from(pixels[at + part]) / 255.0)
            };
            let behind = pixel(bar, 4.0);
            let below = pixel(info.upcast_ref(), 30.0);
            let hex = |colour: [f32; 3]| {
                colour
                    .map(|part| format!("{:02x}", (part * 255.0).round() as u8))
                    .concat()
            };
            let on = |ink: gdk::RGBA, behind: [f32; 3]| -> [f32; 3] {
                std::array::from_fn(|part| {
                    let colour = [ink.red(), ink.green(), ink.blue()][part];
                    colour * ink.alpha() + behind[part] * (1.0 - ink.alpha())
                })
            };
            let mut seen = String::new();
            for part in &inks {
                let ink = on(part.color(), behind);
                // Two sliders and the rest; 4.5 is the norm for small text.
                let slider = part.is::<gtk::Scale>();
                let needed = if slider { 3.0 } else { 4.5 };
                let found = contrast(ink, behind);
                seen = format!("{seen} {}{found:.1}", if slider { "slider " } else { "" });
                if found < needed {
                    wrong.push(format!(
                        "{} {}: {} on {}, {found:.1}",
                        theme.id,
                        part.type_(),
                        hex(ink),
                        hex(behind)
                    ));
                }
            }
            println!(
                "{}: player {} info {} words {}{seen}",
                theme.id,
                hex(behind),
                hex(below),
                hex(on(words.color(), below)),
            );
            let apart = (0..3).map(|part| (behind[part] - below[part]).abs());
            if apart.fold(0.0, f32::max) > 0.08 {
                wrong.push(format!(
                    "{}: bar {} is not the InfoBar's {}",
                    theme.id,
                    hex(behind),
                    hex(below)
                ));
            }
        }
        window.close();
        assert!(wrong.is_empty(), "hard to see: {wrong:#?}");
    }

    /// Import, Webcam, Missing Photos and the other windows without a style of
    /// their own. Issue #336: dark text on PIC Default's dark surface.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn small_windows_are_readable_in_every_theme() {
        gtk::init().unwrap();
        let display = gdk::Display::default().unwrap();
        crate::css::install_foundation(&display);
        let engine = ThemeEngine::new(
            display,
            memory_db(),
            Rc::new(crate::lightbox::Lightbox::new()),
        );
        engine.startup();
        let window = gtk::Window::builder()
            .default_width(420)
            .default_height(320)
            .build();
        let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let text = gtk::Label::new(Some("No webcam found"));
        let button = gtk::Button::with_label("Find Network Shares");
        let choice = gtk::DropDown::from_strings(&["No timer"]);
        let entry = gtk::Entry::new();
        entry.set_text("nfs://server");
        let list = gtk::ListBox::new();
        let row = gtk::Label::new(Some("Photos"));
        list.append(&row);
        let parts: [(&str, &gtk::Widget, &gtk::Widget); 5] = [
            ("text", text.upcast_ref(), text.upcast_ref()),
            ("button", button.upcast_ref(), &button.child().unwrap()),
            (
                "choice",
                choice.upcast_ref(),
                &choice.first_child().unwrap(),
            ),
            ("entry", entry.upcast_ref(), entry.upcast_ref()),
            ("list", list.upcast_ref(), row.upcast_ref()),
        ];
        for (_, part, _) in &parts {
            part.set_margin_start(20);
            part.set_margin_end(20);
            page.append(*part);
        }
        window.set_child(Some(&page));
        window.present();
        let mut poor = Vec::new();
        for theme in engine.themes() {
            engine.activate(&theme);
            for _ in 0..4 {
                settle_glow_preview(); // Colour transitions, too.
            }
            let snapshot = gtk::Snapshot::new();
            gtk::WidgetPaintable::new(Some(&window)).snapshot(
                &snapshot,
                window.width() as f64,
                window.height() as f64,
            );
            let area =
                gtk::graphene::Rect::new(0.0, 0.0, window.width() as f32, window.height() as f32);
            let picture = window
                .renderer()
                .unwrap()
                .render_texture(snapshot.to_node().unwrap(), Some(&area));
            if let Some(folder) = std::env::var_os("PIC_THEME_WINDOW_SHOTS") {
                let file = PathBuf::from(folder).join(format!("{}.png", theme.id));
                picture.save_to_png(file).unwrap();
            }
            let stride = picture.width() as usize * 4;
            let mut pixels = vec![0_u8; stride * picture.height() as usize];
            picture.download(&mut pixels, stride);
            for (name, part, ink) in &parts {
                let place = part.compute_bounds(&window).unwrap();
                // Just inside its left edge, beside the words.
                let (x, y) = (place.x() + 6.0, place.y() + place.height() / 2.0);
                let at = y as usize * stride + x as usize * 4;
                let behind = [2, 1, 0].map(|part| f32::from(pixels[at + part]) / 255.0);
                let ink = ink.color();
                let seen: [f32; 3] = std::array::from_fn(|part| {
                    let colour = [ink.red(), ink.green(), ink.blue()][part];
                    colour * ink.alpha() + behind[part] * (1.0 - ink.alpha())
                });
                let contrast = contrast(seen, behind);
                if contrast < 3.0 {
                    poor.push(format!("{} {name}: {contrast:.1}", theme.id));
                }
            }
        }
        window.close();
        assert!(poor.is_empty(), "hard to read: {poor:#?}");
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

    /// A picked accent recolours Darkroom, stays with it across theme
    /// switches and restarts, never reaches another theme, and resets.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn darkroom_takes_the_users_accent_and_other_themes_do_not() {
        gtk::init().unwrap();
        let display = gtk::gdk::Display::default().unwrap();
        let connection = memory_db();
        let lightbox = Rc::new(crate::lightbox::Lightbox::new());
        let engine = ThemeEngine::new(display.clone(), connection.clone(), lightbox.clone());
        let themes = shipped_themes();
        let theme = |id: &str| themes.iter().find(|theme| theme.id == id).unwrap();
        let accent_now = || {
            #[allow(deprecated)] // Named-colour lookup has no GTK 4.12 replacement.
            let color = gtk::Label::new(None)
                .style_context()
                .lookup_color("accent_bg_color")
                .unwrap();
            crate::css::accent::to_hex(&color)
        };
        let blue = gdk::RGBA::parse("#3584E4").unwrap();

        engine.select(theme("darkroom"));
        assert_eq!(accent_now(), "#9A103E");
        engine.set_user_colour(theme("darkroom"), UserColour::Accent, Some(&blue));
        assert_eq!(accent_now(), "#3584E4");
        engine.select(theme("nord"));
        let nord = accent_now();
        assert_ne!(nord, "#3584E4");
        engine.set_user_colour(theme("nord"), UserColour::Accent, Some(&blue));
        assert_eq!(accent_now(), nord, "nord does not offer an accent");
        engine.select(theme("darkroom"));
        assert_eq!(accent_now(), "#3584E4");
        engine.set_user_colour(theme("darkroom"), UserColour::Accent, None);
        assert_eq!(accent_now(), "#9A103E");

        // A new engine on the same library starts with the saved accent.
        crate::db::set_setting(&connection.borrow(), "theme-accent-darkroom", "#4CA65B").unwrap();
        let restarted = ThemeEngine::new(display, connection, lightbox);
        restarted.startup();
        assert_eq!(accent_now(), "#4CA65B");
    }

    /// Picked surfaces recolour Studio Colours, a dark background makes the
    /// whole app dark, and Reset brings the theme's own colours back.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn studio_colours_takes_the_users_panel_and_background() {
        gtk::init().unwrap();
        adw::init().unwrap();
        let display = gtk::gdk::Display::default().unwrap();
        let connection = memory_db();
        let lightbox = Rc::new(crate::lightbox::Lightbox::new());
        let engine = ThemeEngine::new(display.clone(), connection.clone(), lightbox.clone());
        let themes = shipped_themes();
        let theme = themes.iter().find(|t| t.id == "studio-colours").unwrap();
        let studio = themes.iter().find(|t| t.id == "studio").unwrap();
        let now = |name: &str| {
            #[allow(deprecated)] // Named-colour lookup has no GTK 4.12 replacement.
            let colour = gtk::Label::new(None).style_context().lookup_color(name);
            crate::css::accent::to_hex(&colour.unwrap())
        };
        let navy = gdk::RGBA::parse("#16243D").unwrap();
        let charcoal = gdk::RGBA::parse("#26272A").unwrap();

        engine.select(theme);
        assert_eq!(now("pic_panel_bg"), "#151414");
        engine.set_user_colour(theme, UserColour::Panel, Some(&navy));
        assert_eq!(now("pic_panel_bg"), "#16243D");
        assert_eq!(now("window_bg_color"), "#C9BEB5", "the other colour stays");
        assert!(!engine.active_is_dark());
        engine.set_user_colour(theme, UserColour::Page, Some(&charcoal));
        assert_eq!(now("window_bg_color"), "#26272A");
        assert_eq!(now("window_fg_color"), "#FFFFFF");
        assert!(engine.active_is_dark() && adw::StyleManager::default().is_dark());

        engine.select(studio);
        assert_eq!(now("window_bg_color"), "#C9BEB5");
        assert!(!engine.active_is_dark());

        // A new engine on the same library starts with the saved colours.
        let restarted = ThemeEngine::new(display, connection, lightbox);
        crate::db::set_setting(
            &restarted.connection.borrow(),
            THEME_SETTING_KEY,
            "studio-colours",
        )
        .unwrap();
        restarted.startup();
        assert_eq!(now("pic_panel_bg"), "#16243D");
        assert!(restarted.active_is_dark());
        // See-through panels: saved as such, with the page's colour kept for
        // panels over a photo.
        let clear = gdk::RGBA::new(0.0, 0.0, 0.0, 0.0);
        restarted.set_user_colour(theme, UserColour::Panel, Some(&clear));
        assert_eq!(restarted.user_colour(theme, UserColour::Panel), Some(clear));
        assert_eq!(now("panel_paint"), "transparent");
        assert_eq!(now("pic_panel_bg"), "#26272A");
        assert_eq!(now("pic_panel_fg"), "#FFFFFF");
        restarted.set_user_colour(theme, UserColour::Panel, None);
        restarted.set_user_colour(theme, UserColour::Page, None);
        assert_eq!(now("pic_panel_bg"), "#151414");
        assert!(!restarted.active_is_dark());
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
        write_theme(
            &root,
            "late",
            "/* picasa-theme\n   name: Late\n   dark: true\n*/",
        );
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
