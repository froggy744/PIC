// Editor fragment included by editor.rs. Provides the Text panel tab for
// creating and editing text layers.

// Shared by the list, canvas and formatting controls. Keep the last
// selected layer as the reference for the sliders.
#[derive(Default)]
struct TextSelection {
    indices: RefCell<Vec<usize>>,
    order: RefCell<Vec<String>>,
}

impl TextSelection {
    fn get(&self) -> Option<usize> {
        self.indices.borrow().last().copied()
    }

    fn set(&self, index: Option<usize>) {
        self.indices.replace(index.into_iter().collect());
    }

    // A deletion or history jump can put a different layer at the same index.
    fn reconcile(&self, layers: &[TextLayerSpec]) {
        let mut order = self.order.borrow_mut();
        if order.iter().eq(layers.iter().map(|layer| &layer.id)) {
            return;
        }
        let mut indices = self.indices.borrow_mut();
        let added = indices.len() == 1 && indices[0] >= order.len() && indices[0] < layers.len();
        if !added {
            *indices = indices.iter().filter_map(|&index| {
                let id = order.get(index)?;
                layers.iter().position(|layer| &layer.id == id)
            }).collect();
        }
        if indices.is_empty() && !layers.is_empty() {
            indices.push(0);
        }
        *order = layers.iter().map(|layer| layer.id.clone()).collect();
    }

    fn multiple(&self) -> bool {
        self.indices.borrow().len() > 1
    }

    fn pick(&self, index: usize, additive: bool) {
        let mut indices = self.indices.borrow_mut();
        if !additive && !indices.contains(&index) {
            indices.clear();
        }
        indices.retain(|i| *i != index);
        indices.push(index);
    }

    fn select_box(
        &self,
        layers: &[TextLayerSpec],
        dims: (i32, i32),
        start: (f32, f32),
        end: (f32, f32),
        additive: bool,
    ) {
        if !additive {
            self.set(None);
        }
        for (index, layer) in layers.iter().enumerate().filter(|(_, layer)| layer.visible) {
            let Some(rect) = text_norm_rect(layer, dims.0 as f32, dims.1 as f32) else {
                continue;
            };
            if rect.left <= start.0.max(end.0) && rect.left + rect.width >= start.0.min(end.0)
                && rect.top <= start.1.max(end.1) && rect.top + rect.height >= start.1.min(end.1)
            {
                self.pick(index, true);
            }
        }
    }

    fn delete_selected(&self, session: &mut EditSession) -> bool {
        let mut indices = self.indices.take();
        if indices.is_empty() {
            return false;
        }
        indices.sort_unstable();
        session.mutate(|recipe| {
            for index in indices.into_iter().rev() {
                recipe.text_layers.remove(index);
            }
        });
        self.reconcile(&session.recipe.text_layers);
        // Key repeat must never delete an unselected neighbour.
        self.set(None);
        true
    }

    /// Put the selected layers on the layer clipboard, in stacking order.
    /// An empty selection leaves the clipboard as it was.
    fn copy(&self, layers: &[TextLayerSpec]) {
        let mut indices = self.indices.borrow().clone();
        indices.sort_unstable();
        indices.dedup();
        let copied: Vec<_> = indices.iter().filter_map(|&i| layers.get(i).cloned()).collect();
        if !copied.is_empty() {
            LAYER_CLIPBOARD.with(|clipboard| clipboard.borrow_mut().text = copied);
        }
    }

    /// Add the clipboard's layers on top, a step down and right of the last
    /// paste, as one Undo step, and select them.
    fn paste(&self, session: &mut EditSession) -> bool {
        let pasted = LAYER_CLIPBOARD.with(|clipboard| {
            let mut clipboard = clipboard.borrow_mut();
            for layer in clipboard.text.iter_mut() {
                layer.x = (layer.x + LAYER_PASTE_OFFSET).clamp(0.0, 1.0);
                layer.y = (layer.y + LAYER_PASTE_OFFSET).clamp(0.0, 1.0);
            }
            clipboard.text.clone()
        });
        if pasted.is_empty() {
            return false;
        }
        let first = session.recipe.text_layers.len();
        session.mutate(|recipe| {
            recipe.text_layers.extend(pasted.into_iter().map(|layer| TextLayerSpec {
                id: TextLayerSpec::new_default().id,
                ..layer
            }));
        });
        let layers = &session.recipe.text_layers;
        self.order.replace(layers.iter().map(|layer| layer.id.clone()).collect());
        self.indices.replace((first..layers.len()).collect());
        true
    }

    fn apply(&self, recipe: &mut EditRecipe, mut edit: impl FnMut(&mut TextLayerSpec)) {
        for &index in self.indices.borrow().iter() {
            if let Some(layer) = recipe.text_layers.get_mut(index) {
                edit(layer);
            }
        }
    }
}

fn font_family_display_name(name: &str) -> String {
    let mut chars = name.chars();
    let display = chars.by_ref().take(18).collect::<String>();
    if chars.next().is_some() {
        format!("{display}…")
    } else {
        display
    }
}

