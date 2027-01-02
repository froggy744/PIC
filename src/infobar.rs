use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use libadwaita::prelude::AdwDialogExt;

use crate::photo_capabilities::PhotoKind;
use crate::photo_object::PhotoObject;
use crate::toolbar_action::{self, icons};

#[path = "infobar_presentation.rs"]
pub(crate) mod presentation;

use presentation::{
    InfoBarEvent, InfoBarMode, InfoBarPage, InfoBarPresentation, InfoBarTarget, PhotoFacts,
    PhotoSummary, SelectionSample,
};

pub struct InfoBar {
    pub root: gtk::Box,
    utilities: gtk::Box,
    preview: gtk::Image,
    metadata: gtk::Box,
    metadata_stack: gtk::Stack,
    selection_count: gtk::Label,
    selection_controls: gtk::Box,
    selection_actions: gtk::Box,
    selection_action_parents: RefCell<Vec<(gtk::Widget, gtk::Box, Option<gtk::Widget>)>>,
    actions: gtk::Box,
    trailing: gtk::Box,
    overflow: gtk::MenuButton,
    selection_mode: Rc<Cell<bool>>,
    /// The labelled selection strip's width (`fit_selection_strip_labels`).
    selection_labelled_width: Rc<Cell<i32>>,
    selection_thumbnails: gtk::Box,
    selection_rendered_ids: RefCell<Vec<i64>>,
    selection_remove: Rc<RefCell<Option<Rc<dyn Fn(i64)>>>>,
    pub selection_clear: gtk::Button,
    filename: gtk::Label,
    preview_photo_id: Rc<Cell<i64>>,
    preview_thumbnail_notify: RefCell<Option<(PhotoObject, glib::SignalHandlerId)>>,
    details: gtk::Box,
    pub favorite: gtk::Button,
    pub rating: gtk::MenuButton,
    rating_icon: gtk::Image,
    rating_value: gtk::Label,
    pub rating_buttons: Vec<gtk::Button>,
    pub edit: gtk::Button,
    pub draw: gtk::Button,
    pub collage: gtk::Button,
    /// Compare Mode: a photo action, and in the multi-selection strip.
    pub compare: gtk::Button,
    pub view_toggle: gtk::Button,
    photo_layout: Rc<Cell<crate::grid::PhotoLayout>>,
    clear_saved_views: gio::SimpleAction,
    pub add_to_album: gtk::MenuButton,
    pub one_to_one: gtk::ToggleButton,
    pub rotate: gtk::Button,
    pub export: gtk::Button,
    pub import_photos: gtk::Button,
    pub more: gtk::Button,
    pub print: gtk::Button,
    overflow_popover: gtk::Popover,
    overflow_actions: gtk::Box,
    toolbar_order: Rc<ToolbarOrder>,
    #[cfg(test)]
    customise_dialog: adw::Dialog,
    menu_only_option: gtk::CheckButton,
    visibility_connection: Option<Rc<RefCell<rusqlite::Connection>>>,
    properties_button: gtk::Button,
    /// Bar controls moved into the drawer because the bar reached its
    /// minimum width, rightmost first. See the resize tick in `new`.
    squeezed_actions: Rc<RefCell<Vec<gtk::Widget>>>,
    /// Bar controls that are not photo-action entries, with their drawer
    /// row and whether they belong in the bar when there is room.
    squeeze_homes: SqueezeHomes,
    pub grid_zoom: gtk::Scale,
    pub grid_zoom_reset: gtk::GestureClick,
    has_photo: Rc<Cell<bool>>,
    /// Decides what the InfoBar shows; see `infobar::presentation`.
    presentation: RefCell<InfoBarPresentation>,
    /// The target last written to the widgets (`None` before the first).
    applied: RefCell<Option<InfoBarTarget>>,
    /// The photo whose metadata the widgets show, and what was written.
    written: RefCell<Option<WrittenPhoto>>,
    /// The last reported gallery selection sample, for the strip.
    selection_photos: RefCell<Vec<PhotoObject>>,
}

impl InfoBar {
    /// Show on Settings, or on the menu holding it, that PIC has an update.
    pub fn mark_updates(&self) {
        crate::update_check::notice::mark_settings_button(&self.more, &self.overflow);
    }

    /// Keep the screensaver independent of photo selection.
    /// Toggle the docked photo properties inspector by right-clicking the
    /// metadata region. Left clicks and action buttons remain unaffected.
    pub fn connect_metadata_right_click(&self, toggle: impl Fn() + 'static) {
        let toggle: Rc<dyn Fn()> = Rc::new(toggle);
        let toggle_for_button = toggle.clone();
        self.properties_button
            .connect_clicked(move |_| toggle_for_button());
        let gesture = gtk::GestureClick::new();
        gesture.set_button(3);
        let properties_button = self.properties_button.clone();
        gesture.connect_pressed(move |gesture, _, _, _| {
            if properties_button.is_sensitive() {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                toggle();
            }
        });
        // Bind to the actual metadata content, not the expandable blank
        // viewport space between metadata and photo action buttons.
        self.metadata.add_controller(gesture);
    }

    pub fn set_properties_active(&self, active: bool) {
        if active {
            self.properties_button.add_css_class("properties-active");
        } else {
            self.properties_button.remove_css_class("properties-active");
        }
    }

    /// Hide the inspector action while no-panel presentation is active.
    /// The underlying panel also has a visibility guard for context-menu
    /// and keyboard actions that do not originate from this button.
    pub fn set_properties_enabled(&self, enabled: bool) {
        self.properties_button.set_sensitive(enabled);
    }

    pub fn append_utility(&self, button: &gtk::Button, name: &str) {
        configure_action_button(button, name);
        suppress_more_tooltip(button.upcast_ref(), self.utilities.upcast_ref());
        self.utilities.append(button);
        self.utilities.set_visible(true);
    }

    pub fn append_menu_action(&self, button: &gtk::Button, title: &str) {
        self.append_menu_action_with_default(button, title, false);
    }

    /// Like `append_menu_action`, but the action sits in the bar until the
    /// user unticks it in "Customise toolbar".
    pub fn append_bar_action(&self, button: &gtk::Button, title: &str) {
        self.append_menu_action_with_default(button, title, true);
    }

    /// Where a popover for a bar or drawer action should point: the action
    /// itself while it sits in the bar, otherwise the drawer button.
    pub fn action_anchor(&self, button: &gtk::Button) -> gtk::Widget {
        if button.parent().as_ref() == Some(self.actions.upcast_ref()) && button.is_mapped() {
            button.clone().upcast()
        } else {
            self.overflow.clone().upcast()
        }
    }

    pub(crate) fn present_album_picker(&self, button: &gtk::MenuButton, popover: &gtk::Popover) {
        present_infobar_picker(button, popover, &self.overflow);
    }

