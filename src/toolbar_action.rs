//! Toolbar actions: the one way PIC builds the icon buttons of the top header
//! tools and the bottom InfoBar (candidate 52).
//!
//! Every toolbar action is a native GTK button (`image-button`, flat) with
//! one style class, [`CLASS`], a short accessible name and vertical centring,
//! so a theme's bar height never stretches it. Its geometry (34×34 box,
//! 16 px symbolic glyph) is locked by `css/components/toolbar_actions.css`
//! above the themes; its colours come from the `pic_toolbar_*` named colours
//! in `css/components/toolbar_action_colours.css`, below the themes, which a
//! theme may redefine. Rows of actions use [`SPACING`] between buttons.
//! Native window controls are not toolbar actions.

use gtk::prelude::*;
use gtk4 as gtk;

/// Symbolic names shared by toolbar buttons, menus and state updates.
pub(crate) mod icons {
    use crate::grid::PhotoLayout;

    pub(crate) const CLEAR_SELECTION: &str = "edit-clear-all-symbolic";
    pub(crate) const PROPERTIES: &str = "sidebar-show-right-symbolic";
    pub(crate) const FAVOURITE: &str = "emote-love-symbolic";
    pub(crate) const UNRATED: &str = "non-starred-symbolic";
    pub(crate) const RATED: &str = "starred-symbolic";
    pub(crate) const EDIT: &str = "pic-photo-adjustments-symbolic";
    pub(crate) const DRAW: &str = "document-edit-symbolic";
    pub(crate) const COLLAGE: &str = "pic-new-collage-symbolic";
    pub(crate) const VIDEO: &str = "camera-video-symbolic";
    pub(crate) const PLAY: &str = "media-playback-start-symbolic";
    pub(crate) const PAUSE: &str = "media-playback-pause-symbolic";
    pub(crate) const PREVIOUS: &str = "media-skip-backward-symbolic";
    pub(crate) const NEXT: &str = "media-skip-forward-symbolic";
    pub(crate) const LOOP: &str = "media-playlist-repeat-symbolic";
    pub(crate) const VIDEO_FIT: &str = "pic-video-fit-symbolic";
    pub(crate) const VIDEO_FILL: &str = "pic-video-fill-symbolic";
    pub(crate) const SOUND: &str = "audio-volume-high-symbolic";
    pub(crate) const SOUND_OFF: &str = "audio-volume-muted-symbolic";
    pub(crate) const COMPARE: &str = "pic-photo-compare-symbolic";
    pub(crate) const PROMOTE: &str = "object-flip-horizontal-symbolic";
    pub(crate) const COMPARE_SYNC: &str = "compare-sync-symbolic";
    pub(crate) const ORIGINAL: &str = "pic-photo-original-symbolic";
    pub(crate) const PHOTOSTRIP: &str = "pic-photostrip-symbolic";
    pub(crate) const PIN: &str = "view-pin-symbolic";
    pub(crate) const ADD_TO_ALBUM: &str = "folder-new-symbolic";
    pub(crate) const ROTATE: &str = "object-rotate-right-symbolic";
    pub(crate) const EXPORT: &str = "document-save-symbolic";
    pub(crate) const IMPORT: &str = "media-flash-symbolic";
    pub(crate) const SETTINGS: &str = "emblem-system-symbolic";
    pub(crate) const PRINT: &str = "document-print-symbolic";
    pub(crate) const MORE: &str = "view-more-symbolic";
    pub(crate) const FILTERS: &str = "metadata-filter-symbolic";
    pub(crate) const SORT_ASCENDING: &str = "view-sort-ascending-symbolic";
    pub(crate) const SORT_DESCENDING: &str = "view-sort-descending-symbolic";
    pub(crate) const FOCUS_MODE: &str = "focus-windows-symbolic";
    pub(crate) const CALENDAR: &str = "x-office-calendar-symbolic";
    pub(crate) const FULLSCREEN: &str = "view-fullscreen-symbolic";
    pub(crate) const RESTORE: &str = "view-restore-symbolic";
    pub(crate) const LIBRARIES: &str = "x-office-address-book-symbolic";
    pub(crate) const APPEARANCE_LIGHT: &str = "weather-clear-symbolic";
    pub(crate) const APPEARANCE_DARK: &str = "weather-clear-night-symbolic";
    pub(crate) const DRAG_HANDLE: &str = "list-drag-handle-symbolic";
    pub(crate) const ZOOM_IN: &str = "zoom-in-symbolic";
    pub(crate) const REFRESH_LIBRARY: &str = "library-refresh-symbolic";
    pub(crate) const HELP: &str = "help-about-symbolic";
    pub(crate) const SCREENSAVER: &str = "media-playback-start-symbolic";
    pub(crate) const MISSING: &str = "pic-photo-missing-symbolic";
    pub(crate) const CORRUPT: &str = "dialog-warning-symbolic";
    pub(crate) const DUPLICATES: &str = "edit-copy-symbolic";