#[allow(clippy::too_many_arguments)]
fn build_text_panel(
    parent: &gtk::Box,
    connection: Rc<RefCell<Connection>>,
    photo: crate::photo_object::PhotoObject,
    session: Rc<RefCell<EditSession>>,
    selected: Rc<TextSelection>,
    syncing: Rc<Cell<bool>>,
    update_history_buttons: Rc<dyn Fn()>,
    redraw_canvas: Rc<dyn Fn()>,
    update_canvas_input: Rc<dyn Fn()>,
    text_toggle: gtk::ToggleButton,
    photo_dimensions: Rc<Cell<(i32, i32)>>,
) -> Rc<dyn Fn()> {
    use gtk::pango::prelude::*;
    // Both actions can create the first layer.
    let metadata = gtk::MenuButton::new();
    metadata.set_label("Metadata");
    metadata.set_always_show_arrow(false);
    metadata.set_tooltip_text(Some("Insert a field that updates when pasted onto another photo"));
    let add_text = gtk::Button::with_label("+ Add text");
    add_text.set_tooltip_text(Some("Add a text layer on top of this photo"));
    editor_heading_with_actions(parent, "TEXT", &[metadata.upcast_ref(), add_text.upcast_ref()]);

    let fields = Rc::new(super::text_metadata::editor_fields(&connection.borrow(), &photo));
    let selected_section = gtk::Box::new(gtk::Orientation::Vertical, 10);
    selected_section.set_hexpand(true);
    selected_section.set_halign(gtk::Align::Fill);
    selected_section.add_css_class("overlay-selected-section");
    parent.append(&selected_section);

    let text_scroll = gtk::ScrolledWindow::new();
    text_scroll.add_css_class("pic-text-editor-surface");
    text_scroll.set_hexpand(true);
    text_scroll.set_halign(gtk::Align::Fill);
    text_scroll.set_direction(gtk::TextDirection::Ltr);
    text_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    text_scroll.set_min_content_height(76);
    text_scroll.set_min_content_width(1);
    text_scroll.set_propagate_natural_width(false);
    text_scroll.connect_notify_local(Some("width"), |scroll, _| {
        let scroll = scroll.clone();
        glib::idle_add_local_once(move || {
            let adjustment = scroll.hadjustment();
            adjustment.set_value(adjustment.lower());
        });
    });
    let text_view = gtk::TextView::new();
    text_view.set_wrap_mode(gtk::WrapMode::WordChar);
    text_view.set_size_request(1, -1);
    text_view.set_hexpand(true);
    text_view.set_top_margin(6);
    text_view.set_bottom_margin(6);
    text_view.set_left_margin(6);
    text_view.set_right_margin(6);
    text_scroll.set_child(Some(&text_view));
    selected_section.append(&text_scroll);
    editor_section_divider(&selected_section);

    // Typography: family, then the style and alignment toggles in one group.
    let typography_section = editor_section(&selected_section, "TYPOGRAPHY");
    let font_map = pangocairo::FontMap::new();
    let mut families = font_map
        .list_families()
        .into_iter()
        .map(|family| family.name().to_string())
        .collect::<Vec<_>>();
    families.sort_by_key(|name| name.to_lowercase());
    let font_labels = families
        .iter()
        .map(|family| font_family_display_name(family))
        .collect::<Vec<_>>();
    let font_model =
        gtk::StringList::new(&font_labels.iter().map(String::as_str).collect::<Vec<_>>());
    let font_names = Rc::new(RefCell::new(families));
    let font_combo = gtk::DropDown::new(Some(font_model.clone()), None::<&gtk::Expression>);
    font_combo.set_hexpand(true);
    font_combo.set_size_request(0, -1);
    font_combo.add_css_class("text-font-picker");
    font_combo.set_tooltip_text(Some("Font family"));
    font_combo.set_selected(0);
    typography_section.append(&font_combo);
    let format_icon = |name: &str| {
        let icon = gtk::Image::from_icon_name(name);
        icon.set_pixel_size(16);
        icon
    };
    let format_letter = |markup: &str| {
        let letter = gtk::Label::new(None);
        letter.set_markup(markup);
        letter
    };
    let bold_button = editor_tool_button(&format_letter("<b>B</b>"), "Bold");
    let italic_button = editor_tool_button(&format_letter("<i>I</i>"), "Italic");
    let left_button = editor_tool_button(&format_icon("format-justify-left-symbolic"), "Left");
    left_button.set_active(true);
    let center_button =
        editor_tool_button(&format_icon("format-justify-center-symbolic"), "Centre");
    center_button.set_group(Some(&left_button));
    let right_button = editor_tool_button(&format_icon("format-justify-right-symbolic"), "Right");
    right_button.set_group(Some(&left_button));
    let format_group = editor_button_group(
        5,
        &[
            &bold_button,
            &italic_button,
            &left_button,
            &center_button,
            &right_button,
        ],
    );
    format_group.add_css_class("editor-format-group");
    typography_section.append(&format_group);
    let align_buttons = vec![
        (TextAlign::Left, left_button.clone()),
        (TextAlign::Center, center_button),
        (TextAlign::Right, right_button),
    ];
    editor_section_divider(&selected_section);

    let colour_row = editor_section(&selected_section, "COLOUR");
    let colour_button = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
    colour_button.set_tooltip_text(Some("Choose custom colour"));
    colour_button.set_rgba(&gtk::gdk::RGBA::new(1.0, 1.0, 1.0, 1.0));
    let (colour_swatches, swatch_buttons, custom_swatch) = editor_colour_palette([
        (1.0, 1.0, 1.0),
        (0.05, 0.05, 0.05),
        (0.95, 0.12, 0.12),
        (1.0, 0.48, 0.0),
        (1.0, 0.9, 0.05),
        (0.12, 0.72, 0.28),
        (0.15, 0.42, 1.0),
        (0.68, 0.3, 0.88),
    ]);
    colour_row.append(&colour_swatches);
    editor_section_divider(&selected_section);

    // Size and opacity side by side.
    let appearance_columns = editor_control_columns(&selected_section);
    let (size_slider, _size_value) =
        editor_slider_column(&appearance_columns, "Size", (0.5, 50.0, 0.5), 4.5, |n| {
            format!("{n:.1}%")
        });
    size_slider.set_tooltip_text(Some("Font size as a percentage of the photo height"));
    let (opacity_row, _opacity_value) =
        editor_slider_column(&appearance_columns, "Opacity", (0.0, 1.0, 0.01), 1.0, |n| {
            format!("{:.0}%", n * 100.0)
        });
    opacity_row.set_digits(2);
    add_scale_default_affordance(&opacity_row, 1.0);
    editor_section_divider(&selected_section);

    // Position: anchor grid with its offsets, then the placement shortcuts.
    let position_section = editor_section(&selected_section, "POSITION");
    let (offset_x, offset_y) = editor_offset_row(&position_section);
    let (anchor_buttons, centre_across) = editor_position_buttons(&position_section);
    let fit_width = gtk::Button::with_label("Fit Width");
    fit_width.set_tooltip_text(Some("Scale text to span the photo width"));
    fit_width.add_css_class("crop-reset-button");
    let fit_screen = gtk::Button::with_label("Fit Screen");
    fit_screen.set_tooltip_text(Some("Scale text to fit inside the photo"));
    fit_screen.add_css_class("crop-reset-button");
    let reset_placement = gtk::Button::with_label("Reset");
    reset_placement.set_tooltip_text(Some("Centre this text and reset its position offsets"));
    reset_placement.add_css_class("crop-reset-button");
    for button in [&fit_width, &fit_screen, &reset_placement] {
        editor_neutral_button(button);
    }
    let fit_row = editor_button_group(3, &[&fit_width, &fit_screen, &reset_placement]);
    fit_row.add_css_class("edit-fit-row");
    position_section.append(&fit_row);

    // Layers: choose which text layer the controls above edit.
    editor_section_divider(parent);
    let select_all = gtk::Button::with_label("Select all");
    editor_heading_with_actions(parent, "TEXT LAYERS", &[select_all.upcast_ref()]);
    let list = gtk::ListBox::new();
    list.set_hexpand(true);
    list.set_halign(gtk::Align::Fill);
    list.set_selection_mode(gtk::SelectionMode::Multiple);
    list.set_tooltip_text(Some("Ctrl-click to select individual layers, Shift-click for a range"));
    list.add_css_class("overlay-list");
    parent.append(&list);
    {
        let list = list.clone();
        select_all.connect_clicked(move |_| list.select_all());
    }

    // Each layer row carries its own trash button. Deleting keeps the
    // selection on the same layer (or lets sync pick the first one).
    let sync_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let delete_layer: Rc<dyn Fn(usize)> = {
        let session = session.clone();
        let selected = selected.clone();
        let update_history_buttons = update_history_buttons.clone();
        let sync_slot = sync_slot.clone();
        Rc::new(move |index| {
            session.borrow_mut().mutate(move |recipe| {
                if index < recipe.text_layers.len() {
                    recipe.text_layers.remove(index);
                }
            });
            selected.reconcile(&session.borrow().recipe.text_layers);
            update_history_buttons();
            // Rebuild the rows after this click handler returns, since the
            // clicked button belongs to a row that sync removes.
            let sync_slot = sync_slot.clone();
            glib::idle_add_local_once(move || {
                if let Some(sync) = sync_slot.borrow().clone() {
                    sync();
                }
            });
        })
    };

    let sync: Rc<dyn Fn()> = {
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let list = list.clone();
        let metadata = metadata.clone();
        let row_labels = RefCell::new(Vec::<gtk::Label>::new());
        let selected_section = selected_section.clone();
        let text_view = text_view.clone();
        let font_combo = font_combo.clone();
        let font_model = font_model.clone();
        let font_names = font_names.clone();
        let colour_button = colour_button.clone();
        let size_slider = size_slider.clone();
        let bold_button = bold_button.clone();
        let italic_button = italic_button.clone();
        let align_buttons = align_buttons.clone();
        let opacity_row = opacity_row.clone();
        let anchor_buttons = anchor_buttons.clone();
        let delete_layer = delete_layer.clone();
        let offset_x = offset_x.clone();
        let offset_y = offset_y.clone();
        let photo_dimensions = photo_dimensions.clone();
        let redraw_canvas = redraw_canvas.clone();
        let update_canvas_input = update_canvas_input.clone();
        Rc::new(move || {
            syncing.set(true);
            let layers = session.borrow().recipe.text_layers.clone();
            selected.reconcile(&layers);
            let active = selected.get();
            let multiple = selected.multiple();
            selected_section.set_sensitive(active.is_some());
            text_view.set_sensitive(!multiple);
            metadata.set_sensitive(!multiple);
            position_section.set_sensitive(!multiple);
            select_all.set_sensitive(layers.len() > 1);

            // Keep GTK's range anchor and keyboard focus across style changes.
            let mut labels = row_labels.borrow_mut();
            while labels.len() > layers.len() {
                labels.pop();
                list.remove(&list.last_child().unwrap());
            }
            for (index, layer) in layers.iter().enumerate() {
                if index == labels.len() {
                    let row = gtk::ListBoxRow::new();
                    let label = gtk::Label::new(None);
                    label.set_xalign(0.0);
                    label.set_hexpand(true);
                    label.set_single_line_mode(true);
                    label.set_max_width_chars(24);
                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    let row_content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                    row_content.append(&label);
                    let trash = gtk::Button::from_icon_name("user-trash-symbolic");
                    trash.add_css_class("flat");
                    trash.add_css_class("editor-row-delete");
                    trash.set_valign(gtk::Align::Center);
                    trash.set_tooltip_text(Some("Delete this text layer from the photo"));
                    {
                        let delete_layer = delete_layer.clone();
                        trash.connect_clicked(move |_| delete_layer(index));
                    }
                    row_content.append(&trash);
                    row.set_child(Some(&row_content));
                    list.append(&row);
                    labels.push(label);
                }
                let first_line = layer.text.lines().next().unwrap_or("");
                let mut preview = first_line.chars().take(40).collect::<String>();
                if first_line.chars().count() > 40 {
                    preview.push('…');
                }
                let name = if preview.is_empty() {
                    "Text".to_string()
                } else {
                    format!("Text: {preview}")
                };
                let visibility = if layer.visible { "" } else { " · hidden" };
                labels[index].set_text(&format!("{name}{visibility}"));
                let row = list.row_at_index(index as i32).unwrap();
                let wanted = selected.indices.borrow().contains(&index);
                if wanted != row.is_selected() {
                    if wanted {
                        list.select_row(Some(&row));
                    } else {
                        list.unselect_row(&row);
                    }
                }
            }

            if let Some(layer) = active.and_then(|index| layers.get(index)) {
                let buffer = text_view.buffer();
                let start = buffer.start_iter();
                let end = buffer.end_iter();
                let current = buffer.text(&start, &end, false);
                let summary;
                let source = if multiple {
                    summary = format!("{} layers selected", selected.indices.borrow().len());
                    &summary
                } else {
                    layer.template.as_ref().unwrap_or(&layer.text)
                };
                if current.as_str() != source {
                    buffer.set_text(source);
                }
                size_slider.set_value(f64::from(layer.size) * 100.0);
                let indices = selected.indices.borrow();
                let mut group = indices.iter().map(|&i| &layers[i]);
                bold_button.set_active(group.clone().all(|item| item.bold));
                italic_button.set_active(group.clone().all(|item| item.italic));
                for (align, button) in &align_buttons {
                    button.set_active(group.clone().all(|item| item.align == *align));
                }
                // GtkDropDown always selects an item. Only keep the mixed
                // entry while the selected layers actually disagree.
                let count = font_names.borrow().len() as u32;
                if font_model.n_items() > count {
                    font_model.remove(count);
                }
                let existing_font = font_names
                    .borrow()
                    .iter()
                    .position(|name| name == &layer.font_family);
                let font_index = existing_font.unwrap_or_else(|| {
                    font_model.append(&font_family_display_name(&layer.font_family));
                    let mut names = font_names.borrow_mut();
                    names.push(layer.font_family.clone());
                    names.len() - 1
                });
                font_combo.set_selected(if group.all(|item| item.font_family == layer.font_family) {
                    font_index as u32
                } else {
                    font_model.append("Mixed fonts");
                    font_names.borrow().len() as u32
                });
                let (red, green, blue, alpha) = layer.color_rgba();
                let rgba = if indices.iter().all(|&i| layers[i].color == layer.color) {
                    gtk::gdk::RGBA::new(red, green, blue, alpha)
                } else {
                    gtk::gdk::RGBA::new(0.0, 0.0, 0.0, 0.0)
                };
                colour_button.set_rgba(&rgba);
                opacity_row.set_value(f64::from(layer.opacity));
                for (anchor, button) in &anchor_buttons {
                    let (width, height) = photo_dimensions.get();
                    let (col, row, x_offset, y_offset) = text_grid_position(layer, width, height);
                    button.set_active((col, row) == *anchor);
                    offset_x.set_value(x_offset);
                    offset_y.set_value(y_offset);
                }
            } else {
                text_view.buffer().set_text("");
                colour_button.set_rgba(&gtk::gdk::RGBA::new(1.0, 1.0, 1.0, 1.0));
                opacity_row.set_value(1.0);
                for ((col, row), button) in &anchor_buttons {
                    button.set_active((*col, *row) == (1, 1));
                }
                offset_x.set_value(0.0);
                offset_y.set_value(0.0);
            }
            syncing.set(false);
            redraw_canvas();
            update_canvas_input();
        })
    };

    {
        let selected = selected.clone();
        let syncing = syncing.clone();
        let sync = sync.clone();
        list.connect_selected_rows_changed(move |list| {
            if syncing.get() {
                return;
            }
            let indices = list.selected_rows().iter().map(|row| row.index() as usize).collect();
            selected.indices.replace(indices);
            sync();
        });
    }

    {
        let session = session.clone();
        let selected = selected.clone();
        let update_history_buttons = update_history_buttons.clone();
        let sync = sync.clone();
        let text_toggle = text_toggle.clone();
        let active = selected.clone();
        let add_layer = move |layer: TextLayerSpec| {
            session.borrow_mut().mutate(|recipe| {
                recipe.text_layers.push(layer);
            });
            let index = session.borrow().recipe.text_layers.len().saturating_sub(1);
            selected.set(Some(index));
            text_toggle.set_active(true);
            update_history_buttons();
            sync();
        };
        let view = text_view.clone();
        let add_default = add_layer.clone();
        add_text.connect_clicked(move |_| {
            add_default(TextLayerSpec::new_default());
            let buffer = view.buffer();
            buffer.select_range(&buffer.end_iter(), &buffer.start_iter());
            view.grab_focus();
        });
        let view = text_view.clone();
        let values = fields.clone();
        super::text_metadata::attach(&metadata, fields.clone(), move |value| {
            if active.get().is_some() {
                let buffer = view.buffer();
                buffer.delete_selection(true, true);
                buffer.insert_at_cursor(value);
            } else {
                let mut layer = TextLayerSpec::new_default();
                super::text_metadata::set_text(&mut layer, value, &values);
                add_layer(layer);
            }
            view.grab_focus();
        });
    }

    sync_slot.replace(Some(sync.clone()));

    {
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let update_history_buttons = update_history_buttons.clone();
        let redraw_canvas = redraw_canvas.clone();
        let sync = sync.clone();
        // The typing burst is one continuous edit, settled by a pause.
        let typing = Rc::new(RefCell::new(super::continuous_edit::ContinuousEdit::default()));
        let typing_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        text_view.buffer().connect_changed(move |buffer| {
            if syncing.get() {
                return;
            }
            let Some(index) = selected.get() else {
                return;
            };
            if selected.multiple() {
                return;
            }
            let text = {
                let start = buffer.start_iter();
                let end = buffer.end_iter();
                buffer.text(&start, &end, false).to_string()
            };
            typing
                .borrow_mut()
                .type_change(&mut session.borrow_mut(), |recipe| {
                    if let Some(layer) = recipe.text_layers.get_mut(index) {
                        super::text_metadata::set_text(layer, &text, &fields);
                    }
                });
            redraw_canvas();
            if let Some(previous) = typing_source.borrow_mut().take() {
                previous.remove();
            }
            let session = session.clone();
            let typing = typing.clone();
            let typing_source_for_timer = typing_source.clone();
            let update_history_buttons = update_history_buttons.clone();
            let sync = sync.clone();
            let source = glib::timeout_add_local(Duration::from_millis(700), move || {
                let settled = typing.borrow_mut().settle(&mut session.borrow_mut());
                if settled.is_some() {
                    update_history_buttons();
                    sync();
                }
                let _ = typing_source_for_timer.borrow_mut().take();
                glib::ControlFlow::Break
            });
            typing_source.borrow_mut().replace(source);
        });
    }

    {
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let update_history_buttons = update_history_buttons.clone();
        let redraw_canvas = redraw_canvas.clone();
        let font_names = font_names.clone();
        font_combo.connect_selected_notify(move |combo| {
            if syncing.get() {
                return;
            }
            let Some(family) = font_names.borrow().get(combo.selected() as usize).cloned() else {
                return;
            };
            let count = font_names.borrow().len() as u32;
            if font_model.n_items() > count {
                font_model.remove(count);
            }
            session.borrow_mut().mutate(|recipe| {
                selected.apply(recipe, |layer| {
                    layer.font_family = family.clone();
                });
            });
            update_history_buttons();
            redraw_canvas();
        });
    }

    {
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let update_history_buttons = update_history_buttons.clone();
        let redraw_canvas = redraw_canvas.clone();
        // A slider drag is one undo step, like the opacity slider.
        let has_layer: Rc<dyn Fn() -> bool> = {
            let selected = selected.clone();
            Rc::new(move || selected.get().is_some())
        };
        let changed: Rc<dyn Fn()> = {
            let update_history_buttons = update_history_buttons.clone();
            let redraw_canvas = redraw_canvas.clone();
            Rc::new(move || {
                update_history_buttons();
                redraw_canvas();
            })
        };
        super::continuous_edit::bind_scale(
            &size_slider,
            session,
            super::continuous_edit::ScaleHooks {
                syncing,
                enabled: has_layer,
                snap: None,
                changed: changed.clone(),
                settled: changed,
                trace: false,
            },
            move |recipe, value| {
                selected.apply(recipe, |layer| {
                    layer.size = ((value / 100.0) as f32).clamp(TextLayerSpec::MIN_SIZE, TextLayerSpec::MAX_SIZE);
                });
            },
        );
    }

    {
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let update_history_buttons = update_history_buttons.clone();
        let redraw_canvas = redraw_canvas.clone();
        colour_button.connect_rgba_notify(move |button| {
            if syncing.get() {
                return;
            }
            let rgba = button.rgba();
            let (red, green, blue, alpha) = (rgba.red(), rgba.green(), rgba.blue(), rgba.alpha());
            session.borrow_mut().mutate(|recipe| {
                selected.apply(recipe, |layer| {
                    layer.set_color_rgba(red, green, blue, alpha);
                });
            });
            update_history_buttons();
            redraw_canvas();
        });
    }

    {
        // The active colour's swatch carries the selection ring; it follows
        // the colour button, whichever way the colour changed.
        let swatches = swatch_buttons.clone();
        let custom = custom_swatch.clone();
        let mark = move |rgba: &gtk::gdk::RGBA| {
            let level = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            mark_selected_swatch(&swatches, &custom, |preset: &(f32, f32, f32)| {
                (level(preset.0), level(preset.1), level(preset.2))
                    == (level(rgba.red()), level(rgba.green()), level(rgba.blue()))
            });
        };
        mark(&colour_button.rgba());
        colour_button.connect_rgba_notify(move |button| mark(&button.rgba()));
    }
    for (swatch, color) in swatch_buttons {
        let colour_button = colour_button.clone();
        swatch.connect_clicked(move |_| {
            colour_button.set_rgba(&gtk::gdk::RGBA::new(color.0, color.1, color.2, 1.0));
        });
    }

    {
        let colour_button = colour_button.clone();
        let chooser = gtk::ColorDialog::new();
        let colour_row = colour_row.clone();
        custom_swatch.connect_clicked(move |_| {
            let initial = colour_button.rgba();
            let dialog = chooser.clone();
            let result_button = colour_button.clone();
            let parent_window = colour_row
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok());
            if let Some(parent_window) = parent_window.as_ref() {
                dialog.choose_rgba(
                    Some(parent_window),
                    Some(&initial),
                    None::<&gtk::gio::Cancellable>,
                    move |result| {
                        if let Ok(color) = result {
                            result_button.set_rgba(&color);
                        }
                    },
                );
            } else {
                dialog.choose_rgba(
                    None::<&gtk::Window>,
                    Some(&initial),
                    None::<&gtk::gio::Cancellable>,
                    move |result| {
                        if let Ok(color) = result {
                            result_button.set_rgba(&color);
                        }
                    },
                );
            }
        });
    }

    for (button, apply) in [(bold_button.clone(), true), (italic_button.clone(), false)] {
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let update_history_buttons = update_history_buttons.clone();
        let redraw_canvas = redraw_canvas.clone();
        button.connect_toggled(move |button| {
            if syncing.get() {
                return;
            }
            let active = button.is_active();
            session.borrow_mut().mutate(|recipe| {
                selected.apply(recipe, |layer| {
                    if apply {
                        layer.bold = active;
                    } else {
                        layer.italic = active;
                    }
                });
            });
            update_history_buttons();
            redraw_canvas();
        });
    }

    for (align, button) in &align_buttons {
        let align = *align;
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let update_history_buttons = update_history_buttons.clone();
        let redraw_canvas = redraw_canvas.clone();
        button.connect_toggled(move |button| {
            if syncing.get() || !button.is_active() {
                return;
            }
            session.borrow_mut().mutate(|recipe| {
                selected.apply(recipe, |layer| {
                    layer.align = align;
                });
            });
            update_history_buttons();
            redraw_canvas();
        });
    }

    {
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let update_history_buttons = update_history_buttons.clone();
        let redraw_canvas = redraw_canvas.clone();
        let has_layer: Rc<dyn Fn() -> bool> = {
            let selected = selected.clone();
            Rc::new(move || selected.get().is_some())
        };
        let changed: Rc<dyn Fn()> = {
            let update_history_buttons = update_history_buttons.clone();
            let redraw_canvas = redraw_canvas.clone();
            Rc::new(move || {
                update_history_buttons();
                redraw_canvas();
            })
        };
        super::continuous_edit::bind_scale(
            &opacity_row,
            session,
            super::continuous_edit::ScaleHooks {
                syncing,
                enabled: has_layer,
                snap: None,
                changed: changed.clone(),
                settled: changed,
                trace: false,
            },
            move |recipe, value| {
                selected.apply(recipe, |layer| {
                    layer.opacity = (value as f32).clamp(0.0, 1.0);
                });
            },
        );
    }

    for ((col, row), button) in &anchor_buttons {
        let (col, row) = (*col, *row);
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let update_history_buttons = update_history_buttons.clone();
        let redraw_canvas = redraw_canvas.clone();
        let photo_dimensions = photo_dimensions.clone();
        on_position_pick(button, move || {
            if syncing.get() {
                return;
            }
            let Some(index) = selected.get() else {
                return;
            };
            let dims = photo_dimensions.get();
            session.borrow_mut().mutate(move |recipe| {
                let Some(layer) = recipe.text_layers.get_mut(index) else {
                    return;
                };
                place_text_grid(layer, dims, col, row, 0.0, 0.0);
            });
            update_history_buttons();
            redraw_canvas();
        });
    }

    // ↔ centres the text left to right at its current height.
    {
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let update_history_buttons = update_history_buttons.clone();
        let sync = sync.clone();
        centre_across.connect_clicked(move |_| {
            if syncing.get() {
                return;
            }
            let Some(index) = selected.get() else {
                return;
            };
            session.borrow_mut().mutate(move |recipe| {
                if let Some(layer) = recipe.text_layers.get_mut(index) {
                    centre_text_horizontally(layer);
                }
            });
            update_history_buttons();
            sync();
        });
    }

    for (spin, horizontal) in [(offset_x.clone(), true), (offset_y.clone(), false)] {
        let session = session.clone();
        let selected = selected.clone();
        let syncing = syncing.clone();
        let update_history_buttons = update_history_buttons.clone();
        let redraw_canvas = redraw_canvas.clone();
        let photo_dimensions = photo_dimensions.clone();
        let offset_x = offset_x.clone();
        let offset_y = offset_y.clone();
        spin.connect_value_changed(move |spin| {
            if syncing.get() {
                return;
            }
            let Some(index) = selected.get() else { return };
            let dims = photo_dimensions.get();
            let x_offset = if horizontal {
                spin.value()
            } else {
                offset_x.value()
            };
            let y_offset = if horizontal {
                offset_y.value()
            } else {
                spin.value()
            };
            session.borrow_mut().mutate(move |recipe| {
                if let Some(layer) = recipe.text_layers.get_mut(index) {
                    let (col, row, _, _) = text_grid_position(layer, dims.0, dims.1);
                    place_text_grid(layer, dims, col, row, x_offset, y_offset);
                }
            });
            update_history_buttons();
            redraw_canvas();
        });
    }

    for (button, fit_screen_mode) in [(&fit_width, false), (&fit_screen, true)] {
        let session = session.clone();
        let selected = selected.clone();
        let dimensions = photo_dimensions.clone();
        let update_history_buttons = update_history_buttons.clone();
        let sync = sync.clone();
        button.connect_clicked(move |_| {
            let Some(index) = selected.get() else { return };
            let (photo_w, photo_h) = dimensions.get();
            if photo_w <= 0 || photo_h <= 0 {
                return;
            }
            session.borrow_mut().mutate(move |recipe| {
                let Some(layer) = recipe.text_layers.get_mut(index) else {
                    return;
                };
                let Some(metrics) = super::text_render::measure_text_px(layer, photo_h as f64)
                else {
                    return;
                };
                if metrics.width <= 0 || metrics.height <= 0 {
                    return;
                }
                let scale_x = photo_w as f64 / metrics.width as f64;
                let scale_y = photo_h as f64 / metrics.height as f64;
                let scale = if fit_screen_mode {
                    scale_x.min(scale_y)
                } else {
                    scale_x
                };
                layer.size = (f64::from(layer.size) * scale).clamp(
                    f64::from(TextLayerSpec::MIN_SIZE),
                    f64::from(TextLayerSpec::MAX_SIZE),
                ) as f32;
            });
            update_history_buttons();
            sync();
        });
    }

    {
        let session = session.clone();
        let selected = selected.clone();
        let update_history_buttons = update_history_buttons.clone();
        let sync = sync.clone();
        reset_placement.connect_clicked(move |_| {
            let Some(index) = selected.get() else {
                return;
            };
            session.borrow_mut().mutate(move |recipe| {
                if let Some(layer) = recipe.text_layers.get_mut(index) {
                    layer.anchor = super::model::OverlayAnchor::Center;
                    layer.x = 0.5;
                    layer.y = 0.5;
                }
            });
            update_history_buttons();
            sync();
        });
    }

    sync();
    sync
}