    fn append_menu_action_with_default(
        &self,
        button: &gtk::Button,
        title: &str,
        shown_by_default: bool,
    ) {
        configure_action_button(button, title);
        let row = photo_action_menu_row(title);
        row.prepend(button);
        make_photo_action_row_clickable(&row, button.upcast_ref());
        self.overflow_actions.append(&row);
        let key = format!(
            "infobar_show_{}",
            title.to_ascii_lowercase().replace(' ', "_")
        );
        let selected = match self
            .visibility_connection
            .as_ref()
            .and_then(|db| crate::db::setting(&db.borrow(), &key).ok().flatten())
            .as_deref()
        {
            Some("1") => true,
            Some("0") => false,
            _ => shown_by_default,
        };
        let check = gtk::CheckButton::new();
        check.set_active(selected);
        let icon = if let Some(image) = button.child().and_downcast::<gtk::Image>() {
            if button.icon_name().is_none() {
                mirror_toolbar_icon(&image)
            } else {
                mirror_toolbar_icon(button)
            }
        } else {
            mirror_toolbar_icon(button)
        };
        self.toolbar_order.add(
            title,
            &check,
            icon.upcast_ref(),
            button.upcast_ref(),
            &row,
            shown_by_default,
        );
        let actions = self.actions.clone();
        let overflow = self.overflow.clone();
        let action = button.clone();
        let action_row = row.clone();
        let connection = self.visibility_connection.clone();
        let wants_bar = Rc::new(Cell::new(false));
        self.squeeze_homes.borrow_mut().push((
            button.clone().upcast(),
            row.clone(),
            wants_bar.clone(),
        ));
        let squeezed = self.squeezed_actions.clone();
        let toolbar_order = Rc::downgrade(&self.toolbar_order);
        let apply: Rc<dyn Fn(bool)> = Rc::new(move |show: bool| {
            wants_bar.set(show);
            // A narrow bar keeps a chosen action in the drawer until it fits.
            let show = show
                && !squeezed
                    .borrow()
                    .iter()
                    .any(|widget| widget == action.upcast_ref::<gtk::Widget>());
            if show && action.parent().as_ref() == Some(action_row.upcast_ref()) {
                action_row.remove(&action);
                actions.insert_child_after(&action, overflow.prev_sibling().as_ref());
            } else if !show && action.parent().as_ref() == Some(actions.upcast_ref()) {
                actions.remove(&action);
                action_row.prepend(&action);
            }
            action_row.set_visible(!show && action.is_visible());
            if let Some(order) = toolbar_order.upgrade() {
                order.invalidate();
            }
        });
        apply(selected && !self.menu_only_option.is_active());
        {
            let apply = apply.clone();
            let choice = check.downgrade();
            self.menu_only_option.connect_toggled(move |menu_only| {
                if let Some(choice) = choice.upgrade() {
                    apply(choice.is_active() && !menu_only.is_active());
                }
            });
        }
        let menu_only = self.menu_only_option.downgrade();
        check.connect_toggled(move |check| {
            let show = check.is_active();
            if let Some(db) = &connection {
                let _ = crate::db::set_setting(&db.borrow(), &key, if show { "1" } else { "0" });
            }
            apply(
                show && menu_only
                    .upgrade()
                    .is_some_and(|option| !option.is_active()),
            );
        });
        let row_for_visibility = row.downgrade();
        button.connect_visible_notify(move |button| {
            if let Some(row) = row_for_visibility.upgrade() {
                row.set_visible(
                    button.get_visible() && button.parent().as_ref() == Some(row.upcast_ref()),
                );
            }
        });
        let popover = self.overflow_popover.downgrade();
        button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
        });
    }

    #[cfg(test)]
    pub fn new() -> Self {
        Self::new_with_settings(None)
    }

    pub fn new_with_settings(connection: Option<Rc<RefCell<rusqlite::Connection>>>) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        root.set_height_request(58);
        root.set_valign(gtk::Align::End);
        root.set_margin_top(0);
        root.set_margin_bottom(0);
        // The themed background spans the full width; CSS insets the contents.
        root.set_margin_start(0);
        root.set_margin_end(0);
        root.add_css_class("photo-info-bar");
        let layout = gtk::CenterBox::new();
        layout.set_hexpand(true);
        root.append(&layout);

        let preview = gtk::Image::new();
        preview.set_pixel_size(40);
        preview.set_size_request(40, 40);
        preview.set_width_request(40);
        preview.set_height_request(40);
        preview.set_hexpand(false);
        preview.set_vexpand(false);
        preview.set_halign(gtk::Align::Center);
        preview.set_valign(gtk::Align::Center);
        preview.set_overflow(gtk::Overflow::Hidden);
        preview.add_css_class("info-preview");

        // A shrinkable viewport keeps optional metadata from imposing a
        // window minimum. Its allocated width is the exact metadata budget.
        let metadata = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        let metadata_viewport = gtk::ScrolledWindow::new();
        metadata_viewport.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        metadata_viewport.set_propagate_natural_width(false);
        // The photo/selection content must yield all spare width to the
        // fixed controls and actions, even with dozens of thumbnails.
        metadata_viewport.set_min_content_width(1);
        metadata_viewport.set_size_request(1, -1);
        metadata_viewport.set_hexpand(true);
        let metadata_stack = gtk::Stack::new();
        metadata_stack.set_hexpand(true);
        metadata_stack.set_hhomogeneous(false);
        metadata_stack.add_named(&metadata, Some("photo"));

        // A multi-selection replaces the metadata region, while the existing
        // action toolbar stays in place. Keep a bounded strip of cached thumbs.
        let selection_panel = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        selection_panel.set_hexpand(true);
        selection_panel.set_valign(gtk::Align::Center);
        selection_panel.add_css_class("infobar-selection-mode");
        // The thumbnail strip owns all flexible space. Counter and Clear must
        // be siblings of the outer metadata viewport, never its scrollable
        // children: otherwise long selections can push them out of view.
        let selection_thumbnails = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        selection_thumbnails.set_valign(gtk::Align::Center);
        selection_thumbnails.set_halign(gtk::Align::Start);
        let selection_scroll = gtk::ScrolledWindow::new();
        selection_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
        selection_scroll.set_propagate_natural_width(false);
        selection_scroll.set_hexpand(true);
        selection_scroll.set_min_content_width(1);
        selection_scroll.set_size_request(1, -1);
        selection_scroll.set_child(Some(&selection_thumbnails));
        selection_panel.append(&selection_scroll);
        metadata_stack.add_named(&selection_panel, Some("selection"));
        metadata_stack.set_visible_child_name("photo");
        metadata_viewport.set_child(Some(&metadata_stack));
        layout.set_start_widget(Some(&metadata_viewport));

        // A non-scrolling, fixed-size trailing group remains visible even if
        // the thumbnail strip contains more items than fit the window.
        let selection_controls = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        selection_controls.set_hexpand(false);
        selection_controls.set_valign(gtk::Align::Center);
        selection_controls.set_visible(false);
        let selection_count = gtk::Label::new(None);
        selection_count.add_css_class("infobar-selection-count");
        selection_count.set_xalign(1.0);
        selection_count.set_single_line_mode(true);
        selection_count.set_hexpand(false);
        selection_controls.append(&selection_count);

        let selection_clear = action_button(
            icons::CLEAR_SELECTION,
            "Clear selection",
            "Clear selection",
        );
        selection_controls.append(&selection_clear);
        let trailing = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        trailing.append(&selection_controls);
        let properties_button = action_button(
            icons::PROPERTIES,
            "Properties",
            "Photo properties",
        );
        properties_button.add_css_class("properties-toggle");
        layout.set_end_widget(Some(&trailing));
        let selection_actions = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        selection_actions.set_visible(false);
        layout.set_center_widget(Some(&selection_actions));
        let selection_mode = Rc::new(Cell::new(false));
        let selection_labelled_width = Rc::new(Cell::new(0));
        let selection_remove: Rc<RefCell<Option<Rc<dyn Fn(i64)>>>> = Rc::new(RefCell::new(None));
        metadata.append(&preview);

        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_valign(gtk::Align::Center);
        // Keep enough room for a useful filename, but allow the bottom bar to
        // fit restored/narrow windows without pushing action buttons offscreen.
        text.set_width_request(100);
        // Do not consume spare metadata width: the next visible metric should
        // remain directly beside the filename instead of drifting right.
        text.set_hexpand(false);

        // A small heading above the value keeps the file name grouped with the
        // other labelled metrics (Taken/Camera/Dimensions/Size) instead of
        // acting as a title, and frees the second line for the name itself.
        let heading = gtk::Label::new(Some("File name"));
        heading.set_xalign(0.0);
        heading.add_css_class("dim-label");
        heading.add_css_class("metric-key");
        text.append(&heading);

        let filename = gtk::Label::new(None);
        filename.set_xalign(0.0);
        filename.set_ellipsize(gtk::pango::EllipsizeMode::End);
        filename.set_max_width_chars(32);
        filename.add_css_class("info-title");
        text.append(&filename);

        metadata.append(&text);

        let details = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        details.set_hexpand(false);
        details.set_valign(gtk::Align::Center);
        details.set_visible(false);

        let mut metrics = Vec::<gtk::Box>::new();
        for (label, value) in [
            ("Taken", "—"),
            ("Camera", "—"),
            ("Dimensions", "—"),
            ("Size", "—"),
            ("Aperture", ""),
            ("ISO", ""),
            ("Shutter Speed", ""),
            ("Focal Length", ""),
        ] {
            let metric = gtk::Box::new(gtk::Orientation::Vertical, 1);
            let key = gtk::Label::new(Some(label));
            key.set_xalign(0.0);
            key.add_css_class("dim-label");
            key.add_css_class("metric-key");

            let val = gtk::Label::new(Some(value));
            val.set_xalign(0.0);
            val.set_ellipsize(gtk::pango::EllipsizeMode::End);
            val.add_css_class("metric-val");
            if label == "Camera" {
                val.set_max_width_chars(20);
            }

            metric.append(&key);
            metric.append(&val);
            details.append(&metric);
            metrics.push(metric);
        }
        metadata.append(&details);

        let actions = toolbar_action::row();
        actions.set_hexpand(false);
        actions.set_halign(gtk::Align::End);
        actions.set_valign(gtk::Align::Center);

        let favorite = action_button(icons::FAVOURITE, "Favourite", "Add to Favourites (Shift+F)");
        favorite.add_css_class("favorite-btn");

        let rating = gtk::MenuButton::new();
        // Keep the rating visible in the InfoBar (including lightbox) without
        // requiring a hover tooltip or opening the star picker.
        let rating_content = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        rating_content.set_valign(gtk::Align::Center);
        rating_content.set_halign(gtk::Align::Center);
        rating_content.set_margin_start(4);
        rating_content.set_margin_end(4);
        let rating_icon = gtk::Image::from_icon_name(icons::UNRATED);
        rating_content.append(&rating_icon);
        let rating_value = gtk::Label::new(None);
        rating_value.set_visible(false);
        rating_value.set_width_chars(3);
        rating_value.set_xalign(0.0);
        rating_value.add_css_class("rating-value");
        rating_content.append(&rating_value);
        rating.set_child(Some(&rating_content));
        configure_action_button(&rating, "Rating");
        rating.add_css_class("rating-btn");
        rating.set_tooltip_text(Some("Rate photo"));
        rating.set_direction(gtk::ArrowType::Up);

        let rating_popover = gtk::Popover::new();
        rating_popover.set_autohide(true);
        rating_popover.set_has_arrow(true);
        rating_popover.set_position(gtk::PositionType::Top);
        let rating_box = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        rating_box.set_margin_top(6);
        rating_box.set_margin_bottom(6);
        rating_box.set_margin_start(6);
        rating_box.set_margin_end(6);

        let mut rating_buttons = Vec::with_capacity(5);
        for value in 1..=5 {
            let star = gtk::Button::from_icon_name(icons::UNRATED);
            star.add_css_class("flat");
            star.set_size_request(30, 30);
            star.set_tooltip_text(Some(&format!("Rate {value} of 5")));
            let popover_for_click = rating_popover.clone();
            star.connect_clicked(move |_| popover_for_click.popdown());
            rating_box.append(&star);
            rating_buttons.push(star);
        }
        rating_popover.set_child(Some(&rating_box));
        rating.set_popover(Some(&rating_popover));

        let edit = action_button(icons::EDIT, "Edit", "Photo editor (Shift+E)");
        // Draw is used most, so it gets the pencil and opens straight there.
        let draw = action_button(icons::DRAW, "Draw", "Draw");

        let collage = action_button(icons::COLLAGE, "Collage", "New collage");
        let compare = action_button(
            icons::COMPARE,
            "Compare",
            "Compare (Shift+C)",
        );
        let photo_layout = Rc::new(Cell::new(crate::grid::PhotoLayout::Grid));
        // Lives in the header tools (`window/toolbar.rs`), not in this bar.
        let current_layout = photo_layout.get();
        let (_, _, tooltip) = icons::next_layout(current_layout);
        let icon = icons::current_layout_icon(current_layout);
        let view_toggle = toolbar_action::icon(icon, "Photo layout", tooltip);
        let layout_for_toggle = photo_layout.clone();
        view_toggle.connect_clicked(move |button| {
            let current = layout_for_toggle.get();
            let (layout, _, _) = icons::next_layout(current);
            crate::nav_transition_trace!(
                "stage=view_toggle_clicked current={current:?} requested={layout:?}"
            );
            layout_for_toggle.set(layout);
            update_photo_layout_button(button, layout);
        });

        let clear_saved_views = gio::SimpleAction::new("clear-saved-views", None);
        let right_click = gtk::GestureClick::new();
        right_click.set_button(3);
        let clear_for_right_click = clear_saved_views.clone();
        right_click.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            clear_for_right_click.activate(None);
        });
        view_toggle.add_controller(right_click);

        let add_to_album =
            toolbar_action::menu(icons::ADD_TO_ALBUM, "Add to Album", "Add to Album");

        // Direct grid-size slider; keep the trough free of overlay widgets
        // so pointer motion and dragging stay with GtkScale.
        let grid_zoom = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 7.0, 1.0);
        grid_zoom.add_css_class("infobar-zoom");
        grid_zoom.set_draw_value(false);
        // Grid has exactly eight canonical thumbnail sizes. Let the Scale
        // itself own that discrete contract instead of emitting fractional
        // values that are immediately rounded by the gallery and echoed back
        // into the same thumb during a drag.
        grid_zoom.set_round_digits(0);
        grid_zoom.set_width_request(64);
        grid_zoom.set_hexpand(false);
        grid_zoom.set_valign(gtk::Align::Center);
        grid_zoom.set_tooltip_text(Some(
            "Thumbnail size (Ctrl + wheel)",
        ));

        // Observe centre clicks without placing another widget on the trough.
        // The gesture never claims the sequence, so GtkScale owns dragging.
        let grid_zoom_reset = gtk::GestureClick::new();
        grid_zoom_reset.set_button(1);
        grid_zoom_reset.set_propagation_phase(gtk::PropagationPhase::Capture);
        grid_zoom.add_controller(grid_zoom_reset.clone());

        let one_to_one = gtk::ToggleButton::with_label("1:1");
        configure_action_button(&one_to_one, "Actual size");
        one_to_one.add_css_class("one-to-one-btn");
        one_to_one.set_tooltip_text(Some("Actual size (100%)"));

        let rotate = action_button(
            icons::ROTATE,
            "Rotate",
            "Rotate clockwise (right-click to reverse)",
        );

        let export = action_button(icons::EXPORT, "Export", "Export photo (Shift+X)");

        let import_photos = action_button(
            icons::IMPORT,
            "Import",
            "Import from camera or SD card",
        );

        let more = action_button(icons::SETTINGS, "Settings", "Settings (Shift+S)");

        let print = action_button(icons::PRINT, "Print", "Print photo (Shift+P)");

        actions.append(&grid_zoom);
        actions.append(&favorite);
        actions.append(&rating);
        actions.append(&edit);
        actions.append(&draw);
        actions.append(&properties_button);
        actions.append(&collage);
        actions.append(&compare);
        actions.append(&add_to_album);
        actions.append(&one_to_one);
        actions.append(&rotate);
        actions.append(&export);
        actions.append(&import_photos);
        actions.append(&more);
        actions.append(&print);
        // Move the same controls into a labelled drawer on compact windows.
        // Reusing them preserves their signal handlers, sensitivity and menus.
        let overflow =
            toolbar_action::menu(icons::MORE, "More photo actions", "More photo actions");
        overflow.set_direction(gtk::ArrowType::Up);
        overflow.set_has_tooltip(false);
        overflow.add_css_class("photo-actions-overflow");
        let overflow_popover = gtk::Popover::new();
        overflow_popover.add_css_class("photo-actions-popover");
        overflow_popover.set_autohide(true);
        overflow_popover.set_has_arrow(false);
        let overflow_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        overflow_box.add_css_class("photo-actions-menu");
        let show_only_menu = Rc::new(Cell::new(false));
        let hide_buttons_option = gtk::CheckButton::with_label("Hide all toolbar actions");
        let show_only_menu_for_toggle = show_only_menu.clone();
        hide_buttons_option.connect_toggled(move |check| {
            show_only_menu_for_toggle.set(check.is_active());
        });
        let preferences: Rc<RefCell<Option<Vec<bool>>>> = Rc::new(RefCell::new(
            connection
                .as_ref()
                .and_then(|db| {
                    crate::db::setting(&db.borrow(), "infobar_visible_actions")
                        .ok()
                        .flatten()
                })
                .and_then(|value| serde_json::from_str::<Vec<bool>>(&value).ok())
                .and_then(migrate_visible_actions),
        ));
        let preferences_changed = Rc::new(Cell::new(false));
        let toolbar_order = ToolbarOrder::new(connection.clone());
        let customise_dialog = adw::Dialog::builder()
            .title("Customise toolbar")
            .content_width(400)
            .content_height(656)
            .build();
        let header = adw::HeaderBar::new();
        header.set_decoration_layout(Some(":close"));
        let done = gtk::Button::with_label("Done");
        done.connect_clicked({
            let dialog = customise_dialog.downgrade();
            move |_| {
                if let Some(dialog) = dialog.upgrade() {
                    dialog.close();
                }
            }
        });
        done.add_css_class("suggested-action");
        let restore = gtk::Button::with_label("Restore defaults");
        restore.add_css_class("flat");
        let footer = gtk::CenterBox::new();
        footer.add_css_class("toolbar-customise-footer");
        footer.set_start_widget(Some(&restore));
        footer.set_end_widget(Some(&done));

        let dialog_body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let options = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        options.add_css_class("toolbar-customise-options");
        options.append(&hide_buttons_option);
        let visibility_heading = gtk::Label::new(Some("Show in toolbar"));
        visibility_heading.add_css_class("dim-label");
        visibility_heading.set_hexpand(true);
        visibility_heading.set_xalign(1.0);
        visibility_heading.set_margin_end(16);
        options.append(&visibility_heading);
        dialog_body.append(&options);
        dialog_body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let choices_scroll = gtk::ScrolledWindow::new();
        choices_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        choices_scroll.set_vexpand(true);
        choices_scroll.set_child(Some(&toolbar_order.list));
        dialog_body.append(&choices_scroll);

        let dialog_view = adw::ToolbarView::new();
        dialog_view.add_top_bar(&header);
        dialog_view.set_content(Some(&dialog_body));
        dialog_view.add_bottom_bar(&gtk::Separator::new(gtk::Orientation::Horizontal));
        dialog_view.add_bottom_bar(&footer);
        customise_dialog.set_child(Some(&dialog_view));

        let choice_controls: Rc<RefCell<Vec<gtk::CheckButton>>> = Rc::new(RefCell::new(Vec::new()));
        let syncing = Rc::new(Cell::new(false));
        restore.connect_clicked({
            let prefs = preferences.clone();
            let db = connection.clone();
            let order = toolbar_order.clone();
            let syncing = syncing.clone();
            let hide_buttons = hide_buttons_option.clone();
            let changed = preferences_changed.clone();
            move |_| {
                syncing.set(true);
                order.restore_defaults();
                syncing.set(false);
                hide_buttons.set_active(false);
                *prefs.borrow_mut() = None;
                changed.set(true);
                if let Some(db) = &db {
                    let _ = crate::db::set_setting(&db.borrow(), "infobar_visible_actions", "");
                }
            }
        });

        let overflow_actions = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let overflow_scroll = gtk::ScrolledWindow::new();
        overflow_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        overflow_scroll.set_max_content_height(340);
        overflow_scroll.set_propagate_natural_height(true);
        overflow_scroll.set_propagate_natural_width(true);
        overflow_scroll.set_overlay_scrolling(false);
        overflow_scroll.set_child(Some(&overflow_actions));
        // GTK can scroll a focused row sideways during popup reallocation
        // even with the horizontal scrollbar hidden. More scrolls vertically.
        overflow_scroll.hadjustment().connect_value_changed({
            let scroll = overflow_scroll.downgrade();
            move |adjustment| {
                let Some(scroll) = scroll.upgrade() else {
                    return;
                };
                let start = if scroll.direction() == gtk::TextDirection::Rtl {
                    (adjustment.upper() - adjustment.page_size()).max(adjustment.lower())
                } else {
                    adjustment.lower()
                };
                if adjustment.value() != start {
                    adjustment.set_value(start);
                }
            }
        });
        let overflow_section = gtk::Box::new(gtk::Orientation::Vertical, 0);
        overflow_section.append(&overflow_scroll);
        overflow_section.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        overflow_box.append(&overflow_section);
        // A visible scroller reserves room for its scrollbar even with no action rows.
        let update_overflow_section = {
            let actions = overflow_actions.clone();
            move || {
                let has_actions =
                    std::iter::successors(actions.first_child(), gtk::Widget::next_sibling)
                        .any(|row| row.get_visible());
                overflow_section.set_visible(has_actions);
            }
        };
        overflow_popover.connect_show({
            let update = update_overflow_section.clone();
            move |_| update()
        });
        let mode_label = gtk::Label::new(None);
        let quick_toggle = photo_action_menu_button(icons::MORE, &mode_label);
        quick_toggle.update_relation(&[gtk::accessible::Relation::LabelledBy(&[
            mode_label.upcast_ref()
        ])]);
        hide_buttons_option
            .bind_property("active", &mode_label, "label")
            .transform_to(|_, menu_only: bool| {
                Some(if menu_only {
                    "Show toolbar"
                } else {
                    "Hide toolbar"
                })
            })
            .sync_create()
            .build();
        quick_toggle.connect_clicked({
            let option = hide_buttons_option.clone();
            move |_| option.set_active(!option.is_active())
        });
        let customise =
            photo_action_menu_button("view-list-symbolic", &gtk::Label::new(Some("Customise…")));
        customise.update_property(&[gtk::accessible::Property::Label("Customise toolbar")]);
        customise.connect_clicked({
            let overflow_popover = overflow_popover.downgrade();
            let root = root.downgrade();
            let dialog = customise_dialog.clone();
            move |_| {
                if let (Some(popover), Some(root)) = (overflow_popover.upgrade(), root.upgrade()) {
                    popover.popdown();
                    dialog.present(Some(&root));
                }
            }
        });
        overflow_box.append(&customise);
        overflow_box.append(&quick_toggle);

        let overflow_entries: Vec<(gtk::Widget, gtk::Box)> = [
            (grid_zoom.clone().upcast(), "Zoom"),
            (favorite.clone().upcast(), "Favourites"),
            (rating.clone().upcast(), "Rate"),
            (edit.clone().upcast(), "Edit"),
            (collage.clone().upcast(), "Collage"),
            (add_to_album.clone().upcast(), "Add to Album"),
            (one_to_one.clone().upcast(), "100%"),
            (rotate.clone().upcast(), "Rotate"),
            (export.clone().upcast(), "Export"),
            (import_photos.clone().upcast(), "Import"),
            (more.clone().upcast(), "Settings"),
            (print.clone().upcast(), "Print"),
            (draw.clone().upcast(), "Draw"),
            (compare.clone().upcast(), "Compare"),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (control, title)): (usize, (gtk::Widget, &str))| {
            let row = photo_action_menu_row(title);
            if control.is::<gtk::Scale>() {
                row.prepend(&photo_menu_icon(icons::ZOOM_IN));
            }
            make_photo_action_row_clickable(&row, &control);
            if title != "Rotate" && title != "Favourites" {
                if let Some(button) = control.downcast_ref::<gtk::Button>() {
                    let popover = overflow_popover.downgrade();
                    button.connect_clicked(move |_| {
                        if let Some(popover) = popover.upgrade() {
                            popover.popdown();
                        }
                    });
                }
            }
            let check = gtk::CheckButton::new();
            check.set_active(
                preferences
                    .borrow()
                    .as_ref()
                    .map_or(index != 9, |values| values[index]),
            );
            check.connect_toggled({
                let prefs = preferences.clone();
                let controls = choice_controls.clone();
                let db = connection.clone();
                let syncing = syncing.clone();
                let changed = preferences_changed.clone();
                move |_| {
                    if syncing.get() {
                        return;
                    }
                    let values: Vec<bool> = controls
                        .borrow()
                        .iter()
                        .map(|item| item.is_active())
                        .collect();
                    if let Some(db) = &db {
                        let _ = crate::db::set_setting(
                            &db.borrow(),
                            "infobar_visible_actions",
                            &serde_json::to_string(&values).unwrap_or_default(),
                        );
                    }
                    *prefs.borrow_mut() = Some(values);
                    changed.set(true);
                }
            });
            choice_controls.borrow_mut().push(check.clone());
            let icon = if control.is::<gtk::Scale>() {
                gtk::Image::from_icon_name(icons::ZOOM_IN).upcast()
            } else if &control == rating.upcast_ref::<gtk::Widget>() {
                mirror_toolbar_icon(&rating_icon).upcast()
            } else if &control == one_to_one.upcast_ref::<gtk::Widget>() {
                // Keep the action names aligned with the 16 px icon column.
                let slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                slot.set_width_request(16);
                let preview = gtk::Overlay::new();
                preview.set_child(Some(&slot));
                preview.add_overlay(&gtk::Label::new(one_to_one.label().as_deref()));
                preview.upcast()
            } else {
                mirror_toolbar_icon(&control).upcast()
            };
            toolbar_order.add(title, &check, &icon, &control, &row, index != 9);
            (control, row)
        })
        .collect();

        // Leave room for the live slider and value column when Zoom moves into More.
        overflow_entries[0]
            .1
            .bind_property("visible", &overflow_scroll, "width-request")
            .transform_to(|_, zoom_visible: bool| Some(if zoom_visible { 188_i32 } else { -1 }))
            .sync_create()
            .build();

        for index in toolbar_order.indices() {
            overflow_actions.append(&overflow_entries[index].1);
        }
        // Keep the 34 px icon column aligned in More. The same rating value
        // sits beside the row label there and returns inside the toolbar button.
        rating.connect_parent_notify({
            let row = overflow_entries[2].1.downgrade();
            let value = rating_value.clone();
            move |button| {
                let (Some(parent), Some(row)) = (button.parent(), row.upgrade()) else {
                    return;
                };
                let target = if parent == *row.upcast_ref::<gtk::Widget>() {
                    &row
                } else {
                    &rating_content
                };
                if let Some(current) = value.parent().and_downcast::<gtk::Box>() {
                    if &current != target {
                        current.remove(&value);
                        target.append(&value);
                    }
                }
            }
        });
        overflow_popover.set_child(Some(&overflow_box));

        overflow.set_popover(Some(&overflow_popover));
        rating.set_create_popup_func({
            let overflow = overflow.downgrade();
            let picker = rating_popover.clone();
            move |button| {
                if let Some(overflow) = overflow.upgrade() {
                    present_infobar_picker(button, &picker, &overflow);
                }
            }
        });
        // Keep the menu reachable even when every action fits in the row; it
        // also contains the option to collapse the toolbar for metadata.
        overflow.set_visible(true);
        actions.append(&overflow);
        let utilities = toolbar_action::row();
        utilities.set_visible(false);
        actions.insert_child_after(&utilities, Some(&print));
        let utility_row = photo_action_menu_row("Screensaver");
        make_photo_action_row_clickable(&utility_row, utilities.upcast_ref());
        utility_row.set_visible(false);
        let utilities_for_resize = utilities.clone();
        trailing.append(&actions);
        let zoom_separator = toolbar_separator();
        actions.insert_child_after(&zoom_separator, Some(&grid_zoom));
        // The action buttons are the controls that must always remain usable.
        // On narrow windows, reclaim space from optional metadata first, then
        // from filename/preview presentation. This prevents the bar's natural
        // minimum width from making the application appear clipped.
        let has_photo = Rc::new(Cell::new(false));
        let has_photo_for_resize = has_photo.clone();
        let details_for_resize = details.clone();
        let text_for_resize = text.clone();
        let preview_for_resize = preview.clone();
        // Reveal secondary actions progressively as the bar gains room. The
        // old all-or-nothing 900px switch hid every secondary action on a
        // window only slightly narrower than that threshold, even when the
        // wide middle of the bar was visibly empty.
        let visible_action_count = Cell::new((usize::MAX, false));
        // When the bar reaches its minimum width, its rightmost control moves
        // into the drawer, one at a time; they come back in reverse order.
        // This applies to every control in the bar (automatic layout, the
        // user's "Show in InfoBar" choice, Properties, utilities and menu
        // actions), so no choice of buttons can stop the window shrinking.
        // The drawer button itself always stays.
        let squeezed_actions: Rc<RefCell<Vec<gtk::Widget>>> = Rc::new(RefCell::new(Vec::new()));
        let squeeze_homes: SqueezeHomes = Rc::new(RefCell::new(Vec::new()));
        let properties_row = photo_action_menu_row("Properties");
        properties_row.set_visible(false);
        make_photo_action_row_clickable(&properties_row, properties_button.upcast_ref());
        overflow_actions.append(&properties_row);
        overflow_actions.append(&utility_row);
        squeeze_homes.borrow_mut().push((
            properties_button.clone().upcast(),
            properties_row,
            Rc::new(Cell::new(true)),
        ));
        let squeezed_for_resize = squeezed_actions.clone();
        let homes_for_resize = squeeze_homes.clone();
        let squeeze_generation = Cell::new(0usize);
        let show_only_menu_for_resize = show_only_menu.clone();
        let hide_buttons_option_for_resize = hide_buttons_option.clone();
        let grid_zoom_for_resize = grid_zoom.clone();
        let menu_zoom_width = 76;
        let overflow_actions_for_resize = overflow_actions.clone();
        let selection_mode_for_resize = selection_mode.clone();
        let layout_for_resize = layout.clone();
        let selection_actions_for_resize = selection_actions.clone();
        let labelled_strip_width = selection_labelled_width.clone();
        let actions_for_resize = actions.clone();
        let overflow_for_resize = overflow.clone();
        let order_for_resize = toolbar_order.clone();
        let applied_order = Cell::new(usize::MAX);
        crate::frame_watch::watch(&root, move |bar, _| {
            let overflow = &overflow_for_resize;
            if selection_mode_for_resize.get() {
                for (index, (control, row)) in overflow_entries.iter().enumerate() {
                    if control.parent().as_ref() == Some(actions_for_resize.upcast_ref()) {
                        actions_for_resize.remove(control);
                        if index == 0 {
                            grid_zoom_for_resize.set_width_request(menu_zoom_width);
                            row.append(control);
                        } else {
                            row.insert_child_after(control, None::<&gtk::Widget>);
                        }
                    }
                    row.set_visible(
                        control.get_visible()
                            && control.parent().as_ref() == Some(row.upcast_ref()),
                    );
                }
                utility_row.set_visible(false);
                if overflow.is_active() {
                    update_overflow_section();
                }
                visible_action_count.set((usize::MAX, !show_only_menu_for_resize.get()));
                fit_selection_strip_labels(
                    &layout_for_resize,
                    &selection_actions_for_resize,
                    &labelled_strip_width,
                );
                return glib::ControlFlow::Continue;
            }
            // Keep the open drawer stable while interacting with its controls.
            // Reparenting during popup allocation can dismiss nested actions.
            let hide_all = show_only_menu_for_resize.get();
            let mode_changed = visible_action_count.get().1 != hide_all;
            for (control, row) in &overflow_entries {
                row.set_visible(
                    control.get_visible() && control.parent().as_ref() == Some(row.upcast_ref()),
                );
            }
            zoom_separator.set_visible(!hide_all && grid_zoom_for_resize.get_visible());
            let screensaver_visible = utilities_for_resize
                .first_child()
                .is_some_and(|button| button.get_visible());
            utilities_for_resize.set_visible(screensaver_visible);
            utility_row.set_visible(
                screensaver_visible
                    && utilities_for_resize.parent().as_ref() == Some(utility_row.upcast_ref()),
            );
            let keep_menu_stable = overflow.is_active() && !mode_changed;
            let width = bar.width();
            if width > 0 {
                // Keep zoom and the three common photo controls directly
                // available. Promote secondary controls in pairs as the bar
                // grows, while preserving the overflow drawer for the rest.
                let visible_count = match width {
                    ..=639 => 0,
                    640..=759 => 2,
                    760..=899 => 4,
                    900..=1199 => 6,
                    _ => overflow_entries.len(),
                };
                let order: Vec<_> = order_for_resize
                    .indices()
                    .into_iter()
                    .filter(|&index| index < ACTION_COUNT)
                    .collect();
                let position = |index: usize| {
                    order
                        .iter()
                        .position(|&entry| entry == index)
                        .unwrap_or(index)
                };
                let manual = preferences.borrow().clone();
                let mask = manual
                    .as_ref()
                    .map(|values| {
                        values
                            .iter()
                            .enumerate()
                            .fold(0usize, |mask, (i, &visible)| {
                                mask | ((visible as usize) << i)
                            })
                    })
                    .unwrap_or(usize::MAX);
                let wanted = |index: usize| {
                    !hide_all
                        && manual.as_ref().map_or_else(
                            || (index != 9 || width >= 2560) && position(index) < 4 + visible_count,
                            |values| values[index],
                        )
                };
                if !keep_menu_stable {
                    // The bar's minimum is the window's floor. When it is
                    // reached, move the rightmost control into the drawer;
                    // give one back only once it fits with room to spare,
                    // so the toolbar never flips between two layouts.
                    const SPARE: i32 = 24;
                    const SPACING: i32 = 6;
                    let movable = |widget: &gtk::Widget| {
                        overflow_entries
                            .iter()
                            .any(|(control, _)| control == widget)
                            || widget == utilities_for_resize.upcast_ref::<gtk::Widget>()
                            || homes_for_resize
                                .borrow()
                                .iter()
                                .any(|(home, _, _)| home == widget)
                    };
                    let width_of = |widget: &gtk::Widget| {
                        widget.measure(gtk::Orientation::Horizontal, -1).0 + SPACING
                    };
                    let mut stack = squeezed_for_resize.borrow().clone();
                    let mut changed = false;
                    let mut spare = width - bar.measure(gtk::Orientation::Horizontal, -1).0;
                    let mut candidate = overflow.prev_sibling();
                    while spare < SPARE {
                        let mut found = None;
                        while let Some(widget) = candidate {
                            candidate = widget.prev_sibling();
                            if widget.get_visible() && !stack.contains(&widget) && movable(&widget)
                            {
                                found = Some(widget);
                                break;
                            }
                        }
                        let Some(widget) = found else { break };
                        spare += width_of(&widget);
                        stack.push(widget);
                        changed = true;
                    }
                    // One per frame, so each returns to its own place.
                    if !changed {
                        if let Some(last) = stack.last() {
                            if spare >= width_of(last) + 2 * SPARE {
                                stack.pop();
                                changed = true;
                            }
                        }
                    }
                    if changed {
                        squeezed_for_resize.replace(stack);
                        squeeze_generation.set(squeeze_generation.get().wrapping_add(1));
                    }
                }
                let squeezed_out = squeezed_for_resize.borrow().clone();
                let state = (
                    (visible_count ^ mask ^ if width >= 2560 { 1 << 16 } else { 0 })
                        ^ (squeeze_generation.get() << 20),
                    hide_all,
                );
                let preference_changed = preferences_changed.replace(false);
                let order_changed = applied_order.get() != order_for_resize.generation.get();
                let layout_changed = (!keep_menu_stable || preference_changed)
                    && (visible_action_count.replace(state) != state || order_changed);
                if layout_changed {
                    applied_order.set(order_for_resize.generation.get());
                    if hide_all || squeezed_out.contains(utilities_for_resize.upcast_ref()) {
                        if utilities_for_resize.parent().as_ref()
                            == Some(actions_for_resize.upcast_ref())
                        {
                            actions_for_resize.remove(&utilities_for_resize);
                            utility_row.prepend(&utilities_for_resize);
                        }
                    } else if utilities_for_resize.parent().as_ref()
                        == Some(utility_row.upcast_ref())
                    {
                        utility_row.remove(&utilities_for_resize);
                        actions_for_resize.insert_child_after(
                            &utilities_for_resize,
                            overflow.prev_sibling().as_ref(),
                        );
                    }
                    utility_row.set_visible(
                        utilities_for_resize.parent().as_ref() == Some(utility_row.upcast_ref())
                            && utilities_for_resize.first_child().is_some(),
                    );
                    let mut previous: Option<gtk::Widget> = None;
                    for &index in &order {
                        let (control, row) = &overflow_entries[index];
                        if let Some(menu) = control.downcast_ref::<gtk::MenuButton>() {
                            if menu.is_active() {
                                menu.popdown();
                            }
                        }
                        // Import stays in the menu even when all photo controls fit.
                        let in_toolbar = wanted(index) && !squeezed_out.contains(control);
                        row.set_visible(!in_toolbar && control.get_visible());
                        let parent = control.parent();
                        if in_toolbar {
                            if parent.as_ref() == Some(row.upcast_ref::<gtk::Widget>()) {
                                row.remove(control);
                                if index == 0 {
                                    grid_zoom_for_resize.set_width_request(64);
                                }
                                actions_for_resize.insert_child_after(control, previous.as_ref());
                            } else if parent.is_none() {
                                actions_for_resize.insert_child_after(control, previous.as_ref());
                            }
                            actions_for_resize.reorder_child_after(control, previous.as_ref());
                            previous = Some(control.clone());
                        } else {
                            if parent.as_ref()
                                == Some(actions_for_resize.upcast_ref::<gtk::Widget>())
                            {
                                actions_for_resize.remove(control);
                                if index == 0 {
                                    grid_zoom_for_resize.set_width_request(menu_zoom_width);
                                    row.append(control);
                                } else {
                                    row.insert_child_after(control, None::<&gtk::Widget>);
                                }
                            } else if parent.is_none() {
                                if index == 0 {
                                    grid_zoom_for_resize.set_width_request(menu_zoom_width);
                                    row.append(control);
                                } else {
                                    row.insert_child_after(control, None::<&gtk::Widget>);
                                }
                            }
                        }
                    }
                    zoom_separator.set_visible(!hide_all && grid_zoom_for_resize.get_visible());
                    if !hide_all {
                        actions_for_resize
                            .reorder_child_after(&zoom_separator, Some(&grid_zoom_for_resize));
                    }
                    overflow.set_visible(true);
                    hide_buttons_option_for_resize.set_active(hide_all);
                }
                if !keep_menu_stable {
                    // Properties and menu actions follow the same squeeze.
                    for (widget, row, wants_bar) in homes_for_resize.borrow().iter() {
                        let in_bar =
                            widget.parent().as_ref() == Some(actions_for_resize.upcast_ref());
                        let in_row = widget.parent().as_ref() == Some(row.upcast_ref());
                        let squeezed = squeezed_out.contains(widget);
                        if in_bar && squeezed {
                            actions_for_resize.remove(widget);
                            row.prepend(widget);
                        } else if in_row && !squeezed && wants_bar.get() {
                            row.remove(widget);
                            actions_for_resize
                                .insert_child_after(widget, overflow.prev_sibling().as_ref());
                        }
                        row.set_visible(
                            widget.get_visible()
                                && widget.parent().as_ref() == Some(row.upcast_ref()),
                        );
                    }
                }
                if layout_changed || !keep_menu_stable && order_changed {
                    let rows = order_for_resize.rows.borrow();
                    let ordered = order_for_resize.indices();
                    order_configured_widgets(
                        &overflow_actions_for_resize,
                        ordered.iter().map(|&i| rows[i].menu_row.upcast_ref()),
                    );
                    order_configured_widgets(
                        &actions_for_resize,
                        ordered.iter().map(|&i| &rows[i].control),
                    );
                    if !hide_all {
                        actions_for_resize
                            .reorder_child_after(&zoom_separator, Some(&grid_zoom_for_resize));
                    }
                }
                // GTK caches label measurements. Only eight small metrics are
                // considered; no photo I/O or catalog queries run during resize.
                let mut available = metadata_viewport.width();
                // The selected photo preview has priority over optional
                // metadata. Reserve its fixed footprint first so photos with
                // many populated fields do not lose their thumbnail while
                // photos with sparse metadata keep showing one.
                let show_preview = has_photo_for_resize.get() && available >= 56;
                if show_preview {
                    available -= 56;
                }
                let filename_minimum = 100;
                let show_text = has_photo_for_resize.get() && available >= filename_minimum;
                text_for_resize.set_visible(show_text);
                if show_text {
                    available -= filename_minimum;
                }
                let mut visible_metrics = 0;
                // Taken is essential, then exposure fields, size/dimensions,
                // and finally the longer camera name. Visual order stays fixed.
                for index in [0, 4, 5, 6, 7, 3, 2, 1] {
                    let metric = &metrics[index];
                    let value = metric.last_child().and_downcast::<gtk::Label>().unwrap();
                    let heading = metric.first_child().unwrap();
                    let required = heading
                        .measure(gtk::Orientation::Horizontal, -1)
                        .1
                        .max(value.measure(gtk::Orientation::Horizontal, -1).1);
                    let gap = if show_text || visible_metrics > 0 {
                        16
                    } else {
                        0
                    };
                    let show = has_photo_for_resize.get()
                        && !value.text().is_empty()
                        && available >= required + gap;
                    metric.set_visible(show);
                    if show {
                        metric.set_width_request(required);
                        available -= required + gap;
                        visible_metrics += 1;
                    }
                }
                details_for_resize.set_visible(visible_metrics > 0);
                preview_for_resize.set_visible(show_preview);
            }
            if overflow.is_active() {
                update_overflow_section();
            }
            glib::ControlFlow::Continue
        });
        Self {
            root,
            utilities,
            preview,
            metadata,
            metadata_stack,
            selection_count,
            selection_controls,
            selection_actions,
            selection_action_parents: RefCell::new(Vec::new()),
            actions,
            trailing,
            overflow,
            selection_mode,
            selection_labelled_width,
            selection_thumbnails,
            selection_rendered_ids: RefCell::new(Vec::new()),
            selection_remove,
            selection_clear,
            filename,
            preview_photo_id: Rc::new(Cell::new(0)),
            preview_thumbnail_notify: RefCell::new(None),
            details,
            favorite,
            rating,
            rating_icon,
            rating_value,
            rating_buttons,
            edit,
            draw,
            collage,
            compare,
            view_toggle,
            photo_layout,
            clear_saved_views,
            add_to_album,
            one_to_one,
            rotate,
            export,
            import_photos,
            more,
            print,
            overflow_popover,
            overflow_actions,
            toolbar_order,
            #[cfg(test)]
            customise_dialog,
            menu_only_option: hide_buttons_option,
            visibility_connection: connection,
            properties_button,
            squeezed_actions,
            squeeze_homes,
            grid_zoom,
            grid_zoom_reset,
            has_photo,
            presentation: RefCell::new(InfoBarPresentation::new()),
            applied: RefCell::new(None),
            written: RefCell::new(None),
            selection_photos: RefCell::new(Vec::new()),
        }
    }
}

