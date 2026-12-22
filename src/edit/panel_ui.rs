// Editor fragment included by editor.rs. Shared presentation pieces for the
// inspector panels built on the Draw panel's design language (Draw, Text).
// Their styling lives in src/css/edit_mode.css under `.pic-editor-panel`;
// neutral buttons in src/css/components/editor_buttons.css.

/// Colour palette swatch names and the CSS classes that paint them. Each
/// panel pairs these with its own stored colour values.
const EDITOR_COLOUR_SWATCHES: [(&str, &str); 8] = [
    ("White", "text-swatch-white"),
    ("Black", "text-swatch-black"),
    ("Red", "text-swatch-red"),
    ("Orange", "text-swatch-orange"),
    ("Yellow", "text-swatch-yellow"),
    ("Green", "text-swatch-green"),
    ("Blue", "text-swatch-blue"),
    ("Purple", "text-swatch-purple"),
];

fn editor_section_heading(parent: &gtk::Box, text: &str) {
    let heading = gtk::Label::new(Some(text));
    heading.set_xalign(0.0);
    heading.add_css_class("editor-section-heading");
    parent.append(&heading);
}

fn editor_section_divider(parent: &gtk::Box) {
    let divider = gtk::Separator::new(gtk::Orientation::Horizontal);
    divider.add_css_class("editor-section-divider");
    parent.append(&divider);
}

/// A vertical section: heading followed by its controls.
fn editor_section(parent: &gtk::Box, heading: &str) -> gtk::Box {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 6);
    section.set_hexpand(true);
    section.set_halign(gtk::Align::Fill);
    editor_section_heading(&section, heading);
    parent.append(&section);
    section
}

/// A section whose heading opens and closes it, with the sidebar's arrow.
/// The choice is saved under `setting`, so it holds for the next photo too.
/// Returns the box for its controls.
fn editor_collapsible_section(
    parent: &gtk::Box,
    connection: &Rc<RefCell<Connection>>,
    setting: &'static str,
    heading: &str,
) -> gtk::Box {
    editor_collapsible_section_with(parent, connection, setting, heading, None)
}

/// [`editor_collapsible_section`] with its reset in the heading, which also
/// shows while the section is closed.
fn editor_collapsible_section_with(
    parent: &gtk::Box,
    connection: &Rc<RefCell<Connection>>,
    setting: &'static str,
    heading: &str,
    reset: Option<&SectionReset>,
) -> gtk::Box {
    let arrow_name = |open: bool| if open { "pan-down-symbolic" } else { "pan-end-symbolic" };
    let open = crate::db::setting(&connection.borrow(), setting)
        .ok()
        .flatten()
        .as_deref()
        != Some("closed");

    let label = gtk::Label::new(Some(heading));
    label.set_xalign(0.0);
    label.add_css_class("editor-section-heading");
    let arrow = gtk::Image::from_icon_name(arrow_name(open));
    arrow.set_pixel_size(14);
    arrow.set_hexpand(true);
    arrow.set_halign(gtk::Align::End);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.append(&label);
    if let Some(reset) = reset {
        row.append(&reset.dot);
    }
    row.append(&arrow);
    let header = gtk::Button::new();
    header.set_child(Some(&row));
    header.add_css_class("flat");
    header.add_css_class("editor-section-toggle");
    header.update_relation(&[gtk::accessible::Relation::LabelledBy(&[label.upcast_ref()])]);
    header.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
    if let Some(reset) = reset {
        // Above the heading's button, not in it: a button holds no button.
        let stage = gtk::Overlay::new();
        stage.set_child(Some(&header));
        stage.add_overlay(&reset.button);
        parent.append(&stage);
    } else {
        parent.append(&header);
    }

    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_visible(open);
    parent.append(&content);

    let connection = connection.clone();
    let content_for_click = content.downgrade();
    header.connect_clicked(move |header| {
        let Some(content) = content_for_click.upgrade() else {
            return;
        };
        let open = !content.get_visible();
        content.set_visible(open);
        arrow.set_icon_name(Some(arrow_name(open)));
        header.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
        let value = if open { "open" } else { "closed" };
        if let Err(error) = crate::db::set_setting(&connection.borrow(), setting, value) {
            eprintln!("PIC_EDIT could not save {setting}: {error}");
        }
    });
    content
}

