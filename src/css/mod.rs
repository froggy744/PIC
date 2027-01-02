use std::path::{Path, PathBuf};

use gtk4 as gtk;

pub(crate) const BASE: &str = include_str!("base.css");
pub(crate) const EDIT_MODE: &str = include_str!("edit_mode.css");
pub(crate) const PHOTO_WALL: &str = include_str!("photo_wall.css");
pub(crate) const SIDEBAR_RESIZE: &str = include_str!("components/sidebar_resize.css");
pub(crate) const GALLERY_SCROLLBAR: &str = include_str!("components/gallery_scrollbar.css");
pub(crate) const SQUARE_CORNERS: &str = include_str!("square_corners.css");
pub(crate) const ALBUMS: &str = include_str!("components/albums.css");
pub(crate) const PHOTO_CONTEXT_MENU: &str = include_str!("components/photo_context_menu.css");
pub(crate) const SCREENSAVER: &str = include_str!("screensaver.css");

pub(crate) mod accent;
pub(crate) mod surfaces;
pub(crate) mod theme_discovery;

#[cfg(target_os = "windows")]
pub(crate) const PLATFORM: &str = include_str!("windows.css");
#[cfg(target_os = "macos")]
pub(crate) const PLATFORM: &str = include_str!("macos.css");
#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
pub(crate) const PLATFORM: &str = include_str!("linux.css");

/// Resolve a runtime resource directory such as `themes` or
/// `images/theme/album-covers`.
///
/// Relative paths normally resolve against the working directory: a source
/// checkout running via `cargo run`, or a packaged launcher that starts in
/// the install folder. When the folder does not exist there, fall back to
/// the same path next to the executable — `cargo build` stages a copy there
/// (see `build.rs`) and installers provide one — so the binary keeps finding
/// its resources no matter which directory it was launched from.
pub(crate) fn resolve_runtime_dir(configured: &Path) -> PathBuf {
    if configured.is_dir() {
        return configured.to_path_buf();
    }
    if let Ok(executable) = std::env::current_exe() {
        if let Some(executable_dir) = executable.parent() {
            let candidate = executable_dir.join(configured);
            if candidate.is_dir() {
                return candidate;
            }
        }
    }
    configured.to_path_buf()
}

/// The fill of a two-sided editor slider, from its middle to its handle. GTK
/// only fills from the left, so the track draws it: one class for each percent
/// of the track (`fill-to-0` to `fill-to-100`), in the track's `color`.
fn centre_fill() -> String {
    (0..=100)
        .map(|at: i32| {
            let (from, to) = (at.min(50), at.max(50));
            format!(
                ".pic-editor-panel scale.fill-to-{at} > trough {{ background-image: \
                 linear-gradient(to right, transparent {from}%, currentColor {from}%, \
                 currentColor {to}%, transparent {to}%); }}\n\
                 .pic-editor-panel scale.fill-to-{at} > trough > highlight {{ \
                 background-color: transparent; background-image: none; border: none; \
                 box-shadow: none; }}\n\
                 .pic-editor-panel scale.vertical.fill-to-{at} > trough {{ background-image: \
                 linear-gradient(to top, transparent {from}%, currentColor {from}%, \
                 currentColor {to}%, transparent {to}%); }}\n"
            )
        })
        .collect()
}