/// The InfoBar's interface: callers report what happened and the
/// presentation model (`infobar::presentation`) decides what is shown.
impl InfoBar {
    /// The gallery's focused photo changed.
    pub(crate) fn show_gallery_focus(&self, photo: Option<&PhotoObject>) {
        self.dispatch(
            InfoBarEvent::GalleryFocus(photo.map(PhotoObject::id)),
            photo,
        );
    }

    /// The gallery's selection changed: its size and a bounded sample.
    pub(crate) fn show_gallery_selection(&self, count: usize, photos: &[PhotoObject]) {
        let sample = self.remember_selection(count, photos);
        self.dispatch(InfoBarEvent::GallerySelection(sample), None);
    }

    /// The date browser handed the gallery selection back.
    pub(crate) fn show_date_browser_selection(&self, count: usize, photos: &[PhotoObject]) {
        let sample = self.remember_selection(count, photos);
        self.dispatch(InfoBarEvent::DateBrowserSelection(sample), None);
    }

    pub(crate) fn set_lightbox_shown(&self, shown: bool) {
        self.dispatch(InfoBarEvent::LightboxShown(shown), None);
    }

    /// The lightbox moved to `photo`.
    pub(crate) fn show_lightbox_photo(&self, photo: &PhotoObject) {
        self.dispatch(InfoBarEvent::LightboxPhoto(photo.id()), Some(photo));
    }