/// A Tools section's reset: an arrow in its heading, with a dot after the
/// title. Both show only while the section has something to reset.
#[derive(Clone)]
struct SectionReset {
    dot: gtk::Label,
    button: gtk::Button,
    changed: Rc<dyn Fn(&EditRecipe) -> bool>,
    reset: Rc<dyn Fn(&mut EditRecipe)>,
}

impl SectionReset {
    /// `name` as in "Reset light". `changed` says whether the section differs
    /// from neutral, and `reset` makes it neutral.
    fn new(
        name: &str,
        changed: impl Fn(&EditRecipe) -> bool + 'static,
        reset: impl Fn(&mut EditRecipe) + 'static,
    ) -> Self {
        let button = gtk::Button::from_icon_name("object-rotate-left-symbolic");
        let label = format!("Reset {}", name.to_lowercase());
        button.set_tooltip_text(Some(&label));
        button.update_property(&[gtk::accessible::Property::Label(&label)]);
        button.add_css_class("flat");
        button.add_css_class("editor-link-button");
        button.add_css_class("editor-section-reset");
        button.set_halign(gtk::Align::End);
        button.set_valign(gtk::Align::Center);
        button.set_margin_end(20); // Left of the section's own arrow.
        Self {
            dot: editor_change_dot(),
            button,
            changed: Rc::new(changed),
            reset: Rc::new(reset),
        }
    }

    /// Make the arrow and the dot follow a recipe. Holds the widgets weakly.
    fn follower(&self) -> impl Fn(&EditRecipe) {
        let (dot, button) = (self.dot.downgrade(), self.button.downgrade());
        let changed = self.changed.clone();
        move |recipe| {
            let changed = changed(recipe);
            if let (Some(dot), Some(button)) = (dot.upgrade(), button.upgrade()) {
                dot.set_visible(changed);
                button.set_visible(changed);
            }
        }
    }

    /// A click is one Undo step; `edited` then shows the new recipe.
    fn connect(&self, session: &Rc<RefCell<EditSession>>, edited: &Rc<dyn Fn()>) {
        let (session, edited, reset) = (session.clone(), edited.clone(), self.reset.clone());
        self.button.connect_clicked(move |_| {
            session.borrow_mut().mutate(|recipe| reset(recipe));
            edited();
        });
    }
}

/// Marks something that differs from its neutral setting.
fn editor_change_dot() -> gtk::Label {
    let dot = gtk::Label::new(Some("•"));
    dot.add_css_class("editor-change-dot");
    dot.set_accessible_role(gtk::AccessibleRole::Presentation);
    dot
}

/// A small reset that reads as a link.
fn editor_reset_button(label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.add_css_class("flat");
    button.add_css_class("editor-link-button");
    button.set_valign(gtk::Align::Center);
    button
}

/// Flat toggle used for tool and formatting choices.
fn editor_tool_button(icon: &impl IsA<gtk::Widget>, label: &str) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::new();
    button.set_child(Some(icon));
    button.set_size_request(0, 34);
    button.set_tooltip_text(Some(label));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button.add_css_class("flat");
    button.add_css_class("editor-tool-button");
    button
}

/// Equal-width buttons laid out `columns` per row.
fn editor_button_group<W: IsA<gtk::Widget>>(columns: usize, buttons: &[&W]) -> gtk::Grid {
    let grid = gtk::Grid::new();
    grid.set_hexpand(true);
    grid.set_halign(gtk::Align::Fill);
    grid.set_column_homogeneous(true);
    grid.set_row_homogeneous(true);
    grid.set_column_spacing(6);
    grid.set_row_spacing(6);
    grid.add_css_class("editor-tool-group");
    for (index, button) in buttons.iter().enumerate() {
        button.set_hexpand(true);
        grid.attach(
            *button,
            (index % columns) as i32,
            (index / columns) as i32,
            1,
            1,
        );
    }
    grid
}

/// Mark the swatch whose preset `matches` as the selected colour, or the
/// custom-colour button when no preset does (a picked colour).
fn mark_selected_swatch<T>(
    buttons: &[(gtk::Button, T)],
    custom: &gtk::Button,
    matches: impl Fn(&T) -> bool,
) {
    let mut found = false;
    for (button, preset) in buttons {
        let selected = !found && matches(preset);
        found |= selected;
        set_swatch_selected(button, selected);
    }
    set_swatch_selected(custom, !found);
}

fn set_swatch_selected(button: &gtk::Button, selected: bool) {
    if selected {
        button.add_css_class("swatch-selected");
    } else {
        button.remove_css_class("swatch-selected");
    }
    button.update_state(&[gtk::accessible::State::Pressed(if selected {
        gtk::AccessibleTristate::True
    } else {
        gtk::AccessibleTristate::False
    })]);
}

