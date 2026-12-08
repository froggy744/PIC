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