    /// Photos are picked in the viewer's photostrip from now on, until the
    /// open photo changes or the viewer closes.
    pub(crate) fn start_viewer_picking(&self) {
        self.dispatch(InfoBarEvent::ViewerPicking, None);
    }

    pub(crate) fn viewer_picking(&self) -> bool {
        self.presentation.borrow().viewer_picking()
    }

    pub(crate) fn set_date_overview_shown(&self, shown: bool) {
        self.dispatch(InfoBarEvent::DateOverviewShown(shown), None);
    }

    pub(crate) fn set_page(&self, page: InfoBarPage) {
        self.dispatch(InfoBarEvent::Page(page), None);
    }

    /// `photo`'s facts changed; it becomes the shown photo and is rewritten.
    pub(crate) fn photo_updated(&self, photo: &PhotoObject) {
        self.dispatch(InfoBarEvent::PhotoUpdated(photo.id()), Some(photo));
    }

    /// New thumbnails of these photos are there: the shown photo's preview may
    /// have been a stand-in.
    pub(crate) fn thumbnails_landed(&self, paths: &[PathBuf]) {
        let shown = self.written.borrow().as_ref().and_then(|written| {
            let path = written.photo.path();
            let landed = paths
                .iter()
                .any(|landed| landed.as_os_str() == path.as_str());
            landed.then(|| written.photo.clone())
        });
        let Some(photo) = shown else {
            return;
        };
        let preview = PreviewInputs::of(&photo);
        let mut written = self.written.borrow_mut();
        let Some(written) = written.as_mut().filter(|w| w.preview != preview) else {
            return;
        };
        self.write_preview(&photo, &preview);
        written.preview = preview;
    }

    /// No photo to show (library switched, photo trashed).
    pub(crate) fn clear_photo(&self) {
        self.dispatch(InfoBarEvent::PhotoCleared, None);
    }

    /// The current photo: the one the metadata page shows, which the photo
    /// actions (marks, rotate, edit, export, print, albums, Properties)
    /// anchor on. The presentation model's precedence decides it, so it can
    /// never disagree with what is on screen. `None` while no photo is shown,
    /// including after an empty selection or the date overview cleared it.
    pub(crate) fn current_photo(&self) -> Option<PhotoObject> {
        let id = self.presentation.borrow().target().photo?;
        self.written
            .borrow()
            .as_ref()
            .map(|written| written.photo.clone())
            .filter(|photo| photo.id() == id)
            // A photo opened from outside the library has no catalogue row
            // for the actions to write to.
            .filter(|photo| PhotoKind::of(photo) != PhotoKind::Outside)
    }

    /// The photo the InfoBar shows, of any kind: what Edit, Draw, Export and
    /// Print act on (each asks `PhotoKind::capabilities`).
    /// An outside photo's editor saves a copy instead of a recipe.
    pub(crate) fn shown_photo(&self) -> Option<PhotoObject> {
        let id = self.presentation.borrow().target().photo?;
        self.written
            .borrow()
            .as_ref()
            .map(|written| written.photo.clone())
            .filter(|photo| photo.id() == id)
    }

    fn remember_selection(&self, count: usize, photos: &[PhotoObject]) -> SelectionSample {
        self.selection_photos.replace(photos.to_vec());
        SelectionSample::new(count, photos.iter().map(PhotoObject::id).collect())
    }

    fn dispatch(&self, event: InfoBarEvent, provided: Option<&PhotoObject>) {
        let rewrite_photo = matches!(
            event,
            InfoBarEvent::PhotoUpdated(_) | InfoBarEvent::PhotoCleared
        );
        self.presentation.borrow_mut().handle(event);
        self.apply(provided, rewrite_photo);
    }

    /// Write the presentation target, touching only what changed. A photo
    /// is rewritten when another object is shown or its facts changed;
    /// showing the same object again writes nothing.
    fn apply(&self, provided: Option<&PhotoObject>, rewrite_photo: bool) {
        let target = self.presentation.borrow().target();
        let last = self.applied.borrow().clone();
        if last.as_ref().map(|last| last.collage) != Some(target.collage) {
            self.write_collage(&target);
        }
        if last.as_ref().map(|last| &last.mode) != Some(&target.mode) {
            match &target.mode {
                InfoBarMode::Metadata => self.write_metadata_mode(),
                InfoBarMode::Selection(sample) => {
                    let photos = self.selection_photos.borrow().clone();
                    let photos = sample
                        .ids
                        .iter()
                        .filter_map(|id| photos.iter().find(|photo| photo.id() == *id).cloned())
                        .collect::<Vec<_>>();
                    self.write_selection_strip(sample.count, &photos);
                }
            }
        }
        let photo = target.photo.map(|id| self.photo_object(id, provided));
        // `Some(None)`: no object is known for the id; keep what is shown.
        if let Some(None) = photo {
            self.write_picture_actions(&target);
            self.applied.replace(Some(target));
            return;
        }
        let photo = photo.flatten();
        let changed =
            self.written.borrow().as_ref().map(|written| &written.photo) != photo.as_ref();
        if last.is_none() || rewrite_photo || changed {
            self.write_photo(photo.as_ref(), &target, last.is_none());
        }
        self.write_picture_actions(&target);
        self.applied.replace(Some(target));
    }

    /// Compare, Export and Print leave videos out, so they need a photo among
    /// what they act on: the selection, or the photo shown.
    fn write_picture_actions(&self, target: &InfoBarTarget) {
        let has_picture = match &target.mode {
            InfoBarMode::Selection(sample) => {
                sample.count > sample.ids.len()
                    || (self.selection_photos.borrow().iter())
                        .any(|photo| sample.ids.contains(&photo.id()) && !photo.is_clip())
            }
            InfoBarMode::Metadata => self.shown_photo().is_none_or(|photo| !photo.is_clip()),
        };
        self.compare
            .set_sensitive(has_picture && self.presentation.borrow().compare_enabled());
        let actions = has_picture && target.photo_actions_enabled();
        self.export.set_sensitive(actions);
        self.print.set_sensitive(actions);
    }

    /// The object for the target's photo id: the one the event carried,
    /// the one already shown, or one from the selection sample.
    fn photo_object(&self, id: i64, provided: Option<&PhotoObject>) -> Option<PhotoObject> {
        provided
            .filter(|photo| photo.id() == id)
            .cloned()
            .or_else(|| {
                self.written
                    .borrow()
                    .as_ref()
                    .map(|written| written.photo.clone())
                    .filter(|photo| photo.id() == id)
            })
            .or_else(|| {
                self.selection_photos
                    .borrow()
                    .iter()
                    .find(|photo| photo.id() == id)
                    .cloned()
            })
    }
}