    /// The layout button's icon represents the layout currently on screen.
    pub(crate) fn current_layout_icon(layout: PhotoLayout) -> &'static str {
        match layout {
            PhotoLayout::Grid => "pic-photo-grid-symbolic",
            PhotoLayout::PhotoWall => "pic-photo-wall-symbolic",
            PhotoLayout::Masonry => "pic-photo-masonry-symbolic",
            PhotoLayout::Honeycomb => "pic-photo-honeycomb-symbolic",
        }
    }

    /// The layout button shows the destination of its next click.
    pub(crate) fn next_layout(current: PhotoLayout) -> (PhotoLayout, &'static str, &'static str) {
        match current {
            PhotoLayout::Grid => (
                PhotoLayout::PhotoWall,
                "pic-photo-wall-symbolic",
                "Switch to Photo Wall",
            ),
            PhotoLayout::PhotoWall => (
                PhotoLayout::Masonry,
                "pic-photo-masonry-symbolic",
                "Switch to Masonry",
            ),
            PhotoLayout::Masonry => (
                PhotoLayout::Honeycomb,
                "pic-photo-honeycomb-symbolic",
                "Switch to Honeycomb",
            ),
            PhotoLayout::Honeycomb => (
                PhotoLayout::Grid,
                "pic-photo-grid-symbolic",
                "Switch to Grid",
            ),
        }
    }
}

/// The style class every toolbar action carries.
pub(crate) const CLASS: &str = "pic-toolbar-action";

/// The gap between adjacent toolbar actions in a row, in logical pixels.
pub(crate) const SPACING: i32 = 4;

/// An icon-only push button.
pub(crate) fn icon(icon_name: &str, name: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon_name);
    button.set_tooltip_text(Some(tooltip));
    adopt(&button, name);
    button
}

/// An icon-only toggle button.
pub(crate) fn toggle(icon_name: &str, name: &str, tooltip: &str) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::new();
    button.set_icon_name(icon_name);
    button.set_tooltip_text(Some(tooltip));
    adopt(&button, name);
    button
}

/// An icon-only menu button.
pub(crate) fn menu(icon_name: &str, name: &str, tooltip: &str) -> gtk::MenuButton {
    let button = gtk::MenuButton::new();
    button.set_icon_name(icon_name);
    button.set_tooltip_text(Some(tooltip));
    adopt(&button, name);
    button
}

/// A horizontal row for toolbar actions.
pub(crate) fn row() -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, SPACING);
    row.set_valign(gtk::Align::Center);
    row
}

/// Make an existing button a toolbar action: for controls whose child is not
/// a lone icon (Rating, 1:1, Filters) or that are built elsewhere. `name` is
/// the accessible name; the tooltip stays the longer description.
pub(crate) fn adopt<W: IsA<gtk::Widget>>(button: &W, name: &str) {
    let widget = button.upcast_ref::<gtk::Widget>();
    widget.set_hexpand(false);
    widget.set_vexpand(false);
    widget.set_halign(gtk::Align::Center);
    widget.set_valign(gtk::Align::Center);
    widget.add_css_class(CLASS);
    // A MenuButton draws an inner button; drawing the outer one too would
    // paint a second surface, so the wrapper stays frameless.
    if let Some(menu) = widget.downcast_ref::<gtk::MenuButton>() {
        menu.set_has_frame(false);
    } else {
        widget.add_css_class("flat");
    }
    widget.update_property(&[gtk::accessible::Property::Label(name)]);
}