fn text_grid_position(layer: &TextLayerSpec, photo_w: i32, photo_h: i32) -> (u8, u8, f64, f64) {
    let (col, row) = layer.anchor.grid_position();
    let targets = [0.0, 0.5, 1.0];
    (
        col,
        row,
        f64::from(layer.x - targets[usize::from(col)]) * f64::from(photo_w.max(1)),
        f64::from(layer.y - targets[usize::from(row)]) * f64::from(photo_h.max(1)),
    )
}

fn place_text_grid(
    layer: &mut TextLayerSpec,
    dims: (i32, i32),
    col: u8,
    row: u8,
    x_offset: f64,
    y_offset: f64,
) {
    let col = col.min(2);
    let row = row.min(2);
    let targets = [0.0, 0.5, 1.0];
    layer.anchor = OverlayAnchor::from_grid(col, row);
    layer.x = targets[usize::from(col)] + (x_offset / f64::from(dims.0.max(1))) as f32;
    layer.y = targets[usize::from(row)] + (y_offset / f64::from(dims.1.max(1))) as f32;
}

/// Centres the text layer left to right and keeps its height on the photo.
fn centre_text_horizontally(layer: &mut TextLayerSpec) {
    let (_, row) = layer.anchor.grid_position();
    layer.anchor = OverlayAnchor::from_grid(1, row);
    layer.x = 0.5;
}