impl InfoBar {
    /// Show a bounded strip of selected photos without reserving a fixed
    /// six-thumbnail width. GtkScrolledWindow clips to the width left over
    /// after the toolbar, count and Clear button.
    fn write_selection_strip(&self, count: usize, photos: &[PhotoObject]) {
        self.selection_count
            .set_text(&crate::window::format_count(count));
        if !self.selection_mode.replace(true) {
            self.dismiss_action_menus();
            let mut controls: Vec<gtk::Widget> = vec![
                self.favorite.clone().upcast(),
                self.rating.clone().upcast(),
                self.collage.clone().upcast(),
                self.add_to_album.clone().upcast(),
                self.export.clone().upcast(),
                self.print.clone().upcast(),
                self.compare.clone().upcast(),
            ];
            if let Some(screensaver) = self.utilities.first_child() {
                controls.push(screensaver);
            }
            let parents = controls
                .iter()
                .map(|control| {
                    (
                        control.clone(),
                        control.parent().unwrap().downcast::<gtk::Box>().unwrap(),
                        control.prev_sibling(),
                    )
                })
                .collect::<Vec<_>>();
            for (control, parent, _) in &parents {
                parent.remove(control);
                if parent != &self.actions && parent != &self.utilities {
                    parent.set_visible(false);
                }
            }
            for (index, title) in [
                (0, "Favourite"),
                (2, "Collage"),
                (3, "Add to Album"),
                (1, "Rating"),
                (4, "Export"),
                (5, "Print"),
                (7, "Screensaver"),
                (6, "Compare"),
            ]
            .into_iter()
            .filter(|(index, _)| *index < controls.len())
            {
                self.selection_actions.append(&controls[index]);
                let label = gtk::Label::new(Some(title));
                label.add_css_class("infobar-selection-action-label");
                controls[index]
                    .bind_property("sensitive", &label, "sensitive")
                    .sync_create()
                    .build();
                label.set_cursor_from_name(Some("pointer"));
                let click = gtk::GestureClick::new();
                let control = controls[index].downgrade();
                click.connect_released(move |_, _, _, _| {
                    if let Some(control) =
                        control.upgrade().filter(|control| control.is_sensitive())
                    {
                        if let Some(button) = control.downcast_ref::<gtk::Button>() {
                            button.emit_clicked();
                        } else if let Some(menu) = control.downcast_ref::<gtk::MenuButton>() {
                            menu.popup();
                        }
                    }
                });
                label.add_controller(click);
                self.selection_actions.append(&label);
            }
            self.selection_action_parents.replace(parents);
            // Fit before the first layout, so a narrow bar is never asked for
            // the labelled width; the tick callback refits on resizes.
            if let Some(layout) = self.root.first_child().and_downcast::<gtk::CenterBox>() {
                fit_selection_strip_labels(
                    &layout,
                    &self.selection_actions,
                    &self.selection_labelled_width,
                );
            }
            // Export acts on the whole selection (`anchored_export_jobs`).
            self.export.set_tooltip_text(Some("Export selected photos (Shift+X)"));
            self.print.set_tooltip_text(Some("Print selected photos (Shift+P)"));
            self.actions.remove(&self.overflow);
            self.trailing.append(&self.overflow);
            self.actions.set_visible(false);
            self.selection_actions.set_visible(true);
        }
        self.selection_controls.set_visible(true);

        // A selection of thousands only samples a bounded set of thumbnails.
        // When that sample has not changed, avoid repeated image decodes and
        // Gtk widget churn just because the selected count changed.
        let rendered_ids = photos.iter().map(PhotoObject::id).collect::<Vec<_>>();
        let needs_refresh =
            self.selection_rendered_ids.borrow().as_slice() != rendered_ids.as_slice();
        if needs_refresh {
            while let Some(child) = self.selection_thumbnails.first_child() {
                self.selection_thumbnails.remove(&child);
            }
            for photo in photos {
                let button = gtk::Button::new();
                button.add_css_class("infobar-selected-thumb");
                button.set_tooltip_text(Some(&format!("Deselect {}", photo.filename())));
                let thumbnail = gtk::Image::new();
                thumbnail.set_pixel_size(38);
                thumbnail.set_size_request(38, 38);
                // GtkImage::pixel-size applies to icons, not file pixbufs.
                // Decode at display size to preserve the InfoBar height.
                let pixbuf = photo
                    .cached_thumbnail_path()
                    .filter(|path| Path::new(path).is_file())
                    .and_then(|path| {
                        gdk_pixbuf::Pixbuf::from_file_at_scale(path, 38, 38, true).ok()
                    });
                if let Some(pixbuf) = pixbuf {
                    let texture = gtk::gdk::Texture::for_pixbuf(&pixbuf);
                    thumbnail.set_paintable(Some(&texture));
                } else {
                    thumbnail.set_icon_name(Some("image-x-generic-symbolic"));
                }
                button.set_child(Some(&thumbnail));
                let id = photo.id();
                let remove = self.selection_remove.clone();
                button.connect_clicked(move |_| {
                    if let Some(remove) = remove.borrow().as_ref() {
                        remove(id);
                    }
                });
                self.selection_thumbnails.append(&button);
            }
            *self.selection_rendered_ids.borrow_mut() = rendered_ids;
        }
        self.metadata_stack.set_visible_child_name("selection");
    }

    pub fn connect_selected_thumbnail_unselect(&self, remove: impl Fn(i64) + 'static) {
        self.selection_remove.replace(Some(Rc::new(remove)));
    }

    fn write_metadata_mode(&self) {
        if self.selection_mode.replace(false) {
            self.dismiss_action_menus();
            self.selection_actions.set_visible(false);
            for (control, parent, previous) in self.selection_action_parents.borrow_mut().drain(..)
            {
                self.selection_actions.remove(&control);
                let previous = previous
                    .filter(|sibling| sibling.parent().as_ref() == Some(parent.upcast_ref()));
                parent.insert_child_after(&control, previous.as_ref());
                if parent != self.actions && parent != self.utilities {
                    parent.set_visible(control.get_visible());
                }
            }
            while let Some(label) = self.selection_actions.first_child() {
                self.selection_actions.remove(&label);
            }
            self.export.set_tooltip_text(Some("Export photo (Shift+X)"));
            self.print.set_tooltip_text(Some("Print photo (Shift+P)"));
            self.trailing.remove(&self.overflow);
            self.actions.append(&self.overflow);
            self.actions.set_visible(true);
        }
        self.metadata_stack.set_visible_child_name("photo");
        self.selection_controls.set_visible(false);
    }

    /// Synchronize a restored section without emitting a user layout change.
    pub fn set_photo_layout(&self, layout: crate::grid::PhotoLayout) {
        self.photo_layout.set(layout);
        update_photo_layout_button(&self.view_toggle, layout);
    }

    pub fn connect_photo_layout(&self, changed: impl Fn(crate::grid::PhotoLayout) + 'static) {
        let layout = self.photo_layout.clone();
        self.view_toggle.connect_clicked(move |_| {
            let requested = layout.get();
            crate::nav_transition_trace!("stage=view_toggle_dispatched requested={requested:?}");
            changed(requested);
        });
    }

    pub fn connect_clear_saved_views(&self, clear: impl Fn() + 'static) {
        self.clear_saved_views.connect_activate(move |_, _| clear());
    }

    pub fn dismiss_action_menus(&self) {
        self.overflow_popover.popdown();
        for child in
            std::iter::successors(self.overflow.first_child(), |child| child.next_sibling())
        {
            if let Ok(picker) = child.downcast::<gtk::Popover>() {
                if picker.is_visible() {
                    picker.popdown();
                    break;
                }
            }
        }
        if let Some(popover) = self.rating.popover() {
            popover.popdown();
        }
    }

    fn write_collage(&self, target: &InfoBarTarget) {
        self.view_toggle
            .set_sensitive(target.gallery_controls_enabled());
        self.edit.set_sensitive(target.edit_enabled());
        self.draw.set_sensitive(target.edit_enabled());
        // Collage has no presentation zoom. Disable the shared zoom slider
        // instead of letting it fall through and resize the hidden Gallery.
        self.grid_zoom
            .set_sensitive(target.gallery_controls_enabled());
    }

    fn set_rating_presentation(&self, rating: i32) {
        let rating = rating.clamp(0, 5);
        self.rating_icon.set_icon_name(Some(if rating == 0 {
            icons::UNRATED
        } else {
            icons::RATED
        }));
        self.rating_value.set_text(&rating_label(rating));
        self.rating_value.set_visible(rating > 0);
        let tooltip = if rating == 0 {
            "Rate photo".to_string()
        } else {
            format!("Rating: {rating} of 5")
        };
        self.rating.set_tooltip_text(Some(&tooltip));
        for (index, button) in self.rating_buttons.iter().enumerate() {
            button.set_icon_name(if (index as i32) < rating {
                icons::RATED
            } else {
                icons::UNRATED
            });
        }
    }

    fn disconnect_preview_thumbnail_notify(&self) {
        if let Some((photo, handler)) = self.preview_thumbnail_notify.borrow_mut().take() {
            photo.disconnect(handler);
        }
    }

    /// Write the metadata page for `photo`, touching only the parts whose
    /// inputs changed since the last write. `first` writes everything.
    fn write_photo(&self, photo: Option<&PhotoObject>, target: &InfoBarTarget, first: bool) {
        let previous = self.written.borrow_mut().take();
        let Some(photo) = photo else {
            if previous.is_none() && !first {
                return;
            }
            self.disconnect_preview_thumbnail_notify();
            self.preview_photo_id.set(0);
            self.has_photo.set(false);
            self.filename.set_text("");
            self.filename.set_visible(false);
            self.preview.set_paintable(gtk::gdk::Paintable::NONE);
            self.preview.set_icon_name(None);
            self.preview.set_visible(false);
            self.details.set_visible(false);
            set_metric_values(&self.details, [""; 8]);
            self.favorite.set_sensitive(false);
            self.rating.set_sensitive(false);
            self.set_rating_presentation(0);
            self.edit.set_sensitive(target.edit_enabled());
            self.draw.set_sensitive(target.edit_enabled());
            self.add_to_album.set_sensitive(false);
            self.rotate.set_sensitive(false);
            self.more.set_sensitive(true);
            self.favorite.remove_css_class("active");
            self.favorite.set_icon_name(icons::FAVOURITE);
            return;
        };

        let mut summary = PhotoSummary::of(&photo_facts(photo));
        if PhotoKind::of(photo) == PhotoKind::Outside {
            // A file opened from outside the library shows its name and file
            // size only: its capture facts were never read (the editor loads
            // them later), so Taken would show the file's date, Dimensions
            // nothing, and both would change under the viewer after an edit.
            let size = std::mem::take(&mut summary.metrics[3]);
            summary.metrics = Default::default();
            summary.metrics[3] = size;
        }
        let preview = PreviewInputs::of(photo);
        let same_photo = previous
            .as_ref()
            .is_some_and(|written| &written.photo == photo);
        let previous = previous.filter(|_| !first);
        let old = previous.as_ref();

        if !same_photo || old.map(|written| &written.preview) != Some(&preview) {
            self.write_preview(photo, &preview);
        }
        if old.map(|written| &written.summary.filename) != Some(&summary.filename) {
            self.filename.set_text(&summary.filename);
        }
        // The camera stays a metric beside Taken; the filename subtitle slot
        // that previously duplicated it now holds the actual file name.
        if old.map(|written| &written.summary.metrics) != Some(&summary.metrics) {
            set_metric_values(&self.details, summary.metrics.clone());
        }
        if old.map(|written| written.summary.rating) != Some(summary.rating) {
            self.set_rating_presentation(summary.rating);
        }
        if old.map(|written| written.summary.favorite) != Some(summary.favorite) {
            self.favorite.set_icon_name(icons::FAVOURITE);
            if summary.favorite {
                self.favorite.add_css_class("active");
                self.favorite
                    .set_tooltip_text(Some("Remove from Favourites (Shift+F)"));
            } else {
                self.favorite.remove_css_class("active");
                self.favorite.set_tooltip_text(Some("Add to Favourites (Shift+F)"));
            }
        }
        let kind = PhotoKind::of(photo);
        let was_kind = old.map(|written| PhotoKind::of(&written.photo));
        if was_kind != Some(kind) {
            // Coming from no photo, or between a library photo and one from
            // outside the library: show the name and set the actions.
            self.has_photo.set(true);
            self.filename.set_visible(true);
            let can = kind.capabilities();
            let actions = target.photo_actions_enabled();
            let edit = target.edit_enabled() && can.edit;
            self.favorite.set_sensitive(actions && can.marks);
            self.rating.set_sensitive(actions && can.marks);
            self.edit.set_sensitive(edit);
            self.draw.set_sensitive(edit);
            self.add_to_album.set_sensitive(actions && can.albums);
            self.rotate.set_sensitive(actions && can.rotate);
            self.more.set_sensitive(true);
        }
        self.written.replace(Some(WrittenPhoto {
            photo: photo.clone(),
            summary,
            preview,
        }));
    }

    /// Show the photo's cached thumbnail, or a placeholder icon until the
    /// thumbnail becomes available.
    fn write_preview(&self, photo: &PhotoObject, preview: &PreviewInputs) {
        self.disconnect_preview_thumbnail_notify();
        self.preview_photo_id.set(photo.id());
        if let Some(thumb_path) = &preview.thumbnail {
            set_info_preview(&self.preview, &thumb_path.to_string_lossy(), preview);
        } else {
            self.preview.set_icon_name(Some("image-x-generic-symbolic"));
            let preview = self.preview.downgrade();
            let active_id = self.preview_photo_id.clone();
            let expected_id = photo.id();
            let handler =
                photo.connect_notify_local(Some("thumbnail-available"), move |photo, _| {
                    if photo.thumbnail_available() && active_id.get() == expected_id {
                        let inputs = PreviewInputs::of(photo);
                        if let (Some(preview), Some(path)) = (preview.upgrade(), &inputs.thumbnail)
                        {
                            set_info_preview(&preview, &path.to_string_lossy(), &inputs);
                        }
                    }
                });
            self.preview_thumbnail_notify
                .replace(Some((photo.clone(), handler)));
        }
    }
}

/// What the metadata page last wrote, so later writes skip unchanged parts.
/// A bar control, its drawer row, and whether it belongs in the bar when
/// there is room.
type SqueezeHomes = Rc<RefCell<Vec<(gtk::Widget, gtk::Box, Rc<Cell<bool>>)>>>;

/// The photo actions the user can show, hide and order in the bar. Entry
/// indices are stable: Draw was added after the original twelve, then
/// Compare.
const ACTION_COUNT: usize = 14;
const EDIT_ACTION: usize = 3;
const COLLAGE_ACTION: usize = 4;
const DRAW_ACTION: usize = 12;
const COMPARE_ACTION: usize = 13;

/// The bar order for a fresh profile: entry order, with Draw beside Edit
/// and Compare beside Collage.
fn default_action_order() -> Vec<usize> {
    let mut order: Vec<usize> = (0..DRAW_ACTION).collect();
    order.insert(EDIT_ACTION + 1, DRAW_ACTION);
    let collage = order
        .iter()
        .position(|&entry| entry == COLLAGE_ACTION)
        .unwrap_or(0);
    order.insert(collage + 1, COMPARE_ACTION);
    order
}

/// Saved "Show in InfoBar" choices. Ones saved before Draw or Compare
/// existed are shorter; the new actions are shown, like on a fresh profile.
fn migrate_visible_actions(mut values: Vec<bool>) -> Option<Vec<bool>> {
    if values.len() == DRAW_ACTION {
        values.push(true);
    }
    if values.len() == COMPARE_ACTION {
        values.push(true);
    }
    (values.len() == ACTION_COUNT).then_some(values)
}

/// A saved bar order. One saved before Draw existed gets Draw placed right
/// after Edit, and one saved before Compare gets Compare right after
/// Collage, wherever the user moved them.
fn migrate_action_order(mut order: Vec<usize>) -> Option<Vec<usize>> {
    let names = |order: &[usize], count: usize| {
        let mut sorted = order.to_vec();
        sorted.sort_unstable();
        sorted == (0..count).collect::<Vec<_>>()
    };
    if names(&order, DRAW_ACTION) {
        let edit = order.iter().position(|&entry| entry == EDIT_ACTION)?;
        order.insert(edit + 1, DRAW_ACTION);
    }
    if names(&order, COMPARE_ACTION) {
        let collage = order.iter().position(|&entry| entry == COLLAGE_ACTION)?;
        order.insert(collage + 1, COMPARE_ACTION);
    }
    is_action_order(&order).then_some(order)
}

/// A saved bar order is usable only when it names every action once.
fn is_action_order(order: &[usize]) -> bool {
    let mut sorted = order.to_vec();
    sorted.sort_unstable();
    sorted == (0..ACTION_COUNT).collect::<Vec<_>>()
}

/// Move action `index` one place earlier (`step < 0`) or later in `order`.
/// Returns whether anything moved.
fn move_in_order(order: &mut [usize], index: usize, step: isize) -> bool {
    let Some(from) = order.iter().position(|&entry| entry == index) else {
        return false;
    };
    let Some(to) = from.checked_add_signed(step).filter(|&to| to < order.len()) else {
        return false;
    };
    order.swap(from, to);
    true
}

fn mirror_toolbar_icon(source: &impl IsA<glib::Object>) -> gtk::Image {
    let icon = gtk::Image::new();
    source
        .bind_property("icon-name", &icon, "icon-name")
        .sync_create()
        .build();
    icon
}

struct ToolbarChoice {
    check: gtk::CheckButton,
    default_visible: bool,
    row: gtk::Box,
    control: gtk::Widget,
    menu_row: gtk::Box,
}

struct ToolbarOrder {
    list: gtk::Box,
    rows: RefCell<Vec<ToolbarChoice>>,
    order: RefCell<Vec<usize>>,
    generation: Cell<usize>,
    connection: Option<Rc<RefCell<rusqlite::Connection>>>,
}