/// Swatch row for the shared palette plus a trailing custom-colour button.
fn editor_colour_palette<T: Copy>(
    values: [T; 8],
) -> (gtk::Box, Vec<(gtk::Button, T)>, gtk::Button) {
    let swatches = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    swatches.set_hexpand(true);
    swatches.set_halign(gtk::Align::Fill);
    swatches.set_homogeneous(true);
    swatches.add_css_class("text-colour-swatches");
    let mut buttons = Vec::with_capacity(values.len());
    for ((name, class), value) in EDITOR_COLOUR_SWATCHES.into_iter().zip(values) {
        let swatch = gtk::Button::new();
        swatch.set_size_request(0, 28);
        swatch.add_css_class("text-colour-swatch");
        swatch.add_css_class(class);
        swatch.set_tooltip_text(Some(name));
        swatches.append(&swatch);
        buttons.push((swatch, value));
    }
    let custom = gtk::Button::new();
    custom.set_size_request(0, 28);
    custom.add_css_class("text-colour-swatch");
    custom.set_tooltip_text(Some("Choose custom colour"));
    let custom_icon = gtk::Image::from_icon_name("color-select-symbolic");
    custom_icon.set_pixel_size(16);
    custom.set_child(Some(&custom_icon));
    swatches.append(&custom);
    (swatches, buttons, custom)
}

/// Row of equally expanding control columns (e.g. two sliders side by side).
fn editor_control_columns(parent: &gtk::Box) -> gtk::Box {
    let columns = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    columns.set_hexpand(true);
    parent.append(&columns);
    columns
}

/// A labelled control column: title (and optional value) above the control.
fn editor_control_column(
    parent: &gtk::Box,
    label: &str,
    value: Option<&gtk::Label>,
    control: &impl IsA<gtk::Widget>,
) {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
    column.set_hexpand(true);
    column.add_css_class("editor-slider-column");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let title = gtk::Label::new(Some(label));
    title.set_xalign(0.0);
    title.set_hexpand(true);
    row.append(&title);
    if let Some(value) = value {
        row.append(value);
    }
    column.append(&row);
    column.append(control);
    parent.append(&column);
}

fn editor_slider_column(
    parent: &gtk::Box,
    label: &str,
    range: (f64, f64, f64),
    initial: f64,
    format: impl Fn(f64) -> String + 'static,
) -> (gtk::Scale, gtk::Label) {
    let (min, max, step) = range;
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
    scale.set_value(initial);
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.set_tooltip_text(Some(label));
    scale.add_css_class("edit-adjustment-scale");
    let value = gtk::Label::new(Some(&format(initial)));
    value.set_xalign(1.0);
    value.add_css_class("editor-slider-value");
    {
        let value_label = value.clone();
        scale.connect_value_changed(move |scale| value_label.set_text(&format(scale.value())));
    }
    editor_control_column(parent, label, Some(&value), &scale);
    (scale, value)
}

/// The one style for every non-primary panel button, plain or toggle.
/// Styled in src/css/components/editor_buttons.css, above theme gradients.
fn editor_neutral_button(button: &impl IsA<gtk::Widget>) {
    button.add_css_class("editor-neutral-button");
}

/// Section heading with small actions on its right.
fn editor_heading_with_actions(parent: &gtk::Box, text: &str, actions: &[&gtk::Widget]) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.set_hexpand(true);
    let heading = gtk::Label::new(Some(text));
    heading.set_xalign(0.0);
    heading.set_hexpand(true);
    heading.add_css_class("editor-section-heading");
    row.append(&heading);
    for &action in actions {
        action.set_valign(gtk::Align::Center);
        editor_neutral_button(action);
        action.add_css_class("editor-heading-action");
        row.append(action);
    }
    parent.append(&row);
}

/// Bottom row of equal-width panel actions (e.g. Reset Crop + Apply Crop).
fn editor_action_row(parent: &gtk::Box, buttons: &[&gtk::Button]) {
    editor_section_divider(parent);
    for button in buttons {
        if !button.has_css_class("suggested-action") {
            editor_neutral_button(*button);
        }
    }
    let row = editor_button_group(buttons.len(), buttons);
    row.add_css_class("editor-action-row");
    parent.append(&row);
}