pub(crate) fn install_foundation(display: &gtk::gdk::Display) {
    let base = gtk::CssProvider::new();
    base.load_from_string(BASE);
    gtk::style_context_add_provider_for_display(
        display,
        &base,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    // Notes are shared by every appearance, including theme-specific inspectors.
    let photo_notes = gtk::CssProvider::new();
    photo_notes.load_from_string(include_str!("components/photo_notes.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &photo_notes,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
    );

    // Metadata controls use consistent native desktop geometry in every theme.
    // Theme palette variables supply colours; corner-style overrides win at +13.
    let metadata = gtk::CssProvider::new();
    metadata.load_from_string(include_str!("components/metadata_filter_layout.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &metadata,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
    );

    // The edit toolbar is shared by every appearance theme. Keep its visual
    // contract in one place and resolve colors from the active theme palette.
    // This scoped provider sits above theme-wide button rules while remaining
    // below the user-selectable corner style.
    let edit_mode = gtk::CssProvider::new();
    edit_mode.load_from_string(EDIT_MODE);
    gtk::style_context_add_provider_for_display(
        display,
        &edit_mode,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
    );

    // Wall geometry must win over theme frames (+1) and corner settings (+4).
    // These rules match Wall tiles only; Grid keeps the selected theme.
    let photo_wall = gtk::CssProvider::new();
    photo_wall.load_from_string(PHOTO_WALL);
    crate::photo_hover::install(display);
    gtk::style_context_add_provider_for_display(
        display,
        &photo_wall,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 5,
    );

    // Keep the wide resize hit target invisible so only the theme's divider
    // is painted, regardless of GTK or theme hover backgrounds.
    let sidebar_resize = gtk::CssProvider::new();
    sidebar_resize.load_from_string(SIDEBAR_RESIZE);
    gtk::style_context_add_provider_for_display(
        display,
        &sidebar_resize,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 5,
    );

    // Title buttons and the sidebar toggles beside them share one round
    // look, above theme-wide header button rules (+1).
    let header_round_buttons = gtk::CssProvider::new();
    header_round_buttons.load_from_string(include_str!("components/header_round_buttons.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &header_round_buttons,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 5,
    );

    // The gallery scrollbar's shape (slim pill while scrolling) must win
    // over theme-wide scrollbar rules (+1); its colours stay with the theme.
    let gallery_scrollbar = gtk::CssProvider::new();
    gallery_scrollbar.load_from_string(GALLERY_SCROLLBAR);
    gtk::style_context_add_provider_for_display(
        display,
        &gallery_scrollbar,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 5,
    );

    // Editor panel slider handles keep one compact size above theme sizing.
    let editor_sliders = gtk::CssProvider::new();
    editor_sliders.load_from_string(include_str!("components/editor_sliders.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &editor_sliders,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 5,
    );

    // The InfoBar zoom handle keeps one compact size above every theme
    // layer (scrapbook sits at +7); colours stay with the theme.
    let infobar_zoom = gtk::CssProvider::new();
    infobar_zoom.load_from_string(include_str!("components/infobar_zoom.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &infobar_zoom,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
    );

    // Editor panel buttons share one flat neutral style above every theme
    // layer (scrapbook sits at +7); corner radius stays with corner styles.
    let editor_buttons = gtk::CssProvider::new();
    editor_buttons.load_from_string(include_str!("components/editor_buttons.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &editor_buttons,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
    );

    let centre_fill_provider = gtk::CssProvider::new();
    centre_fill_provider.load_from_string(&centre_fill());
    gtk::style_context_add_provider_for_display(
        display,
        &centre_fill_provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
    );

    // The Tools page's tabs and its Light tab.
    let tools_tabs = gtk::CssProvider::new();
    tools_tabs.load_from_string(include_str!("components/editor_tools_tabs.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &tools_tabs,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
    );

    // Compare Mode's structure and active pane header use named theme colours.
    let compare = gtk::CssProvider::new();
    compare.load_from_string(include_str!("components/compare.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &compare,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
    );

    // The photostrip's geometry over the InfoBar surface it borrows from
    // every theme layer (scrapbook sits at +7).
    let photostrip = gtk::CssProvider::new();
    photostrip.load_from_string(include_str!("components/photostrip.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &photostrip,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
    );

    // Group headings are the same size in every theme, over the platform's
    // font sizes too; the themes give the colours.
    let group_headings = gtk::CssProvider::new();
    group_headings.load_from_string(include_str!("components/group_headings.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &group_headings,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 11,
    );

    let clip_player = gtk::CssProvider::new();
    clip_player.load_from_string(include_str!("components/clip_player.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &clip_player,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 11,
    );

    let webcam = gtk::CssProvider::new();
    webcam.load_from_string(include_str!("components/webcam.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &webcam,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 11,
    );

    let collages = gtk::CssProvider::new();
    collages.load_from_string(include_str!("components/collages.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &collages,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 11,
    );

    // Settings 2.0 (#284): window frame and Library Manager. Geometry over
    // theme layers; colours are named colours the themes set.
    let settings = gtk::CssProvider::new();
    settings.load_from_string(include_str!("components/settings.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &settings,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
    );

    let platform = gtk::CssProvider::new();
    platform.load_from_string(PLATFORM);
    gtk::style_context_add_provider_for_display(
        display,
        &platform,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 10,
    );

    // Structural rules must win over theme entry styling: there is only
    // one Search/activity surface, including its keyboard focus ring.
    let search_status = gtk::CssProvider::new();
    search_status.load_from_string(include_str!("components/search_status.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &search_status,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 6,
    );

    // The Activity popover takes its colours from its own surface, above
    // every theme layer (scrapbook sits at +7) whose header rules reach it.
    let activity_popover = gtk::CssProvider::new();
    activity_popover.load_from_string(include_str!("components/activity_popover.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &activity_popover,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
    );

    // Theme rows show the radio choice and pointer hover independently of
    // the selected theme's generic boxed-list styling.
    let theme_picker = gtk::CssProvider::new();
    theme_picker.load_from_string(include_str!("components/theme_picker.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &theme_picker,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 6,
    );

    // Screensaver controls live in a separate window from the main/settings
    // window. Keep its headings readable even under overlays with broad
    // heading rules; the selector is scoped to those two labels only.
    let screensaver = gtk::CssProvider::new();
    screensaver.load_from_string(SCREENSAVER);
    gtk::style_context_add_provider_for_display(
        display,
        &screensaver,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 11,
    );

    // Toolbar action colour defaults sit below every theme, so a theme's
    // `@define-color pic_toolbar_*` wins over them (candidate 52).
    let toolbar_action_colours = gtk::CssProvider::new();
    toolbar_action_colours.load_from_string(include_str!("components/toolbar_action_colours.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &toolbar_action_colours,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION - 1,
    );

    // Toolbar action geometry (header tools and InfoBar, `crate::toolbar_action`)
    // must outrank the selected theme (+1/+3/+7) and platform styling (+10);
    // it reads the colours above. Native window controls remain untouched.
    let toolbar_actions = gtk::CssProvider::new();
    toolbar_actions.load_from_string(include_str!("components/toolbar_actions.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &toolbar_actions,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 12,
    );

    // User-selectable corner geometry is intentionally more specific than
    // per-theme radii (+1/+3) and shared toolbar hover geometry (+12).
    // It is scoped to windows carrying a corner-style-* class.
    let corner_style = gtk::CssProvider::new();
    corner_style.load_from_string(include_str!("components/corner_style.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &corner_style,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 13,
    );

    // Sidebar header actions share a fixed 28px target and 14px glyph, with
    // the same theme-aware hover surface in every section.
    let sidebar_actions = gtk::CssProvider::new();
    sidebar_actions.load_from_string(include_str!("components/sidebar_action_consistency.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &sidebar_actions,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 14,
    );

    // Quick filter colour defaults sit below every theme, so a theme's
    // `@define-color pic_filter_*` wins over them (candidate 51).
    let quick_filter_colours = gtk::CssProvider::new();
    quick_filter_colours.load_from_string(include_str!("components/quick_filter_colours.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &quick_filter_colours,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION - 1,
    );

    // The compact filter strip must override theme button and corner styles;
    // it sets geometry only and reads the colours above.
    let quick_filters = gtk::CssProvider::new();
    quick_filters.load_from_string(include_str!("components/quick_filters.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &quick_filters,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 15,
    );

    // Gallery thumbnail marks (status bar, selection checkbox, warnings)
    // look the same in every theme, so they sit above every theme layer.
    // Their colours are named colours defined below every theme, so a theme's
    // `@define-color pic_thumb_*` wins over the defaults (Terminal).
    let thumbnail_status_colours = gtk::CssProvider::new();
    thumbnail_status_colours
        .load_from_string(include_str!("components/thumbnail_status_colours.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &thumbnail_status_colours,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION - 1,
    );
    let thumbnail_status = gtk::CssProvider::new();
    thumbnail_status.load_from_string(include_str!("components/thumbnail_status.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &thumbnail_status,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 16,
    );

    // Right-click menus draw their own highlight, so no theme's hover fill or
    // hover text colour may show on an item.
    let right_click_menu = gtk::CssProvider::new();
    right_click_menu.load_from_string(include_str!("components/right_click_menu.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &right_click_menu,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 17,
    );

    // Legacy square-tile rules remain active when Corner style is Square,
    // preserving the Photo Wall/Masonry behaviour and older UI tests.
    let square_corners = gtk::CssProvider::new();
    square_corners.load_from_string(SQUARE_CORNERS);
    gtk::style_context_add_provider_for_display(
        display,
        &square_corners,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 4,
    );
}