impl ToolbarOrder {
    fn new(connection: Option<Rc<RefCell<rusqlite::Connection>>>) -> Rc<Self> {
        let order = connection
            .as_ref()
            .and_then(|db| {
                crate::db::setting(&db.borrow(), "infobar_action_order")
                    .ok()
                    .flatten()
            })
            .and_then(|value| serde_json::from_str::<Vec<usize>>(&value).ok())
            .and_then(|order| {
                if order.len() > ACTION_COUNT {
                    let mut sorted = order.clone();
                    sorted.sort_unstable();
                    sorted.iter().copied().eq(0..order.len()).then_some(order)
                } else {
                    migrate_action_order(order)
                }
            })
            .unwrap_or_else(default_action_order);
        Rc::new(Self {
            list: gtk::Box::new(gtk::Orientation::Vertical, 0),
            rows: RefCell::new(Vec::new()),
            order: RefCell::new(order),
            generation: Cell::new(0),
            connection,
        })
    }

    fn add(
        self: &Rc<Self>,
        title: &str,
        check: &gtk::CheckButton,
        icon: &gtk::Widget,
        control: &gtk::Widget,
        menu_row: &gtk::Box,
        default_visible: bool,
    ) {
        let index = self.rows.borrow().len();
        if !self.order.borrow().contains(&index) {
            self.order.borrow_mut().push(index);
        }
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.add_css_class("toolbar-customise-row");
        let handle = gtk::Image::from_icon_name(icons::DRAG_HANDLE);
        handle.add_css_class("dim-label");
        handle.set_cursor_from_name(Some("grab"));
        row.append(&handle);

        let name = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let label = gtk::Label::new(Some(title));
        label.set_xalign(0.0);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        if let Some(image) = icon.downcast_ref::<gtk::Image>() {
            image.set_pixel_size(16);
        }
        name.append(icon);
        name.append(&label);
        name.set_hexpand(true);
        row.append(&name);

        check.set_margin_end(16);
        check.set_valign(gtk::Align::Center);
        check.update_property(&[
            gtk::accessible::Property::Label(title),
            gtk::accessible::Property::Description(
                "Show on toolbar when space allows. Use Ctrl+Up or Ctrl+Down to reorder.",
            ),
        ]);
        row.append(check);
        let click = gtk::GestureClick::new();
        click.set_button(1);
        click.connect_released({
            let check = check.downgrade();
            move |_, _, _, _| {
                if let Some(check) = check.upgrade() {
                    check.grab_focus();
                    check.activate();
                }
            }
        });
        name.add_controller(click);

        let key = gtk::EventControllerKey::new();
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        let owner = Rc::downgrade(self);
        key.connect_key_pressed(move |_, key, _, modifiers| {
            if !modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            let step = match key {
                gtk::gdk::Key::Up => -1,
                gtk::gdk::Key::Down => 1,
                _ => return glib::Propagation::Proceed,
            };
            if let Some(owner) = owner.upgrade() {
                let moved = move_in_order(&mut owner.order.borrow_mut(), index, step);
                if moved {
                    owner.save();
                }
            }
            glib::Propagation::Stop
        });
        check.add_controller(key);

        let drag = gtk::DragSource::new();
        drag.set_actions(gtk::gdk::DragAction::MOVE);
        drag.set_content(Some(&gtk::gdk::ContentProvider::for_value(
            &(index as u32).to_value(),
        )));
        handle.add_controller(drag);
        let drop = gtk::DropTarget::new(u32::static_type(), gtk::gdk::DragAction::MOVE);
        drop.connect_drop({
            let owner = Rc::downgrade(self);
            let row = row.downgrade();
            move |_, value, _, y| {
                let (Some(owner), Some(row), Ok(source)) =
                    (owner.upgrade(), row.upgrade(), value.get::<u32>())
                else {
                    return false;
                };
                let moved = drop_in_order(
                    &mut owner.order.borrow_mut(),
                    source as usize,
                    index,
                    y >= f64::from(row.height()) / 2.0,
                );
                if moved {
                    owner.save();
                }
                moved
            }
        });
        row.add_controller(drop);

        self.list.append(&row);
        self.rows.borrow_mut().push(ToolbarChoice {
            check: check.clone(),
            default_visible,
            row,
            control: control.clone(),
            menu_row: menu_row.clone(),
        });
        self.arrange();
    }

    fn indices(&self) -> Vec<usize> {
        let count = self.rows.borrow().len();
        self.order
            .borrow()
            .iter()
            .copied()
            .filter(|&index| index < count)
            .collect()
    }

    fn arrange(&self) {
        let ordered = self.indices();
        let rows = self.rows.borrow();
        let mut previous = None::<&gtk::Box>;
        for index in ordered {
            let choice = &rows[index];
            self.list.reorder_child_after(&choice.row, previous);
            previous = Some(&choice.row);
        }
        self.invalidate();
    }

    fn invalidate(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    fn save(&self) {
        if let Some(db) = &self.connection {
            let value = serde_json::to_string(&self.indices()).unwrap_or_default();
            let _ = crate::db::set_setting(&db.borrow(), "infobar_action_order", &value);
        }
        self.arrange();
    }

    fn restore_defaults(&self) {
        let rows = self.rows.borrow();
        for choice in rows.iter() {
            choice.check.set_active(choice.default_visible);
        }
        let mut order = default_action_order();
        order.extend(ACTION_COUNT..rows.len());
        drop(rows);
        self.order.replace(order);
        self.save();
    }
}

fn drop_in_order(order: &mut Vec<usize>, source: usize, target: usize, after: bool) -> bool {
    if source == target || !order.contains(&target) {
        return false;
    }
    let Some(from) = order.iter().position(|&index| index == source) else {
        return false;
    };
    order.remove(from);
    let to = order.iter().position(|&index| index == target).unwrap() + usize::from(after);
    order.insert(to, source);
    from != to
}

/// Reorder the configurable children in their existing slots. Keep Properties,
/// Screensaver and the More button in their own places.
fn order_configured_widgets<'a>(
    container: &gtk::Box,
    ordered: impl Iterator<Item = &'a gtk::Widget>,
) {
    let ordered: Vec<_> = ordered
        .filter(|widget| widget.parent().as_ref() == Some(container.upcast_ref()))
        .collect();
    let children: Vec<_> =
        std::iter::successors(container.first_child(), |child| child.next_sibling()).collect();
    let mut replacements = ordered.iter().copied();
    let mut previous = None;
    for child in &children {
        let widget = if ordered.contains(&child) {
            replacements.next().unwrap()
        } else {
            child
        };
        container.reorder_child_after(widget, previous);
        previous = Some(widget);
    }
}

struct WrittenPhoto {
    photo: PhotoObject,
    summary: PhotoSummary,
    preview: PreviewInputs,
}

/// Everything the preview image is drawn from.
#[derive(PartialEq)]
struct PreviewInputs {
    /// The cached thumbnail, if it exists on disk yet.
    thumbnail: Option<PathBuf>,
    rotation: i32,
    edit_recipe: String,
    source_long_edge: u32,
}

impl PreviewInputs {
    fn of(photo: &PhotoObject) -> Self {
        let mut edit_recipe = photo.edit_recipe();
        // Use the same developed thumbnail as the gallery. Only probe the
        // local cache here, never open a network original on the GTK thread.
        if !edit_recipe.is_empty() {
            let recipe = crate::edit::EditRecipe::decode(&edit_recipe);
            let source = photo.path();
            match crate::thumbnail::edited_source(
                &source,
                Some(photo.mtime()),
                Some(photo.size_bytes()),
                &recipe,
                crate::thumbnail::DevelopMiss::Leave,
            ) {
                crate::thumbnail::EditedSource::Developed(path, recipe) => {
                    return Self {
                        thumbnail: Some(path),
                        rotation: photo.rotation(),
                        edit_recipe: recipe.encode(),
                        source_long_edge: photo.long_edge(),
                    };
                }
                crate::thumbnail::EditedSource::StandIn(display) => edit_recipe = display.encode(),
                crate::thumbnail::EditedSource::Plain => {}
            }
        }
        Self {
            thumbnail: existing_info_thumbnail(photo),
            rotation: photo.rotation(),
            edit_recipe,
            source_long_edge: photo.long_edge(),
        }
    }
}

/// The facts `PhotoSummary` formats, read from the photo object.
fn photo_facts(photo: &PhotoObject) -> PhotoFacts {
    PhotoFacts {
        filename: photo.filename(),
        taken_at: photo.taken_at(),
        camera: photo.camera(),
        width: photo.width(),
        height: photo.height(),
        size_bytes: photo.size_bytes(),
        aperture: photo.aperture(),
        iso: photo.iso(),
        shutter_speed: photo.shutter_speed(),
        focal_length: photo.focal_length(),
        rating: photo.rating(),
        favorite: photo.favorite(),
    }
}

fn rating_label(rating: i32) -> String {
    match rating.clamp(0, 5) {
        0 => String::new(),
        value => format!("{value}/5"),
    }
}