/// One row: "Offset" title, then X and Y spin buttons in photo pixels.
fn editor_offset_row(parent: &gtk::Box) -> (gtk::SpinButton, gtk::SpinButton) {
    let offset_x = gtk::SpinButton::with_range(-100000.0, 100000.0, 1.0);
    let offset_y = gtk::SpinButton::with_range(-100000.0, 100000.0, 1.0);
    offset_x.set_tooltip_text(Some(
        "Horizontal offset (px)",
    ));
    offset_y.set_tooltip_text(Some(
        "Vertical offset (px)",
    ));
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.set_hexpand(true);
    row.add_css_class("editor-offset-row");
    let title = gtk::Label::new(Some("Offset"));
    title.set_xalign(0.0);
    title.add_css_class("editor-control-title");
    row.append(&title);
    for (axis, spin) in [("X", &offset_x), ("Y", &offset_y)] {
        spin.set_hexpand(true);
        // Minimum stays 3 chars so the panel fits its narrowest divider
        // position (305 px); natural width grows to show values like -1250.
        spin.set_width_chars(3);
        spin.set_max_width_chars(6);
        spin.add_css_class("edit-offset-spin");
        let label = gtk::Label::new(Some(axis));
        label.set_margin_start(4);
        row.append(&label);
        row.append(spin);
    }
    parent.append(&row);
    (offset_x, offset_y)
}

/// Placement buttons ← ↑ • ↓ →, keyed by (column, row) of the 3×3 anchor
/// model, plus a trailing ↔ action button that centres left to right and
/// keeps the current height. Corner anchors stay reachable by dragging on
/// the canvas.
fn editor_position_buttons(
    parent: &gtk::Box,
) -> (Vec<((u8, u8), gtk::ToggleButton)>, gtk::Button) {
    let mut buttons: Vec<((u8, u8), gtk::ToggleButton)> = Vec::with_capacity(5);
    for (glyph, tooltip, cell) in [
        ("←", "Centre left", (0, 1)),
        ("↑", "Top centre", (1, 0)),
        ("•", "Centre", (1, 1)),
        ("↓", "Bottom centre", (1, 2)),
        ("→", "Centre right", (2, 1)),
    ] {
        let button = editor_tool_button(&gtk::Label::new(Some(glyph)), tooltip);
        if let Some((_, first)) = buttons.first() {
            button.set_group(Some(first));
        }
        buttons.push((cell, button));
    }
    if let Some((_, centre)) = buttons.iter().find(|(cell, _)| *cell == (1, 1)) {
        centre.set_active(true);
    }
    let centre_across = gtk::Button::new();
    centre_across.set_child(Some(&gtk::Label::new(Some("↔"))));
    centre_across.set_size_request(0, 34);
    let tooltip = "Centre horizontally";
    centre_across.set_tooltip_text(Some(tooltip));
    centre_across.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    centre_across.add_css_class("flat");
    centre_across.add_css_class("editor-tool-button");
    let mut widgets: Vec<gtk::Widget> = buttons
        .iter()
        .map(|(_, button)| button.clone().upcast())
        .collect();
    widgets.push(centre_across.clone().upcast());
    let row = editor_button_group(widgets.len(), &widgets.iter().collect::<Vec<_>>());
    row.add_css_class("editor-format-group");
    parent.append(&row);
    (buttons, centre_across)
}

/// Runs `pick` whenever the user picks a placement button, including the one
/// already active: after a drag the nearest cell (usually Centre) stays
/// active, and clicking it must still snap the layer back (#300).
fn on_position_pick(button: &gtk::ToggleButton, pick: impl Fn() + 'static) {
    // A grouped toggle emits no `toggled` when an active member is clicked,
    // but `clicked` always fires; its default handler has already made the
    // button active by the time this runs.
    button.connect_clicked(move |_| pick());
}

#[cfg(test)]
mod position_button_tests {
    use super::*;

    #[test]
    #[ignore = "needs a GTK display"]
    fn clicking_the_already_active_centre_button_still_picks_it() {
        gtk::init().expect("GTK test display");
        let parent = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let (buttons, _) = editor_position_buttons(&parent);
        let (_, centre) = buttons
            .iter()
            .find(|(cell, _)| *cell == (1, 1))
            .expect("Centre button");
        assert!(centre.is_active());
        let picks = Rc::new(Cell::new(0));
        {
            let picks = picks.clone();
            on_position_pick(centre, move || picks.set(picks.get() + 1));
        }
        centre.emit_clicked();
        assert_eq!(picks.get(), 1);
        assert!(centre.is_active());
    }
}