#[cfg(test)]
mod text_position_tests {
    use super::*;

    #[test]
    fn all_nine_position_cells_place_and_report_the_text_layer() {
        let dims = (2400, 1600);
        let targets = [0.0, 0.5, 1.0];
        for row in 0..3 {
            for col in 0..3 {
                let mut layer = TextLayerSpec::new_default();
                place_text_grid(&mut layer, dims, col, row, 0.0, 0.0);
                let rect = super::super::text_render::text_rect(
                    &layer,
                    f64::from(dims.0),
                    f64::from(dims.1),
                )
                .unwrap();
                let x = [rect.left, rect.left + rect.width * 0.5, rect.right()][col as usize];
                let y = [rect.top, rect.top + rect.height * 0.5, rect.bottom()][row as usize];
                assert!((x - targets[col as usize]).abs() < 0.001);
                assert!((y - targets[row as usize]).abs() < 0.001);
                assert_eq!(
                    (
                        text_grid_position(&layer, dims.0, dims.1).0,
                        text_grid_position(&layer, dims.0, dims.1).1
                    ),
                    (col, row)
                );
            }
        }
    }

    #[test]
    fn text_anchors_persist_when_pasted_to_portrait() {
        for row in 0..3 {
            for col in 0..3 {
                let mut source = TextLayerSpec::new_default();
                place_text_grid(&mut source, (6000, 4000), col, row, 0.0, 0.0);
                let recipe = EditRecipe {
                    text_layers: vec![source],
                    ..Default::default()
                };
                let pasted = EditRecipe::decode(&recipe.encode());
                let layer = &pasted.text_layers[0];
                assert_eq!(layer.anchor, OverlayAnchor::from_grid(col, row));
                let rect = super::super::text_render::text_rect(layer, 4000.0, 6000.0).unwrap();
                let (ax, ay) = layer.anchor.factors();
                let targets = [0.0, 0.5, 1.0];
                assert!((rect.left + rect.width * ax - targets[col as usize]).abs() < 1e-5);
                assert!((rect.top + rect.height * ay - targets[row as usize]).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn centring_horizontally_keeps_the_dragged_height() {
        let dims = (2400, 1600);
        let mut layer = TextLayerSpec::new_default();
        place_text_grid(&mut layer, dims, 2, 0, -140.0, 90.0);
        let before = super::super::text_render::text_rect(&layer, 2400.0, 1600.0).unwrap();
        centre_text_horizontally(&mut layer);
        let after = super::super::text_render::text_rect(&layer, 2400.0, 1600.0).unwrap();
        assert!((after.left + after.width * 0.5 - 0.5).abs() < 1e-5);
        assert!((after.top - before.top).abs() < 1e-5);
    }

    #[test]
    fn offsets_are_photo_relative_and_survive_position_sync() {
        let dims = (2400, 1600);
        let mut layer = TextLayerSpec::new_default();
        place_text_grid(&mut layer, dims, 2, 0, 120.0, -50.0);
        let (col, row, x, y) = text_grid_position(&layer, dims.0, dims.1);
        assert_eq!((col, row), (2, 0));
        assert!((x - 120.0).abs() < 1.0);
        assert!((y + 50.0).abs() < 1.0);
    }
}