fn format_aperture(value: f64) -> Option<String> {
    (value.is_finite() && value > 0.0).then(|| {
        if (value - value.round()).abs() < 0.05 {
            format!("f/{}", value.round() as i64)
        } else {
            format!("f/{value:.1}")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{
        default_action_order, format_aperture, format_date, is_action_order, migrate_action_order,
        migrate_visible_actions, move_in_order, rating_label, ACTION_COUNT, COLLAGE_ACTION,
        COMPARE_ACTION, DRAW_ACTION, EDIT_ACTION,
    };

    #[test]
    fn compare_defaults_beside_collage_and_migrates_into_saved_preferences() {
        let order = default_action_order();
        let collage = order
            .iter()
            .position(|&entry| entry == COLLAGE_ACTION)
            .unwrap();
        assert_eq!(order[collage + 1], COMPARE_ACTION);

        // An order saved with Draw but before Compare: Compare follows
        // Collage, wherever the user moved it.
        let saved = vec![12, 11, 4, 3, 10, 9, 8, 7, 6, 5, 2, 1, 0];
        let migrated = migrate_action_order(saved).unwrap();
        assert_eq!(&migrated[..4], &[12, 11, COLLAGE_ACTION, COMPARE_ACTION]);
        assert!(is_action_order(&migrated));
        // A pre-Draw order gets both.
        let migrated = migrate_action_order((0..12).collect()).unwrap();
        assert!(is_action_order(&migrated));

        // Visibility choices saved before Compare keep theirs; Compare shows.
        let mut hidden = vec![true; 13];
        hidden[DRAW_ACTION] = false;
        let visible = migrate_visible_actions(hidden).unwrap();
        assert_eq!(visible.len(), ACTION_COUNT);
        assert!(!visible[DRAW_ACTION] && visible[COMPARE_ACTION]);
        assert!(migrate_visible_actions(vec![true; 12]).unwrap()[COMPARE_ACTION]);
    }

    #[test]
    fn dropping_toolbar_actions_inserts_before_or_after_the_target() {
        let mut order = vec![0, 1, 2, 3];
        assert!(super::drop_in_order(&mut order, 0, 2, true));
        assert_eq!(order, [1, 2, 0, 3]);
        assert!(super::drop_in_order(&mut order, 3, 1, false));
        assert_eq!(order, [3, 1, 2, 0]);
        assert!(!super::drop_in_order(&mut order, 1, 2, false));
        assert!(!super::drop_in_order(&mut order, 99, 2, true));
    }

    #[test]
    fn action_order_moves_one_place_and_stops_at_the_ends() {
        let mut order: Vec<usize> = (0..ACTION_COUNT).collect();
        assert!(move_in_order(&mut order, 3, -1));
        assert_eq!(&order[..4], &[0, 1, 3, 2]);
        assert!(move_in_order(&mut order, 3, 1));
        assert_eq!(&order[..4], &[0, 1, 2, 3]);
        assert!(!move_in_order(&mut order, 0, -1));
        assert!(!move_in_order(&mut order, ACTION_COUNT - 1, 1));
        assert!(!move_in_order(&mut order, 99, 1));
        assert!(is_action_order(&order));
    }

    #[test]
    fn draw_defaults_beside_edit_and_migrates_into_saved_preferences() {
        let order = default_action_order();
        assert!(is_action_order(&order));
        assert_eq!(&order[3..5], &[EDIT_ACTION, DRAW_ACTION]);

        // A pre-Draw order keeps the user's arrangement; Draw follows Edit.
        let saved = vec![11, 3, 10, 9, 8, 7, 6, 5, 4, 2, 1, 0];
        let migrated = migrate_action_order(saved).unwrap();
        assert_eq!(&migrated[..3], &[11, EDIT_ACTION, DRAW_ACTION]);
        assert!(is_action_order(&migrated));
        // A current order is kept as is; a broken one is rejected.
        assert_eq!(migrate_action_order(order.clone()), Some(order));
        assert_eq!(migrate_action_order(vec![0, 1, 2]), None);

        // Pre-Draw visibility choices are kept, and Draw is shown.
        let mut hidden = vec![true; 12];
        hidden[4] = false;
        let visible = migrate_visible_actions(hidden).unwrap();
        assert_eq!(visible.len(), ACTION_COUNT);
        assert!(!visible[4] && visible[DRAW_ACTION]);
        assert_eq!(
            migrate_visible_actions(vec![false; ACTION_COUNT]).unwrap()[DRAW_ACTION],
            false
        );
        assert_eq!(migrate_visible_actions(vec![true; 5]), None);
    }

    #[test]
    fn saved_action_order_must_name_every_action_once() {
        assert!(is_action_order(&[
            13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0
        ]));
        assert!(!is_action_order(&[0, 1, 2]));
        assert!(!is_action_order(&[
            0, 0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12
        ]));
        assert!(!is_action_order(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12]));
    }

    #[test]
    fn numeric_rating_label_handles_unrated_and_out_of_range_values() {
        assert_eq!(rating_label(0), "");
        assert_eq!(rating_label(1), "1/5");
        assert_eq!(rating_label(4), "4/5");
        assert_eq!(rating_label(5), "5/5");
        assert_eq!(rating_label(-1), "");
        assert_eq!(rating_label(9), "5/5");
    }

    #[test]
    fn taken_date_renders_dd_mmm_yyyy_without_time() {
        // mtime fallback (RFC3339)
        assert_eq!(format_date("2026-09-17T14:46:00+02:00"), "17 Sep 2026");
        // canonical scanner format
        assert_eq!(format_date("2026-09-17 14:46:00"), "17 Sep 2026");
        // EXIF-derived format: missing this made camera photos fall back to
        // the raw timestamp in the bottom bar.
        assert_eq!(format_date("2026-09-17 14-46-00"), "17 Sep 2026");
        // date-only value
        assert_eq!(format_date("2026-09-17"), "17 Sep 2026");
        // unparseable values pass through untouched
        assert_eq!(format_date("not a date"), "not a date");
    }

    #[test]
    fn aperture_uses_photography_formatting() {
        assert_eq!(format_aperture(4.0).as_deref(), Some("f/4"));
        assert_eq!(format_aperture(5.6).as_deref(), Some("f/5.6"));
        assert_eq!(format_aperture(0.0), None);
    }
}

fn toolbar_separator() -> gtk::Separator {
    let separator = gtk::Separator::new(gtk::Orientation::Vertical);
    separator.add_css_class("infobar-group-separator");
    separator.set_valign(gtk::Align::Center);
    separator.set_height_request(24);
    separator
}

/// A picker uses its toolbar button normally. In More, close the drawer
/// before opening the picker on the toolbar's More anchor.
fn present_infobar_picker(
    button: &gtk::MenuButton,
    picker: &gtk::Popover,
    overflow: &gtk::MenuButton,
) {
    let in_more = button.ancestor(gtk::Popover::static_type()).is_some();
    if !in_more {
        if picker.parent().is_none() {
            button.set_popover(Some(picker));
        }
        return;
    }
    button.set_popover(gtk::Popover::NONE);
    button.set_active(false);
    overflow.popdown();
    let overflow = overflow.downgrade();
    let picker = picker.clone();
    glib::idle_add_local_once(move || {
        let Some(anchor) = overflow.upgrade().filter(|anchor| anchor.is_mapped()) else {
            return;
        };
        if picker.parent().is_some() {
            return;
        }
        picker.set_position(gtk::PositionType::Top);
        picker.set_parent(&anchor);
        let handler = Rc::new(RefCell::new(None));
        let closed = handler.clone();
        handler.replace(Some(picker.connect_closed(move |picker| {
            if let Some(handler) = closed.borrow_mut().take() {
                picker.disconnect(handler);
            }
            let picker = picker.clone();
            glib::idle_add_local_once(move || picker.unparent());
        })));
        picker.popup();
    });
}

fn photo_action_menu_row(title: &str) -> gtk::Box {
    let row = toolbar_action::row();
    row.set_height_request(34);
    row.add_css_class("photo-actions-menu-row");
    let label = gtk::Label::new(Some(title));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    row.append(&label);
    row
}

fn photo_menu_icon(name: &str) -> gtk::Image {
    let icon = gtk::Image::from_icon_name(name);
    icon.set_pixel_size(16);
    icon.set_width_request(34);
    icon
}

fn photo_action_menu_button(icon: &str, label: &gtk::Label) -> gtk::Button {
    let content = toolbar_action::row();
    content.append(&photo_menu_icon(icon));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    content.append(label);
    let button = gtk::Button::new();
    button.add_css_class("flat");
    button.add_css_class("photo-actions-menu-command");
    button.set_child(Some(&content));
    button
}

fn make_photo_action_row_clickable(row: &gtk::Box, control: &gtk::Widget) {
    row.set_cursor_from_name(Some("pointer"));
    let click = gtk::GestureClick::new();
    click.set_button(1);
    click.set_propagation_phase(gtk::PropagationPhase::Bubble);
    let row_weak = row.downgrade();
    let control_weak = control.downgrade();
    click.connect_released(move |_, _, x, y| {
        let (Some(row), Some(control)) = (row_weak.upgrade(), control_weak.upgrade()) else {
            return;
        };
        if !control.is_sensitive() {
            return;
        }
        let Some(bounds) = control.compute_bounds(&row) else {
            return;
        };
        let left = f64::from(bounds.x());
        let top = f64::from(bounds.y());
        if x >= left
            && x < left + f64::from(bounds.width())
            && y >= top
            && y < top + f64::from(bounds.height())
        {
            return;
        }
        let action = if control.is::<gtk::Box>() {
            control.first_child().unwrap_or(control)
        } else {
            control
        };
        if !action.is_sensitive() {
            return;
        }
        if let Some(button) = action.downcast_ref::<gtk::Button>() {
            button.emit_clicked();
        } else if let Some(menu) = action.downcast_ref::<gtk::MenuButton>() {
            menu.popup();
        } else {
            action.grab_focus();
        }
    });
    row.add_controller(click);
    control
        .bind_property("sensitive", row, "sensitive")
        .sync_create()
        .build();
    suppress_more_tooltip(control, control);
}

fn suppress_more_tooltip(control: &gtk::Widget, moving_widget: &gtk::Widget) {
    let in_more = |widget: &gtk::Widget| {
        std::iter::successors(widget.parent(), gtk::Widget::parent)
            .any(|ancestor| ancestor.has_css_class("photo-actions-menu-row"))
    };
    moving_widget.connect_parent_notify({
        let control = control.downgrade();
        move |widget| {
            if let Some(control) = control.upgrade() {
                control.set_has_tooltip(!in_more(widget) && control.tooltip_text().is_some());
            }
        }
    });
    // Dynamic toolbar text can enable the tooltip again after reparenting.
    control.connect_has_tooltip_notify(move |control| {
        if control.has_tooltip() && in_more(control) {
            control.set_has_tooltip(false);
        }
    });
}

/// The multi-selection strip's compact mode: each action keeps its text
/// label while the labelled strip fits centred between the bar's side
/// controls, and shows only its icon (with its tooltip) otherwise, so the
/// strip neither shifts off centre nor runs under the side controls on
/// narrow windows. Runs from the InfoBar's tick callback before layout.
/// `labelled_width` remembers the labelled strip's width: hidden labels
/// measure 0. The strip is rebuilt with visible labels on every entry.
fn fit_selection_strip_labels(
    layout: &gtk::CenterBox,
    strip: &gtk::Box,
    labelled_width: &Cell<i32>,
) {
    let labels = std::iter::successors(strip.first_child(), |child| child.next_sibling())
        .filter_map(|child| child.downcast::<gtk::Label>().ok())
        .collect::<Vec<_>>();
    let width = layout.width();
    if labels.is_empty() || width <= 0 {
        return;
    }
    let shown = labels.iter().any(|label| label.is_visible());
    if shown {
        labelled_width.set(strip.measure(gtk::Orientation::Horizontal, -1).1);
    }
    let natural = |widget: Option<gtk::Widget>| {
        widget
            .filter(|widget| widget.is_visible())
            .map_or(0, |widget| {
                widget.measure(gtk::Orientation::Horizontal, -1).1
            })
    };
    let side = natural(layout.start_widget()).max(natural(layout.end_widget()));
    let labelled = labelled_strip_fits(labelled_width.get(), side, width);
    if labelled != shown {
        for label in labels {
            label.set_visible(labelled);
        }
    }
}

/// Whether a labelled strip `strip` wide stays centred in a bar `bar` wide
/// whose wider side control is `side` wide (the CenterBox rule).
fn labelled_strip_fits(strip: i32, side: i32, bar: i32) -> bool {
    strip + 2 * side <= bar
}

/// An InfoBar action: a toolbar action that also carries the
/// `photo-action-button` hook the themes' More-menu rows style.
fn action_button(icon: &str, name: &str, tooltip: &str) -> gtk::Button {
    let button = toolbar_action::icon(icon, name, tooltip);
    button.add_css_class("photo-action-button");
    button
}

/// Make a button built elsewhere (or with a custom child) an InfoBar action.
fn configure_action_button<W: IsA<gtk::Widget>>(button: &W, name: &str) {
    toolbar_action::adopt(button, name);
    // MenuButton draws its own inner button. Giving its outer widget the
    // theme's action-button surface paints a second badge on hover.
    if !button.upcast_ref::<gtk::Widget>().is::<gtk::MenuButton>() {
        button.add_css_class("photo-action-button");
    }
}

fn set_metric_values<const N: usize>(details: &gtk::Box, values: [impl AsRef<str>; N]) {
    let mut child = details.first_child();
    for value in values {
        let Some(metric) = child
            .as_ref()
            .and_then(|widget| widget.downcast_ref::<gtk::Box>())
        else {
            break;
        };
        if let Some(label) = metric.last_child().and_downcast::<gtk::Label>() {
            label.set_text(value.as_ref());
            label.set_tooltip_text(Some(value.as_ref()));
        }
        child = child.and_then(|widget| widget.next_sibling());
    }
}

fn set_info_preview(preview: &gtk::Image, path: &str, inputs: &PreviewInputs) {
    if let Some(rotated) = crate::photo_texture::edited_thumbnail(
        path,
        inputs.rotation,
        &inputs.edit_recipe,
        inputs.source_long_edge,
    ) {
        preview.set_paintable(Some(&rotated));
    } else {
        preview.set_from_file(Some(path));
    }
}

fn existing_info_thumbnail(photo: &PhotoObject) -> Option<PathBuf> {
    photo
        .cached_thumbnail_path()
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| {
            crate::thumbnail::existing_cache_path(
                &photo.path(),
                Some(photo.mtime()),
                Some(photo.size_bytes()),
            )
            .ok()
            .flatten()
        })
}

pub(crate) fn format_size(size: i64) -> String {
    if size >= 1_000_000 {
        format!("{:.1} MB", size as f64 / 1_000_000.0)
    } else if size >= 1_000 {
        format!("{:.1} KB", size as f64 / 1_000.0)
    } else {
        format!("{size} B")
    }
}

/// Date and time, for places with room for both (the Properties panel).
/// Accepts the same stored shapes as [`format_date`]; a value with no time
/// shows its date only.
pub(crate) fn format_timestamp(value: &str) -> String {
    const SHOWN: &str = "%d %b %Y, %H:%M:%S";
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(value) {
        return parsed.format(SHOWN).to_string();
    }
    for stored in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H-%M-%S"] {
        if let Ok(parsed) = chrono::NaiveDateTime::parse_from_str(value, stored) {
            return parsed.format(SHOWN).to_string();
        }
    }
    format_date(value)
}

#[cfg(test)]
#[test]
fn timestamps_keep_the_time_of_every_stored_shape() {
    assert_eq!(
        format_timestamp("2022-09-23 14:05:31"),
        "23 Sep 2022, 14:05:31"
    );
    assert_eq!(
        format_timestamp("2022-09-23 14-05-31"),
        "23 Sep 2022, 14:05:31"
    );
    assert_eq!(
        format_timestamp("2022-09-23T14:05:31+02:00"),
        "23 Sep 2022, 14:05:31"
    );
    assert_eq!(format_timestamp("2022-09-23"), "23 Sep 2022");
}

pub(crate) fn format_date(value: &str) -> String {
    // Dates render as calendar dates only (dd Mmm yyyy). Every stored
    // taken_at shape must be accepted: RFC3339 (mtime fallback),
    // "YYYY-MM-DD HH:MM:SS", and the EXIF-derived "YYYY-MM-DD HH-MM-SS"
    // produced by the scanner's colon replacement. Missing the EXIF shape
    // made the raw timestamp (time included) show for camera photos.
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(value) {
        return parsed.format("%d %b %Y").to_string();
    }
    if let Ok(parsed) = chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S") {
        return parsed.format("%d %b %Y").to_string();
    }
    if let Ok(parsed) = chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H-%M-%S") {
        return parsed.format("%d %b %Y").to_string();
    }
    if let Ok(parsed) = chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d") {
        return parsed.format("%d %b %Y").to_string();
    }
    value.to_string()
}

fn update_photo_layout_button(button: &gtk::Button, layout: crate::grid::PhotoLayout) {
    let (_, _, tooltip) = icons::next_layout(layout);
    let icon = icons::current_layout_icon(layout);
    button.set_icon_name(icon);
    button.set_tooltip_text(Some(tooltip));
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn themed_infobar_background_spans_parent_width() {
        gtk::init().unwrap();
        let display = gtk::gdk::Display::default().unwrap();
        let base = gtk::CssProvider::new();
        base.load_from_string(&format!(
            "{}\n{}",
            crate::css::BASE,
            include_str!("../themes/iDark/theme.css")
        ));
        gtk::style_context_add_provider_for_display(
            &display,
            &base,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let overlay = gtk::CssProvider::new();
        overlay.load_from_string(include_str!("../themes/standard/theme.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &overlay,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
        let info = InfoBar::new();
        let parent = gtk::Box::new(gtk::Orientation::Vertical, 0);
        parent.append(&info.root);
        parent.allocate(1800, 100, -1, None);
        let bounds = info.root.compute_bounds(&parent).unwrap();
        assert_eq!(bounds.x(), 0.0, "background must reach the left edge");
        assert_eq!(
            bounds.width(),
            1800.0,
            "background must reach the right edge"
        );
        let preview = info.preview.compute_bounds(&parent).unwrap();
        assert!(preview.x() >= 16.0, "contents must retain their inset");
        gtk::style_context_remove_provider_for_display(&display, &overlay);
        gtk::style_context_remove_provider_for_display(&display, &base);
    }

    /// Candidate 10: the current photo the photo actions anchor on is the
    /// shown photo, so it can no longer go stale behind the InfoBar.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn current_photo_follows_the_shown_photo() {
        gtk::init().unwrap();
        let info = InfoBar::new();
        let photo = |id: i64| {
            let photo: PhotoObject = glib::Object::new();
            photo.set_id(id);
            photo.set_filename(format!("{id}.jpg").as_str());
            photo
        };
        let (first, second, third) = (photo(1), photo(2), photo(3));
        let current = |info: &InfoBar| info.current_photo().map(|photo| photo.id());

        assert_eq!(current(&info), None);
        info.show_gallery_focus(Some(&first));
        info.show_gallery_selection(1, &[first.clone()]);
        assert_eq!(current(&info), Some(1));
        assert!(
            info.current_photo().unwrap() == first,
            "the shown object itself"
        );

        // The lightbox photo wins while it is open; hidden gallery focus
        // does not replace it.
        info.set_lightbox_shown(true);
        info.show_lightbox_photo(&second);
        info.show_gallery_focus(Some(&third));
        assert_eq!(current(&info), Some(2));
        // Closing over an empty selection clears it (the old cell kept the
        // lightbox photo here).
        info.show_gallery_selection(0, &[]);
        info.set_lightbox_shown(false);
        assert_eq!(current(&info), None);

        // The date overview clears it; the date browser's first selected
        // photo becomes current even for a multi-selection.
        info.show_gallery_focus(Some(&first));
        info.set_date_overview_shown(true);
        assert_eq!(current(&info), None);
        info.set_date_overview_shown(false);
        info.show_date_browser_selection(2, &[third.clone(), second.clone()]);
        assert_eq!(current(&info), Some(3));
        assert!(info.favorite.is_sensitive(), "strip actions have an anchor");

        // An update makes the updated object current; clearing empties it.
        info.photo_updated(&first);
        assert_eq!(current(&info), Some(1));
        info.clear_photo();
        assert_eq!(current(&info), None);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn presentation_adapter_writes_only_what_changed() {
        gtk::init().unwrap();
        let info = InfoBar::new();
        let photo = |id: i64, name: &str, rating: i32| {
            let photo: PhotoObject = glib::Object::new();
            photo.set_id(id);
            photo.set_filename(name);
            photo.set_rating(rating);
            photo
        };
        let (first, second) = (photo(1, "first.jpg", 3), photo(2, "second.jpg", 0));
        let page = |info: &InfoBar| {
            info.metadata_stack
                .visible_child_name()
                .unwrap()
                .to_string()
        };

        info.show_gallery_focus(Some(&first));
        info.show_gallery_selection(1, &[first.clone()]);
        assert_eq!(page(&info), "photo");
        assert_eq!(info.filename.text().as_str(), "first.jpg");
        assert_eq!(info.rating_value.text().as_str(), "3/5");

        // Showing the same object again writes nothing.
        info.filename.set_text("sentinel");
        info.show_gallery_focus(Some(&first));
        assert_eq!(info.filename.text().as_str(), "sentinel");
        // An update rewrites only what changed: here the rating, not the
        // name or the preview.
        info.preview.set_icon_name(Some("sentinel-symbolic"));
        first.set_rating(5);
        info.photo_updated(&first);
        assert_eq!(info.rating_value.text().as_str(), "5/5");
        assert_eq!(info.filename.text().as_str(), "sentinel");
        assert_eq!(
            info.preview.icon_name().as_deref(),
            Some("sentinel-symbolic")
        );
        // A rename rewrites the name; a rotation redraws the preview.
        first.set_filename("renamed.jpg");
        info.photo_updated(&first);
        assert_eq!(info.filename.text().as_str(), "renamed.jpg");
        assert_eq!(
            info.preview.icon_name().as_deref(),
            Some("sentinel-symbolic")
        );
        first.set_rotation(90);
        info.photo_updated(&first);
        assert_eq!(
            info.preview.icon_name().as_deref(),
            Some("image-x-generic-symbolic")
        );

        info.show_gallery_selection(2, &[first.clone(), second.clone()]);
        assert_eq!(page(&info), "selection");
        assert_eq!(info.selection_thumbnails.observe_children().n_items(), 2);
        assert!(
            info.favorite.is_sensitive(),
            "photo actions stay enabled for the shown photo"
        );

        // The lightbox shows its photo; the hidden gallery cannot replace it.
        info.set_lightbox_shown(true);
        info.show_lightbox_photo(&second);
        assert_eq!(page(&info), "photo");
        info.show_gallery_focus(Some(&first));
        assert_eq!(info.filename.text().as_str(), "second.jpg");
        // Closing it restores the strip.
        info.set_lightbox_shown(false);
        assert_eq!(page(&info), "selection");

        info.set_page(InfoBarPage::Collage);
        assert_eq!(page(&info), "photo");
        assert!(!info.edit.is_sensitive() && !info.grid_zoom.is_sensitive());
        info.set_page(InfoBarPage::Photos);
        assert_eq!(page(&info), "selection");
        assert!(info.edit.is_sensitive() && info.grid_zoom.is_sensitive());

        info.show_gallery_selection(0, &[]);
        assert_eq!(page(&info), "photo");
        assert!(!info.filename.is_visible() && !info.favorite.is_sensitive());
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn rating_indicator_updates_when_lightbox_photo_changes() {
        gtk::init().unwrap();
        let info = InfoBar::new();
        info.clear_photo();
        assert_eq!(info.rating_value.text().as_str(), "");
        assert!(!info.rating_value.is_visible());
        assert!(!info.rating.is_sensitive());

        let first: PhotoObject = glib::Object::new();
        first.set_rating(4);
        info.show_gallery_focus(Some(&first));
        assert_eq!(info.rating_value.text().as_str(), "4/5");
        assert!(info.rating_value.is_visible());
        assert!(info.rating.is_sensitive());

        // Keyboard shortcuts and star-picker clicks both report
        // photo_updated after saving a new rating; the number must reflect
        // that immediately.
        first.set_rating(2);
        info.photo_updated(&first);
        assert_eq!(info.rating_value.text().as_str(), "2/5");

        let second: PhotoObject = glib::Object::new();
        second.set_rating(0);
        info.show_gallery_focus(Some(&second));
        assert_eq!(info.rating_value.text().as_str(), "");
        assert!(!info.rating_value.is_visible());
    }

    #[test]
    fn developed_preview_only_applies_display_adjustments() {
        let source = format!("nfs://example.invalid/photos/{}.nef", std::process::id());
        let recipe = crate::edit::EditRecipe {
            exposure: 0.85,
            highlights: -0.7,
            contrast: 0.55,
            ..Default::default()
        };
        let photo: PhotoObject = glib::Object::builder()
            .property("path", &source)
            .property("edit-recipe", recipe.encode())
            .build();
        let settings = recipe.scene2_settings(true).unwrap();
        let path =
            crate::thumbnail::scene2_cache_path(&source, Some(0), Some(0), &settings).unwrap();
        // Before the develop is stored too: the RAW stage blows out the camera JPEG.
        assert_eq!(
            PreviewInputs::of(&photo).edit_recipe,
            recipe.display_stage().encode()
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create_new(&path).unwrap();
        let inputs = PreviewInputs::of(&photo);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(inputs.thumbnail, Some(path));
        assert_eq!(inputs.edit_recipe, recipe.display_stage().encode());
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn selected_preview_appears_when_grid_thumbnail_finishes() {
        gtk::init().unwrap();
        let info = InfoBar::new();
        let path =
            std::env::temp_dir().join(format!("pic-infobar-preview-{}.png", std::process::id()));
        let photo: PhotoObject = glib::Object::builder()
            .property("id", 777_i64)
            .property("filename", "preview.png")
            .property(
                "cached-thumbnail-path",
                Some(path.to_string_lossy().to_string()),
            )
            .build();

        info.show_gallery_focus(Some(&photo));
        assert_eq!(
            info.preview.icon_name().as_deref(),
            Some("image-x-generic-symbolic")
        );

        image::RgbImage::new(8, 8).save(&path).unwrap();
        photo.set_thumbnail_available(true);
        assert!(info.preview.paintable().is_some());
        assert!(info.preview.icon_name().is_none());
        let _ = std::fs::remove_file(path);
    }

    /// An InfoBar showing a two-photo selection strip in a window `width`
    /// wide, after its tick callback has fitted the strip.
    fn selection_strip_at(width: i32) -> (InfoBar, gtk::Window, gtk::CenterBox, gtk::Box) {
        gtk::init().unwrap();
        let info = InfoBar::new();
        let screensaver = gtk::Button::from_icon_name("media-playback-start-symbolic");
        screensaver.set_tooltip_text(Some("Screensaver"));
        info.append_utility(&screensaver, "Screensaver");
        // The photo toolbar sizes a window when it opens and the window then
        // keeps that size, so narrow the bar inside a wide window instead: a
        // spacer takes the rest once the (narrower) strip is shown.
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        info.root.set_hexpand(true);
        row.append(&info.root);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        row.append(&spacer);
        let window = gtk::Window::builder()
            .default_width(1400)
            .default_height(100)
            .child(&row)
            .build();
        window.present();
        while glib::MainContext::default().iteration(false) {}
        info.show_gallery_selection(2, &[]);
        let layout = info
            .root
            .first_child()
            .and_downcast::<gtk::CenterBox>()
            .unwrap();
        let group = layout.center_widget().and_downcast::<gtk::Box>().unwrap();
        settle_strip(&group);
        resize_strip(&info, &group, width);
        (info, window, layout, group)
    }

    /// Make the bar `width` wide inside `selection_strip_at`'s window.
    fn resize_strip(info: &InfoBar, group: &gtk::Box, width: i32) {
        let spacer = info.root.next_sibling().unwrap();
        let row_width = info.root.width() + spacer.width();
        // Narrow in steps, as a user drags: the labelled strip needs more
        // than the narrowest bars until it has turned compact.
        for step in [width.max(800), width] {
            spacer.set_size_request((row_width - step).max(0), -1);
            settle_strip(group);
        }
        assert_eq!(info.root.width(), width, "the bar is {width} px wide");
    }

    /// Run frames until the strip is allocated and its labels have settled.
    fn settle_strip(group: &gtk::Box) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while group.width() == 0 && std::time::Instant::now() < deadline {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let settle = std::time::Instant::now() + std::time::Duration::from_millis(300);
        while std::time::Instant::now() < settle {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn strip_children(group: &gtk::Box) -> Vec<gtk::Widget> {
        std::iter::successors(group.first_child(), |child| child.next_sibling()).collect()
    }

    fn strip_labels_shown(group: &gtk::Box) -> Vec<bool> {
        strip_children(group)
            .into_iter()
            .filter_map(|child| child.downcast::<gtk::Label>().ok())
            .map(|label| label.is_visible())
            .collect()
    }

    /// Every strip action is on screen with a tooltip, inside the bar and
    /// clear of the side controls.
    fn assert_strip_usable(info: &InfoBar, layout: &gtk::CenterBox, group: &gtk::Box) {
        let bounds = group.compute_bounds(&info.root).unwrap();
        let start = layout
            .start_widget()
            .unwrap()
            .compute_bounds(&info.root)
            .unwrap();
        let end = layout
            .end_widget()
            .unwrap()
            .compute_bounds(&info.root)
            .unwrap();
        assert!(
            bounds.x() >= start.x() + start.width(),
            "strip under the start controls"
        );
        assert!(
            bounds.x() + bounds.width() <= end.x(),
            "strip under the end controls"
        );
        let controls = strip_children(group)
            .into_iter()
            .filter(|child| !child.is::<gtk::Label>())
            .collect::<Vec<_>>();
        assert_eq!(controls.len(), 8, "selection actions include Print");
        assert!(info.print.is_mapped(), "Print must remain available");
        for control in controls {
            assert!(control.is_mapped(), "{control:?} not shown");
            assert!(
                control.tooltip_text().is_some(),
                "{control:?} has no tooltip"
            );
            let own = control.compute_bounds(&info.root).unwrap();
            assert!(own.width() > 0.0, "{control:?} has no width");
            assert!(
                own.x() >= 0.0 && own.x() + own.width() <= info.root.width() as f32,
                "{control:?} clipped"
            );
        }
    }

    fn strip_is_centred(info: &InfoBar, group: &gtk::Box) -> bool {
        let bounds = group.compute_bounds(&info.root).unwrap();
        (bounds.x() + bounds.width() / 2.0 - info.root.width() as f32 / 2.0).abs() <= 2.0
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn multiselection_strip_keeps_its_labels_on_wide_bars() {
        let (info, window, layout, group) = selection_strip_at(1400);
        assert_eq!(strip_labels_shown(&group), [true; 8]);
        assert!(strip_is_centred(&info, &group));
        assert_strip_usable(&info, &layout, &group);
        window.close();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn multiselection_strip_labels_fit_at_compact_width() {
        let (info, window, layout, group) = selection_strip_at(1000);
        assert_eq!(strip_labels_shown(&group), [true; 8]);
        assert!(strip_is_centred(&info, &group));
        assert_strip_usable(&info, &layout, &group);
        // Room again: the labels come back, centred.
        resize_strip(&info, &group, 1400);
        assert_eq!(strip_labels_shown(&group), [true; 8]);
        assert!(strip_is_centred(&info, &group));
        assert_strip_usable(&info, &layout, &group);
        window.close();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn multiselection_centers_existing_actions_and_restores_toolbar() {
        gtk::init().unwrap();
        let info = InfoBar::new();
        let screensaver = gtk::Button::from_icon_name("media-playback-start-symbolic");
        screensaver.set_tooltip_text(Some("Screensaver"));
        info.append_utility(&screensaver, "Screensaver");
        let overflow = info.actions.last_child().unwrap();
        let window = gtk::Window::builder()
            .default_width(800)
            .default_height(100)
            .child(&info.root)
            .build();
        window.present();
        while glib::MainContext::default().iteration(false) {}
        info.show_gallery_selection(2, &[]);
        assert!(overflow.is_visible());
        assert!(overflow.parent().unwrap().is_visible());
        let layout = info
            .root
            .first_child()
            .unwrap()
            .downcast::<gtk::CenterBox>()
            .unwrap();
        let group = layout
            .center_widget()
            .unwrap()
            .downcast::<gtk::Box>()
            .unwrap();
        assert!(group.is_visible());
        assert_eq!(screensaver.parent().as_ref(), Some(group.upcast_ref()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while group.width() == 0 && std::time::Instant::now() < deadline {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // 800 px cannot centre the labelled strip, so it shows icons only.
        settle_strip(&group);
        assert_eq!(strip_labels_shown(&group), [false; 8]);
        assert_strip_usable(&info, &layout, &group);
        let bounds = group.compute_bounds(&info.root).unwrap();
        assert!((bounds.x() + bounds.width() / 2.0 - info.root.width() as f32 / 2.0).abs() <= 2.0);
        for widget in [
            info.favorite.clone().upcast::<gtk::Widget>(),
            info.collage.clone().upcast(),
            info.add_to_album.clone().upcast(),
            info.rating.clone().upcast(),
            info.export.clone().upcast(),
            info.print.clone().upcast(),
            info.compare.clone().upcast(),
            screensaver.clone().upcast(),
        ] {
            assert_eq!(widget.parent().as_ref(), Some(group.upcast_ref()));
        }
        for (widget, title) in [
            (info.favorite.clone().upcast::<gtk::Widget>(), "Favourite"),
            (info.collage.clone().upcast(), "Collage"),
            (info.add_to_album.clone().upcast(), "Add to Album"),
            (info.rating.clone().upcast(), "Rating"),
            (info.export.clone().upcast(), "Export"),
            (info.print.clone().upcast(), "Print"),
            (info.compare.clone().upcast(), "Compare"),
            (screensaver.clone().upcast(), "Screensaver"),
        ] {
            assert_eq!(
                widget
                    .next_sibling()
                    .and_downcast::<gtk::Label>()
                    .unwrap()
                    .text(),
                title
            );
        }
        info.show_gallery_selection(1, &[]);
        assert!(!group.is_visible());
        assert_ne!(info.favorite.parent().as_ref(), Some(group.upcast_ref()));
        assert_ne!(info.export.parent().as_ref(), Some(group.upcast_ref()));
        window.close();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn selection_count_and_clear_stay_outside_the_thumbnail_scroller() {
        gtk::init().unwrap();
        let info = InfoBar::new();

        // A long selection can never push these controls into the scrolling
        // viewport. They are direct, non-expanding children of the root bar.
        info.show_gallery_selection(40, &[]);
        assert_eq!(info.selection_count.text().as_str(), "40");
        assert!(info.selection_controls.is_visible());
        assert!(info.selection_clear.is_visible());
        assert_eq!(
            info.selection_controls.parent().unwrap(),
            info.root
                .first_child()
                .unwrap()
                .downcast::<gtk::CenterBox>()
                .unwrap()
                .end_widget()
                .unwrap()
        );
        assert_eq!(
            info.selection_count.parent().unwrap(),
            info.selection_controls.clone().upcast::<gtk::Widget>()
        );
        assert_eq!(
            info.selection_clear.parent().unwrap(),
            info.selection_controls.clone().upcast::<gtk::Widget>()
        );
        assert_eq!(
            info.metadata_stack.visible_child_name().as_deref(),
            Some("selection")
        );

        // Viewer/single selection restores photo metadata and frees the room.
        info.show_gallery_selection(1, &[]);
        assert!(!info.selection_controls.is_visible());
        info.show_gallery_selection(2, &[]);
        assert_eq!(info.selection_count.text().as_str(), "2");
        assert!(info.selection_controls.is_visible());
        info.show_gallery_selection(1, &[]);
        assert!(!info.selection_controls.is_visible());
        assert_eq!(
            info.metadata_stack.visible_child_name().as_deref(),
            Some("photo")
        );

        // Returning from the viewer with an empty gallery selection must
        // clear its prior photo metadata as well as the selection strip.
        let last_photo: PhotoObject = glib::Object::new();
        info.show_gallery_focus(Some(&last_photo));
        info.show_gallery_selection(0, &[]);
        assert!(!info.has_photo.get());
        assert!(info.filename.text().is_empty());
        assert!(!info.filename.is_visible());
        assert!(info.preview.icon_name().is_none());
        assert_eq!(
            info.metadata_stack.visible_child_name().as_deref(),
            Some("photo")
        );
    }
}

#[cfg(test)]
#[path = "infobar_responsive_tests.rs"]
mod responsive_tests;
