// Draw / annotation panel and interactive image-space canvas.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DrawTool {
    Select,
    Pen,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Triangle,
    Hexagon,
    Highlighter,
    Eraser,
}

#[derive(Clone, Default)]
struct DrawGesture {
    start: (f32, f32),
    current: (f32, f32),
    points: Vec<(f32, f32)>,
    before: Vec<(usize, super::model::DrawAnnotation)>,
    selected: Option<usize>,
    resizing: bool,
    selecting_box: bool,
    additive_selection: bool,
    /// The press selected a text or overlay layer and opened its tab; the
    /// rest of this drag must not draw, move or erase anything.
    handed_off: bool,
}

/// Data key holding the SVG resource a Draw tool icon shows (None for the
/// symbolic icon).
const DRAW_ICON_RESOURCE: &str = "pic-draw-icon-resource";

/// Show a full-colour Draw tool SVG crisp at the icon's scale: rasterised at
/// 24 px times the scale factor (48 px on a 4K screen at 200 %), where
/// `Image::set_resource` would stretch a 24 px bitmap.
fn show_draw_icon_resource(icon: &gtk::Image, resource: &str) {
    let size = 24 * icon.scale_factor().max(1);
    match gtk::gdk_pixbuf::Pixbuf::from_resource_at_scale(resource, size, size, true) {
        #[allow(deprecated)]
        Ok(pixbuf) => icon.set_paintable(Some(&gtk::gdk::Texture::for_pixbuf(&pixbuf))),
        Err(_) => icon.set_resource(Some(resource)),
    }
    unsafe { icon.set_data(DRAW_ICON_RESOURCE, resource.to_owned()) };
}

/// The SVG resource a Draw tool icon shows, if it shows one.
#[cfg(test)]
fn draw_icon_resource(icon: &gtk::Image) -> Option<String> {
    unsafe { icon.data::<String>(DRAW_ICON_RESOURCE).map(|value| value.as_ref().clone()) }
}

fn draw_tool_button(icon_name: &str, label: &str) -> gtk::ToggleButton {
    let icon = gtk::Image::new();
    icon.set_pixel_size(24);
    icon.add_css_class("draw-tool-icon");
    let button = editor_tool_button(&icon, label);
    let resource_base = icon_name.trim_end_matches("-symbolic").to_owned();
    let symbolic_name = icon_name.to_owned();
    let style_manager = adw::StyleManager::default();
    let update_icon: Rc<dyn Fn()> = {
        let button = button.downgrade();
        let icon = icon.downgrade();
        let style_manager = style_manager.clone();
        Rc::new(move || {
            let (Some(button), Some(icon)) = (button.upgrade(), icon.upgrade()) else {
                return;
            };
            // A theme that defines `pic_draw_tool_icon` (Terminal) gets the
            // symbolic outlines, which CSS recolours like the other editor
            // tool icons; the theme colours `image.draw-tool-icon`.
            #[allow(deprecated)]
            if button
                .style_context()
                .lookup_color("pic_draw_tool_icon")
                .is_some()
            {
                icon.set_icon_name(Some(&symbolic_name));
                unsafe { icon.steal_data::<String>(DRAW_ICON_RESOURCE) };
                return;
            }
            // The original SVGs keep their outlined strokes. Choose by the
            // selected surface: Teal has white text on a pale translucent
            // selection, while PIC Default uses an opaque dark selection.
            #[allow(deprecated)]
            let selected_background_is_dark = button.is_active()
                && button
                    .style_context()
                    .lookup_color("editor_selected_bg")
                    .is_some_and(|selected| {
                        let panel = button
                            .style_context()
                            .lookup_color("window_bg_color")
                            .unwrap_or_else(|| gtk::gdk::RGBA::new(1.0, 1.0, 1.0, 1.0));
                        let alpha = selected.alpha();
                        let red = selected.red() * alpha + panel.red() * (1.0 - alpha);
                        let green = selected.green() * alpha + panel.green() * (1.0 - alpha);
                        let blue = selected.blue() * alpha + panel.blue() * (1.0 - alpha);
                        0.2126 * red + 0.7152 * green + 0.0722 * blue < 0.5
                    });
            let variant = if style_manager.is_dark() || selected_background_is_dark {
                "dark"
            } else {
                "light"
            };
            show_draw_icon_resource(&icon, &format!("/picrs/icons/{resource_base}-{variant}.svg"));
        })
    };
    button.connect_map({
        let update_icon = update_icon.clone();
        move |_| update_icon()
    });
    button.connect_toggled({
        let update_icon = update_icon.clone();
        move |_| update_icon()
    });
    // Moving to a screen of another scale (4K at 200 %) renders it again.
    icon.connect_scale_factor_notify({
        let update_icon = update_icon.clone();
        move |_| update_icon()
    });
    {
        // A theme switch while the Draw panel is open swaps the icon set.
        let button = button.downgrade();
        let update_icon = update_icon.clone();
        crate::window::theme::on_theme_applied(move || {
            if button.upgrade().is_none() {
                return false;
            }
            update_icon();
            true
        });
    }
    style_manager.connect_dark_notify(move |_| update_icon());
    button
}

#[allow(clippy::too_many_arguments)]
fn build_draw_panel(
    parent: &gtk::Box,
    layer: &gtk::DrawingArea,
    session: Rc<RefCell<EditSession>>,
    preview_dimensions: Rc<Cell<(i32, i32)>>,
    canvas_zoom: Rc<Cell<f64>>,
    native_one_to_one: Rc<Cell<bool>>,
    picture_scroll: gtk::ScrolledWindow,
    draw_toggle: gtk::ToggleButton,
    update_history_buttons: Rc<dyn Fn()>,
    queue_preview: Rc<dyn Fn()>,
    select_other_layer: Rc<dyn Fn((f32, f32)) -> bool>,
) -> (Rc<dyn Fn()>, Rc<dyn Fn(usize)>, Rc<dyn Fn()>, Rc<dyn Fn(LayerKey)>) {
    use super::model::DrawAnnotation;
    let tools = Rc::new(Cell::new(DrawTool::Pen));
    let selected = Rc::new(Cell::new(None::<usize>));
    let selected_many = Rc::new(RefCell::new(Vec::<usize>::new()));
    let gesture = Rc::new(RefCell::new(DrawGesture::default()));
    let pen_cursor_position = Rc::new(Cell::new(None::<(f64, f64)>));
    let select = draw_tool_button("draw-select-symbolic", "Select");
    select.set_active(false);
    let pen = draw_tool_button("draw-pen-symbolic", "Pen");
    pen.set_active(true);
    let line = draw_tool_button("draw-line-symbolic", "Line");
    let arrow = draw_tool_button("draw-arrow-symbolic", "Arrow");
    let rect = draw_tool_button("draw-rectangle-symbolic", "Rectangle");
    let ellipse = draw_tool_button("draw-ellipse-symbolic", "Ellipse");
    let triangle = draw_tool_button("draw-triangle-symbolic", "Triangle");
    let hexagon = draw_tool_button("draw-hexagon-symbolic", "Hexagon");
    let highlighter = draw_tool_button("draw-highlighter-symbolic", "Highlighter");
    let eraser = draw_tool_button("draw-eraser-symbolic", "Eraser");
    for button in [
        &pen,
        &line,
        &arrow,
        &rect,
        &ellipse,
        &triangle,
        &hexagon,
        &highlighter,
        &eraser,
    ] {
        button.set_group(Some(&select));
    }
    let tool_grid = editor_button_group(
        5,
        &[
            &select,
            &pen,
            &line,
            &arrow,
            &highlighter,
            &rect,
            &ellipse,
            &triangle,
            &hexagon,
            &eraser,
        ],
    );
    editor_section_heading(parent, "DRAWING TOOLS");
    parent.append(&tool_grid);
    let arrow_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let arrow_start = gtk::CheckButton::with_label("Start head");
    let arrow_end = gtk::CheckButton::with_label("End head");
    arrow_start.set_tooltip_text(Some("Start arrowhead"));
    arrow_end.set_tooltip_text(Some("End arrowhead"));
    arrow_end.set_active(true);
    arrow_row.append(&arrow_start);
    arrow_row.append(&arrow_end);
    arrow_row.set_visible(false);
    parent.append(&arrow_row);
    let arrowheads = Rc::new(Cell::new((false, true)));
    // Outline | Filled for closed shapes (rectangle, ellipse, triangle, hexagon).
    let outline_style = editor_tool_button(&gtk::Label::new(Some("Outline")), "Outline shapes");
    let filled_style = editor_tool_button(
        &gtk::Label::new(Some("Filled")),
        "Fill shapes",
    );
    filled_style.set_group(Some(&outline_style));
    outline_style.set_active(true);
    let fill_row = editor_button_group(2, &[&outline_style, &filled_style]);
    fill_row.set_visible(false);
    parent.append(&fill_row);
    let fill = Rc::new(Cell::new(false));
    {
        let heads = arrowheads.clone();
        arrow_start.connect_toggled(move |b| {
            let (_, end) = heads.get();
            heads.set((b.is_active(), end));
        });
    }
    {
        let heads = arrowheads.clone();
        arrow_end.connect_toggled(move |b| {
            let (start, _) = heads.get();
            heads.set((start, b.is_active()));
        });
    }

    editor_section_divider(parent);
    let colour_row = editor_section(parent, "COLOUR");
    let (colour_swatches, color_buttons, custom) = editor_colour_palette([
        0xffffffffu32,
        0x111111ff,
        0xf21f1fff,
        0xff7a00ff,
        0xffe60dff,
        0x1fb848ff,
        0x266bffff,
        0xad4de0ff,
    ]);
    colour_row.append(&colour_swatches);

    editor_section_divider(parent);
    let adjustment_columns = editor_control_columns(parent);
    // Equal fixed columns: a value label growing from "0%" to "50%" must not
    // shift the sliders.
    adjustment_columns.set_homogeneous(true);
    let (width, _width_value) = editor_slider_column(
        &adjustment_columns,
        "Thickness",
        (1.0, 36.0, 1.0),
        5.0,
        |n| format!("{n:.0}"),
    );
    {
        let layer = layer.clone();
        width.connect_value_changed(move |_| layer.queue_draw());
    }
    let (corners, _corners_value) =
        editor_slider_column(&adjustment_columns, "Corners", (0.0, 50.0, 1.0), 0.0, |n| {
            format!("{n:.0}%")
        });
    corners.set_tooltip_text(Some(
        "Round shape corners",
    ));
    corners.set_sensitive(false);
    {
        let layer = layer.clone();
        corners.connect_value_changed(move |_| layer.queue_draw());
    }
    let (opacity, _opacity_value) = editor_slider_column(
        &adjustment_columns,
        "Opacity",
        (5.0, 100.0, 5.0),
        100.0,
        |n| format!("{n:.0}%"),
    );
    // Drawings list: one row per annotation with its own trash button.
    editor_section_divider(parent);
    let drawings_section = editor_section(parent, "DRAWINGS");
    let drawing_list = gtk::ListBox::new();
    drawing_list.set_hexpand(true);
    drawing_list.set_selection_mode(gtk::SelectionMode::Single);
    drawing_list.add_css_class("overlay-list");
    let empty = gtk::Label::new(Some("No drawings yet"));
    empty.add_css_class("dim-label");
    empty.set_margin_top(8);
    empty.set_margin_bottom(8);
    drawing_list.set_placeholder(Some(&empty));
    drawings_section.append(&drawing_list);

    let style_sync = Rc::new(Cell::new(false));
    for (b, tool) in [
        (&select, DrawTool::Select),
        (&pen, DrawTool::Pen),
        (&line, DrawTool::Line),
        (&arrow, DrawTool::Arrow),
        (&rect, DrawTool::Rectangle),
        (&ellipse, DrawTool::Ellipse),
        (&triangle, DrawTool::Triangle),
        (&hexagon, DrawTool::Hexagon),
        (&highlighter, DrawTool::Highlighter),
        (&eraser, DrawTool::Eraser),
    ] {
        let tools = tools.clone();
        let layer = layer.clone();
        let arrow_row = arrow_row.clone();
        let fill_row = fill_row.clone();
        let fill = fill.clone();
        let width = width.clone();
        let corners = corners.clone();
        let opacity = opacity.clone();
        let style_sync = style_sync.clone();
        b.connect_toggled(move |button| {
            if button.is_active() {
                tools.set(tool);
                // A new tool starts at full opacity; the guard keeps this
                // from changing a selected drawing.
                style_sync.set(true);
                opacity.set_value(100.0);
                style_sync.set(false);
                arrow_row.set_visible(tool == DrawTool::Arrow);
                let shape = tool_kind(tool).is_closed_shape();
                fill_row.set_visible(tool == DrawTool::Select || (is_drawing_tool(tool) && shape));
                width.set_sensitive(!(fill.get() && is_drawing_tool(tool) && shape));
                corners.set_sensitive(tool == DrawTool::Select || tool_kind(tool).has_corners());
                layer.set_cursor(cursor_for_tool(tool, fill.get()).as_ref());
                layer.queue_draw();
            }
        });
    }
    let color = Rc::new(Cell::new(0xf21f1fffu32));
    // The active colour's swatch carries the selection ring.
    let mark_colour: Rc<dyn Fn(u32)> = {
        let swatches = color_buttons.clone();
        let custom = custom.clone();
        Rc::new(move |rgba| mark_selected_swatch(&swatches, &custom, |preset| *preset == rgba))
    };
    mark_colour(color.get());
    let apply_selected_color = Rc::new({
        let session = session.clone();
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let update = update_history_buttons.clone();
        let layer = layer.clone();
        move |rgba: u32| {
            let indices = selected_many.borrow().clone();
            if !indices.is_empty() {
                session.borrow_mut().mutate(|r| {
                    for i in &indices {
                        if let Some(item) = r.drawings.get_mut(*i) {
                            item.color = rgba;
                        }
                    }
                });
                update();
                layer.queue_draw();
            } else if let Some(i) = selected.get() {
                session.borrow_mut().mutate(|r| {
                    if let Some(item) = r.drawings.get_mut(i) {
                        item.color = rgba;
                    }
                });
                update();
                layer.queue_draw();
            }
        }
    });
    for (button, rgba) in color_buttons {
        let color = color.clone();
        let apply_selected_color = apply_selected_color.clone();
        let mark_colour = mark_colour.clone();
        button.connect_clicked(move |_| {
            color.set(rgba);
            mark_colour(rgba);
            apply_selected_color(rgba);
        });
    }
    {
        let colour_row = colour_row.clone();
        let color = color.clone();
        let apply_selected_color = apply_selected_color.clone();
        let mark_colour = mark_colour.clone();
        let chooser = gtk::ColorDialog::new();
        custom.connect_clicked(move |_| {
            let current = color.get();
            let initial = gtk::gdk::RGBA::new(
                ((current >> 24) & 255) as f32 / 255.,
                ((current >> 16) & 255) as f32 / 255.,
                ((current >> 8) & 255) as f32 / 255.,
                (current & 255) as f32 / 255.,
            );
            let dialog = chooser.clone();
            let color = color.clone();
            let apply_selected_color = apply_selected_color.clone();
            let mark_colour = mark_colour.clone();
            let parent_window = colour_row
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok());
            dialog.choose_rgba(
                parent_window.as_ref(),
                Some(&initial),
                None::<&gtk::gio::Cancellable>,
                move |result| {
                    if let Ok(picked) = result {
                        let q = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
                        let rgba = (q(picked.red()) << 24)
                            | (q(picked.green()) << 16)
                            | (q(picked.blue()) << 8)
                            | q(picked.alpha());
                        color.set(rgba);
                        mark_colour(rgba);
                        apply_selected_color(rgba);
                    }
                },
            );
        });
    }
    {
        let session = session.clone();
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let width = width.clone();
        let style_sync = style_sync.clone();
        let update = update_history_buttons.clone();
        let layer = layer.clone();
        let has_target: Rc<dyn Fn() -> bool> = {
            let selected = selected.clone();
            let selected_many = selected_many.clone();
            Rc::new(move || !selected_many.borrow().is_empty() || selected.get().is_some())
        };
        let changed: Rc<dyn Fn()> = Rc::new(move || {
            update();
            layer.queue_draw();
        });
        // A drag is one undo step, like every other editor slider.
        super::continuous_edit::bind_scale(
            &width,
            session,
            super::continuous_edit::ScaleHooks {
                syncing: style_sync,
                enabled: has_target,
                snap: None,
                changed: changed.clone(),
                settled: changed,
                trace: false,
            },
            move |r, value| {
                let value = (value as f32 / 1000.).clamp(0.001, 0.04);
                let indices = selected_many.borrow().clone();
                for i in &indices {
                    if let Some(item) = r.drawings.get_mut(*i) {
                        item.width = value;
                    }
                }
                if indices.is_empty() {
                    if let Some(item) = selected.get().and_then(|i| r.drawings.get_mut(i)) {
                        item.width = value;
                    }
                }
            },
        );
    }
    {
        let session = session.clone();
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let style_sync = style_sync.clone();
        let update = update_history_buttons.clone();
        let layer = layer.clone();
        let has_target: Rc<dyn Fn() -> bool> = {
            let selected = selected.clone();
            let selected_many = selected_many.clone();
            Rc::new(move || !selected_many.borrow().is_empty() || selected.get().is_some())
        };
        let changed: Rc<dyn Fn()> = Rc::new(move || {
            update();
            layer.queue_draw();
        });
        // A drag is one undo step, like every other editor slider.
        super::continuous_edit::bind_scale(
            &corners,
            session,
            super::continuous_edit::ScaleHooks {
                syncing: style_sync,
                enabled: has_target,
                snap: None,
                changed: changed.clone(),
                settled: changed,
                trace: false,
            },
            move |r, value| {
                let value = (value / 100.) as f32;
                let mut indices = selected_many.borrow().clone();
                if indices.is_empty() {
                    indices.extend(selected.get());
                }
                for i in &indices {
                    if let Some(item) = r.drawings.get_mut(*i) {
                        if item.kind.has_corners() {
                            item.corner = value;
                        }
                    }
                }
            },
        );
    }
    {
        let session = session.clone();
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let opacity = opacity.clone();
        let style_sync = style_sync.clone();
        let update = update_history_buttons.clone();
        let layer = layer.clone();
        let has_target: Rc<dyn Fn() -> bool> = {
            let selected = selected.clone();
            let selected_many = selected_many.clone();
            Rc::new(move || !selected_many.borrow().is_empty() || selected.get().is_some())
        };
        let changed: Rc<dyn Fn()> = Rc::new(move || {
            update();
            layer.queue_draw();
        });
        // A drag is one undo step, like every other editor slider.
        super::continuous_edit::bind_scale(
            &opacity,
            session,
            super::continuous_edit::ScaleHooks {
                syncing: style_sync,
                enabled: has_target,
                snap: None,
                changed: changed.clone(),
                settled: changed,
                trace: false,
            },
            move |r, value| {
                let value = (value / 100.) as f32;
                let indices = selected_many.borrow().clone();
                for i in &indices {
                    if let Some(item) = r.drawings.get_mut(*i) {
                        item.opacity = value;
                    }
                }
                if indices.is_empty() {
                    if let Some(item) = selected.get().and_then(|i| r.drawings.get_mut(i)) {
                        item.opacity = value;
                    }
                }
            },
        );
    }

    {
        let fill = fill.clone();
        let tools = tools.clone();
        let width = width.clone();
        let session = session.clone();
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let style_sync = style_sync.clone();
        let update = update_history_buttons.clone();
        let layer = layer.clone();
        filled_style.connect_toggled(move |button| {
            let filled = button.is_active();
            fill.set(filled);
            let tool = tools.get();
            width.set_sensitive(
                !(filled && is_drawing_tool(tool) && tool_kind(tool).is_closed_shape()),
            );
            // The pointer shows a solid or an outlined shape at once.
            if is_drawing_tool(tool) {
                layer.set_cursor(cursor_for_tool(tool, filled).as_ref());
            }
            if style_sync.get() {
                return;
            }
            let mut indices = selected_many.borrow().clone();
            if indices.is_empty() {
                indices.extend(selected.get());
            }
            let changes =
                {
                    let recipe = session.borrow();
                    indices.iter().any(|i| {
                        recipe.recipe.drawings.get(*i).is_some_and(|item| {
                            item.kind.is_closed_shape() && item.filled != filled
                        })
                    })
                };
            if changes {
                session.borrow_mut().mutate(|r| {
                    for i in &indices {
                        if let Some(item) = r.drawings.get_mut(*i) {
                            if item.kind.is_closed_shape() {
                                item.filled = filled;
                            }
                        }
                    }
                });
                update();
                layer.queue_draw();
            }
        });
    }

    let display = {
        let preview_dimensions = preview_dimensions.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let scroll = picture_scroll.clone();
        move |w: f64, h: f64| {
            let (pw, ph) = preview_dimensions.get();
            let (cw, ch) = if native_one_to_one.get() {
                let (width, height) = native_canvas_size(&scroll, (pw, ph));
                (width as f64, height as f64)
            } else if canvas_zoom.get() > 0.0 {
                canvas_size_for_zoom(&scroll, (pw, ph), canvas_zoom.get())
            } else {
                (0., 0.)
            };
            overlay_display_rect(
                w,
                h,
                pw as f64,
                ph as f64,
                canvas_zoom.get(),
                native_one_to_one.get(),
                cw,
                ch,
                scroll.hadjustment().value(),
                scroll.vadjustment().value(),
            )
        }
    };
    scroll_photo_on_wheel(layer, &picture_scroll);
    {
        let layer = layer.clone();
        picture_scroll
            .hadjustment()
            .connect_value_changed(move |_| layer.queue_draw());
    }
    {
        let layer = layer.clone();
        picture_scroll
            .vadjustment()
            .connect_value_changed(move |_| layer.queue_draw());
    }
    {
        let session = session.clone();
        let gesture = gesture.clone();
        let selected = selected.clone();
        let width = width.clone();
        let opacity = opacity.clone();
        let color = color.clone();
        let tools = tools.clone();
        let preview_dimensions = preview_dimensions.clone();
        let layer = layer.clone();
        let selected_many = selected_many.clone();
        let arrowheads = arrowheads.clone();
        let fill = fill.clone();
        let display = display.clone();
        let pen_cursor_position = pen_cursor_position.clone();
        let corners = corners.clone();
        layer.set_draw_func(move |widget, cr, w, h| {
            let d = display(w as f64, h as f64);
            let (pw, ph) = preview_dimensions.get();
            let recipe = session.borrow();
            for (i, item) in recipe.recipe.drawings.iter().enumerate() {
                draw_annotation_on_canvas(cr, item, d, pw, ph);
                if selected_many.borrow().contains(&i) || selected.get() == Some(i) {
                    draw_selection_box(
                        cr,
                        item,
                        d,
                        pw,
                        ph,
                        selected_many.borrow().len() == 1 && selected.get() == Some(i),
                    );
                }
            }
            let state = gesture.borrow();
            if state.selecting_box {
                draw_marquee(cr, d, state.start, state.current);
            } else if should_preview_gesture(tools.get(), &state) {
                let (start_head, end_head) = arrowheads.get();
                let preview = DrawAnnotation {
                    kind: tool_kind(tools.get()),
                    points: if matches!(tools.get(), DrawTool::Pen | DrawTool::Highlighter) {
                        state.points.clone()
                    } else {
                        vec![state.start, state.current]
                    },
                    color: color.get(),
                    width: (width.value() as f32 / 1000.).clamp(0.001, 0.04),
                    opacity: if tools.get() == DrawTool::Highlighter {
                        (opacity.value() / 100.).min(0.35) as f32
                    } else {
                        (opacity.value() / 100.) as f32
                    },
                    arrow_start: start_head,
                    arrow_end: end_head,
                    filled: fill.get() && tool_kind(tools.get()).is_closed_shape(),
                    corner: if tool_kind(tools.get()).has_corners() {
                        (corners.value() / 100.) as f32
                    } else {
                        0.0
                    },
                };
                draw_annotation_on_canvas(cr, &preview, d, pw, ph);
            }
            if tools.get() == DrawTool::Pen {
                if let Some((cx, cy)) = pen_cursor_position.get() {
                    let (dx, dy, dw, dh) = d;
                    if cx >= dx && cx <= dx + dw && cy >= dy && cy <= dy + dh {
                        let pen_width = (width.value() as f64 / 1000.).clamp(0.001, 0.04);
                        let diameter = pen_width * pw.min(ph).max(1) as f64 * dw / pw.max(1) as f64;
                        draw_pen_cursor(cr, cx, cy, diameter);
                    }
                }
            }
            let _ = widget;
        });
    }
    {
        let position = pen_cursor_position.clone();
        let motion_layer = layer.clone();
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(move |_, x, y| {
            position.set(Some((x, y)));
            motion_layer.queue_draw();
        });
        let position = pen_cursor_position.clone();
        let leave_layer = layer.clone();
        motion.connect_leave(move |_| {
            position.set(None);
            leave_layer.queue_draw();
        });
        layer.add_controller(motion);
    }

    let update_history = update_history_buttons.clone();
    let layer_for_delete = layer.clone();
    let session_delete = session.clone();
    let selected_delete = selected.clone();
    let selected_many_delete = selected_many.clone();
    let delete_selected = Rc::new(move || {
        let mut indices = selected_many_delete.borrow().clone();
        if indices.is_empty() {
            indices.extend(selected_delete.take());
        }
        if !indices.is_empty() {
            indices.sort_unstable();
            indices.dedup();
            session_delete.borrow_mut().mutate(|r| {
                for i in indices.iter().rev() {
                    if *i < r.drawings.len() {
                        r.drawings.remove(*i);
                    }
                }
            });
            selected_delete.set(None);
            selected_many_delete.borrow_mut().clear();
            update_history();
            layer_for_delete.queue_draw();
        }
    });

    // Keep the drawings list in step with the recipe. Drawings change from
    // many places (drawing, eraser, undo/redo, reset), so the list compares
    // a small signature each frame while visible and rebuilds only on change.
    let list_rebuilding = Rc::new(Cell::new(false));
    {
        let session = session.clone();
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let update_history = update_history_buttons.clone();
        let layer = layer.clone();
        let list_rebuilding = list_rebuilding.clone();
        let last_signature =
            RefCell::new(None::<(Vec<(super::model::DrawKind, u32)>, Option<usize>)>);
        drawing_list.add_tick_callback(move |list, _| {
            let items = session
                .borrow()
                .recipe
                .drawings
                .iter()
                .map(|item| (item.kind, item.color))
                .collect::<Vec<_>>();
            let signature = (items, selected.get());
            if last_signature.borrow().as_ref() == Some(&signature) {
                return glib::ControlFlow::Continue;
            }
            list_rebuilding.set(true);
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            for (index, (kind, _colour)) in signature.0.iter().copied().enumerate() {
                let row = gtk::ListBoxRow::new();
                let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let label = gtk::Label::new(Some(draw_kind_label(kind)));
                label.set_xalign(0.0);
                label.set_hexpand(true);
                content.append(&label);
                let trash = gtk::Button::from_icon_name("user-trash-symbolic");
                trash.add_css_class("flat");
                trash.add_css_class("editor-row-delete");
                trash.set_valign(gtk::Align::Center);
                trash.set_tooltip_text(Some("Delete drawing"));
                {
                    let session = session.clone();
                    let selected = selected.clone();
                    let selected_many = selected_many.clone();
                    let update_history = update_history.clone();
                    let layer = layer.clone();
                    trash.connect_clicked(move |_| {
                        session.borrow_mut().mutate(|r| {
                            if index < r.drawings.len() {
                                r.drawings.remove(index);
                            }
                        });
                        selected.set(None);
                        selected_many.borrow_mut().clear();
                        update_history();
                        layer.queue_draw();
                    });
                }
                content.append(&trash);
                row.set_child(Some(&content));
                list.append(&row);
                if signature.1 == Some(index) {
                    list.select_row(Some(&row));
                }
            }
            list_rebuilding.set(false);
            last_signature.replace(Some(signature));
            glib::ControlFlow::Continue
        });
    }
    {
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let select = select.clone();
        let layer = layer.clone();
        drawing_list.connect_row_selected(move |_, row| {
            if list_rebuilding.get() {
                return;
            }
            let Some(row) = row else { return };
            let index = row.index() as usize;
            // Selecting a row selects that drawing on the photo, ready to move.
            select.set_active(true);
            selected.set(Some(index));
            *selected_many.borrow_mut() = vec![index];
            layer.queue_draw();
        });
    }

    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let gesture = gesture.clone();
        let tools = tools.clone();
        let session = session.clone();
        let selected = selected.clone();
        let layer = layer.clone();
        let display = display.clone();
        let preview_dimensions = preview_dimensions.clone();
        let style_sync = style_sync.clone();
        let width = width.clone();
        let opacity = opacity.clone();
        let color = color.clone();
        let mark_colour = mark_colour.clone();
        let selected_many = selected_many.clone();
        let select_other_layer = select_other_layer.clone();
        let corners = corners.clone();
        drag.connect_drag_begin(move |g, x, y| {
            let d = display(layer.width() as f64, layer.height() as f64);
            let (pw, ph) = preview_dimensions.get();
            let (nx, ny) = screen_to_normalized(d, x, y);
            let p = (nx as f32, ny as f32);
            let tool = tools.get();
            g.set_state(gtk::EventSequenceState::Claimed);
            layer.grab_focus();
            let mut state = DrawGesture {
                start: p,
                current: p,
                points: vec![p],
                additive_selection: g.current_event_state().intersects(
                    gtk::gdk::ModifierType::SHIFT_MASK | gtk::gdk::ModifierType::CONTROL_MASK,
                ),
                ..Default::default()
            };
            if tool == DrawTool::Select {
                let recipe = session.borrow();
                let hit = recipe
                    .recipe
                    .drawings
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, a)| annotation_hit(a, p, pw, ph))
                    .map(|(i, _)| i);
                drop(recipe);
                if let Some(i) = hit {
                    let mut indices = selected_many.borrow_mut();
                    if state.additive_selection {
                        if !indices.contains(&i) {
                            indices.push(i);
                        }
                    } else if !indices.contains(&i) {
                        indices.clear();
                        indices.push(i);
                    }
                    if indices.contains(&i) {
                        selected.set(Some(i));
                        state.selected = Some(i);
                        state.before = {
                            let recipe = session.borrow();
                            indices
                                .iter()
                                .filter_map(|index| {
                                    recipe
                                        .recipe
                                        .drawings
                                        .get(*index)
                                        .cloned()
                                        .map(|item| (*index, item))
                                })
                                .collect()
                        };
                    } else {
                        selected.set(indices.last().copied());
                    }
                    let only_one = indices.len() == 1;
                    drop(indices);
                    if state.selected.is_some() {
                        let item = session.borrow().recipe.drawings.get(i).cloned();
                        if let Some(item) = item {
                            style_sync.set(true);
                            width.set_value((item.width * 1000.).clamp(1., 36.) as f64);
                            opacity.set_value((item.opacity * 100.).clamp(5., 100.) as f64);
                            color.set(item.color);
                            mark_colour(item.color);
                            if item.kind.has_corners() {
                                corners.set_value((item.corner * 100.).clamp(0., 50.) as f64);
                            }
                            if item.kind.is_closed_shape() {
                                if item.filled {
                                    filled_style.set_active(true);
                                } else {
                                    outline_style.set_active(true);
                                }
                            }
                            style_sync.set(false);
                            let (mx, my) = item
                                .points
                                .iter()
                                .fold((0f32, 0f32), |(x, y), p| (x.max(p.0), y.max(p.1)));
                            state.resizing =
                                only_one && (p.0 - mx).abs() < 0.025 && (p.1 - my).abs() < 0.025;
                        }
                        session.borrow_mut().begin_action();
                    }
                } else {
                    // No drawing here: a text or overlay layer under the
                    // pointer opens its own tab, as clicks do from there.
                    let (dx, dy, dw, dh) = d;
                    let inside_photo = x >= dx && x <= dx + dw && y >= dy && y <= dy + dh;
                    if !state.additive_selection && inside_photo && select_other_layer(p) {
                        gesture.replace(DrawGesture {
                            handed_off: true,
                            ..Default::default()
                        });
                        layer.queue_draw();
                        return;
                    }
                    if !state.additive_selection {
                        selected_many.borrow_mut().clear();
                        selected.set(None);
                    }
                    state.selecting_box = true;
                }
            } else if tool == DrawTool::Eraser {
                selected.set(None);
                let old_selection = selected_many.borrow().clone();
                selected_many.borrow_mut().clear();
                let recipe = session.borrow();
                let hit = recipe
                    .recipe
                    .drawings
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, a)| annotation_hit(a, p, pw, ph))
                    .map(|(i, _)| i);
                drop(recipe);
                let erase_indices = if hit.is_some_and(|i| old_selection.contains(&i)) {
                    old_selection
                } else {
                    hit.into_iter().collect()
                };
                if !erase_indices.is_empty() {
                    let mut erase_indices = erase_indices;
                    erase_indices.sort_unstable();
                    erase_indices.dedup();
                    session.borrow_mut().begin_action();
                    session.borrow_mut().mutate_active(|r| {
                        for i in erase_indices.iter().rev() {
                            if *i < r.drawings.len() {
                                r.drawings.remove(*i);
                            }
                        }
                    });
                } else {
                    session.borrow_mut().begin_action();
                }
            }
            gesture.replace(state);
            layer.queue_draw();
        });
    }
    {
        let gesture = gesture.clone();
        let tools = tools.clone();
        let layer = layer.clone();
        let display = display.clone();
        let preview_dimensions = preview_dimensions.clone();
        let session = session.clone();
        drag.connect_drag_update(move |g, dx, dy| {
            if gesture.borrow().handed_off {
                return;
            }
            let d = display(layer.width() as f64, layer.height() as f64);
            let (pw, ph) = preview_dimensions.get();
            let (nx, ny) = screen_to_normalized(
                d,
                gesture.borrow().start.0 as f64 * d.2 + d.0 + dx,
                gesture.borrow().start.1 as f64 * d.3 + d.1 + dy,
            );
            let mut s = gesture.borrow_mut();
            s.current = (nx as f32, ny as f32);
            match tools.get() {
                DrawTool::Pen | DrawTool::Highlighter => {
                    let p = s.current;
                    if s.points
                        .last()
                        .is_none_or(|q| ((q.0 - p.0).powi(2) + (q.1 - p.1).powi(2)).sqrt() > 0.001)
                    {
                        s.points.push(p);
                    }
                }
                DrawTool::Select => {
                    if !s.selecting_box && !s.before.is_empty() {
                        // Shift or Ctrl keeps a resized shape's proportions.
                        let keep_aspect = g.current_event_state().intersects(
                            gtk::gdk::ModifierType::SHIFT_MASK
                                | gtk::gdk::ModifierType::CONTROL_MASK,
                        );
                        let ox = s.current.0 - s.start.0;
                        let oy = s.current.1 - s.start.1;
                        let mut recipe = session.borrow_mut();
                        for (i, before) in &s.before {
                            if let Some(item) = recipe.recipe.drawings.get_mut(*i) {
                                if s.resizing && Some(*i) == s.selected {
                                    let (minx, maxx, miny, maxy) = before.points.iter().fold(
                                        (1f32, 0f32, 1f32, 0f32),
                                        |(a, b, c, d), p| {
                                            (a.min(p.0), b.max(p.0), c.min(p.1), d.max(p.1))
                                        },
                                    );
                                    let (sx, sy) = resize_scale(
                                        (maxx - minx, maxy - miny),
                                        (ox, oy),
                                        keep_aspect,
                                    );
                                    item.points = before
                                        .points
                                        .iter()
                                        .map(|(x, y)| {
                                            (minx + (x - minx) * sx, miny + (y - miny) * sy)
                                        })
                                        .collect();
                                } else {
                                    item.points = before
                                        .points
                                        .iter()
                                        .map(|(x, y)| (x + ox, y + oy))
                                        .collect();
                                }
                            }
                        }
                    }
                }
                DrawTool::Eraser => {
                    let p = s.current;
                    let hit = session
                        .borrow()
                        .recipe
                        .drawings
                        .iter()
                        .enumerate()
                        .rev()
                        .find(|(_, a)| annotation_hit(a, p, pw, ph))
                        .map(|(i, _)| i);
                    if let Some(i) = hit {
                        session.borrow_mut().mutate_active(|r| {
                            if i < r.drawings.len() {
                                r.drawings.remove(i);
                            }
                        });
                    }
                }
                _ => (),
            }
            layer.queue_draw();
        });
    }
    {
        let gesture = gesture.clone();
        let tools = tools.clone();
        let session = session.clone();
        let layer = layer.clone();
        let update = update_history_buttons.clone();
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let width = width.clone();
        let opacity = opacity.clone();
        let color = color.clone();
        let arrowheads = arrowheads.clone();
        let fill = fill.clone();
        drag.connect_drag_end(move |_, _, _| {
            if gesture.borrow().handed_off {
                gesture.replace(DrawGesture::default());
                return;
            }
            let s = gesture.borrow().clone();
            let tool = tools.get();
            if is_drawing_tool(tool) {
                let points = if matches!(tool, DrawTool::Pen | DrawTool::Highlighter) {
                    s.points.clone()
                } else {
                    vec![s.start, s.current]
                };
                if points.len() > 1
                    && (s.start.0 - s.current.0).abs() + (s.start.1 - s.current.1).abs() > 0.001
                {
                    let width_norm = (width.value() as f32 / 1000.).clamp(0.001, 0.04);
                    let alpha = (opacity.value() / 100.) as f32;
                    let (arrow_start, arrow_end) = arrowheads.get();
                    let item = DrawAnnotation {
                        kind: tool_kind(tool),
                        points,
                        color: color.get(),
                        width: width_norm,
                        opacity: if tool == DrawTool::Highlighter {
                            alpha.min(0.35)
                        } else {
                            alpha
                        },
                        arrow_start: tool == DrawTool::Arrow && arrow_start,
                        arrow_end: tool == DrawTool::Arrow && arrow_end,
                        filled: fill.get() && tool_kind(tool).is_closed_shape(),
                        corner: if tool_kind(tool).has_corners() {
                            (corners.value() / 100.) as f32
                        } else {
                            0.0
                        },
                    };
                    session.borrow_mut().mutate(|r| r.drawings.push(item));
                    selected.set(Some(session.borrow().recipe.drawings.len() - 1));
                    selected_many.borrow_mut().clear();
                    selected_many
                        .borrow_mut()
                        .push(session.borrow().recipe.drawings.len() - 1);
                    update();
                }
            } else if tool == DrawTool::Select && s.selecting_box {
                let min = (s.start.0.min(s.current.0), s.start.1.min(s.current.1));
                let max = (s.start.0.max(s.current.0), s.start.1.max(s.current.1));
                let recipe = session.borrow();
                let found = recipe
                    .recipe
                    .drawings
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| annotation_intersects_rect(item, min, max))
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>();
                drop(recipe);
                let mut indices = selected_many.borrow_mut();
                if !s.additive_selection {
                    indices.clear();
                }
                for i in found {
                    if !indices.contains(&i) {
                        indices.push(i);
                    }
                }
                selected.set(indices.last().copied());
                update();
            } else if session.borrow().action_active() {
                session.borrow_mut().end_action();
                update();
            }
            gesture.replace(DrawGesture::default());
            layer.queue_draw();
        });
    }
    layer.add_controller(drag);
    {
        let select = select.clone();
        let right_click = gtk::GestureClick::new();
        right_click.set_button(3);
        right_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        right_click.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            select.set_active(true);
        });
        layer.add_controller(right_click);
    }
    {
        let gesture = gesture.clone();
        let session = session.clone();
        let update = update_history_buttons.clone();
        let layer = layer.clone();
        let key = gtk::EventControllerKey::new();
        let layer_for_key = layer.clone();
        let draw_toggle_for_key = draw_toggle.clone();
        let delete_selected = delete_selected.clone();
        key.connect_key_pressed(move |_, key, _, _| {
            if key == gtk::gdk::Key::BackSpace && draw_toggle_for_key.is_active() {
                delete_selected();
                glib::Propagation::Stop
            } else if key == gtk::gdk::Key::Escape {
                if session.borrow().action_active() {
                    session.borrow_mut().undo();
                    update();
                }
                gesture.replace(DrawGesture::default());
                layer_for_key.queue_draw();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        layer.add_controller(key);
    }
    // Ctrl+C / Ctrl+X / Ctrl+V / Delete from the editor's layer keys. A paste
    // adds the copies on top as one Undo step and leaves them selected, ready
    // to move.
    let layer_keys: Rc<dyn Fn(LayerKey)> = {
        let session = session.clone();
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let select = select.clone();
        let layer = layer.clone();
        let update = update_history_buttons.clone();
        let delete_selected = delete_selected.clone();
        Rc::new(move |action| {
            let copy = || {
                let mut indices = selected_many.borrow().clone();
                if indices.is_empty() {
                    indices.extend(selected.get());
                }
                indices.sort_unstable();
                indices.dedup();
                let recipe = session.borrow();
                let copied: Vec<_> = indices
                    .iter()
                    .filter_map(|&i| recipe.recipe.drawings.get(i).cloned())
                    .collect();
                if !copied.is_empty() {
                    LAYER_CLIPBOARD.with(|clipboard| clipboard.borrow_mut().drawings = copied);
                }
            };
            match action {
                LayerKey::Delete => delete_selected(),
                LayerKey::Copy => copy(),
                LayerKey::Cut => {
                    copy();
                    delete_selected();
                }
                LayerKey::Paste => {
                    let pasted = LAYER_CLIPBOARD.with(|clipboard| {
                        let mut clipboard = clipboard.borrow_mut();
                        for item in clipboard.drawings.iter_mut() {
                            for point in item.points.iter_mut() {
                                point.0 += LAYER_PASTE_OFFSET;
                                point.1 += LAYER_PASTE_OFFSET;
                            }
                        }
                        clipboard.drawings.clone()
                    });
                    if pasted.is_empty() {
                        return;
                    }
                    let first = session.borrow().recipe.drawings.len();
                    session.borrow_mut().mutate(|r| r.drawings.extend(pasted));
                    let last = session.borrow().recipe.drawings.len() - 1;
                    select.set_active(true);
                    *selected_many.borrow_mut() = (first..=last).collect();
                    selected.set(Some(last));
                    update();
                    layer.queue_draw();
                }
            }
        })
    };
    // Clicking a drawing from another tab (Text, Overlays) opens Draw with
    // that drawing selected, ready to move.
    let select_drawing: Rc<dyn Fn(usize)> = {
        let draw_toggle = draw_toggle.clone();
        let select = select.clone();
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let drawing_list = drawing_list.clone();
        let layer = layer.clone();
        Rc::new(move |index| {
            draw_toggle.set_active(true);
            select.set_active(true);
            selected.set(Some(index));
            *selected_many.borrow_mut() = vec![index];
            if let Some(row) = drawing_list.row_at_index(index as i32) {
                drawing_list.select_row(Some(&row));
            }
            layer.queue_draw();
        })
    };
    // The selection is a list of indices into `recipe.drawings`. Undo, Redo
    // and Reset replace the drawings underneath it, so after one of them an
    // index may name no drawing or a different one: drop the selection.
    let forget_selection: Rc<dyn Fn()> = {
        let selected = selected.clone();
        let selected_many = selected_many.clone();
        let drawing_list = drawing_list.clone();
        let layer = layer.clone();
        Rc::new(move || {
            selected.set(None);
            selected_many.borrow_mut().clear();
            drawing_list.unselect_all();
            layer.queue_draw();
        })
    };
    let _ = queue_preview;
    let layer_for_update = layer.clone();
    let pen_for_update = pen.clone();
    let tools_for_update = tools.clone();
    let was_active = Rc::new(Cell::new(draw_toggle.is_active()));
    let update: Rc<dyn Fn()> = Rc::new(move || {
        let active = draw_toggle.is_active();
        if active {
            was_active.set(true);
        } else if was_active.replace(false) {
            // Reopening Draw starts with the pen, ready to draw.
            tools_for_update.set(DrawTool::Pen);
            pen_for_update.set_active(true);
        }
        layer_for_update.set_visible(true);
        layer_for_update.set_can_target(active);
        if active {
            layer_for_update.set_cursor(cursor_for_tool(tools.get(), fill.get()).as_ref());
        } else {
            layer_for_update.set_cursor_from_name(None);
        }
        layer_for_update.queue_draw();
    });
    (update, select_drawing, forget_selection, layer_keys)
}

/// Scale factors for dragging a shape's bottom-right corner by `offset`
/// from its `size`. With `keep_aspect` both axes take the larger change, so
/// a square stays square (normalised axes scale by the same factor, so the
/// pixel proportions hold too).
fn resize_scale(size: (f32, f32), offset: (f32, f32), keep_aspect: bool) -> (f32, f32) {
    let (w, h) = (size.0.max(0.005), size.1.max(0.005));
    let sx = (size.0 + offset.0).max(0.005) / w;
    let sy = (size.1 + offset.1).max(0.005) / h;
    if !keep_aspect {
        return (sx, sy);
    }
    let s = if (sx - 1.0).abs() >= (sy - 1.0).abs() { sx } else { sy };
    let s = s.max(0.005 / w.min(h));
    (s, s)
}

fn draw_kind_label(kind: super::model::DrawKind) -> &'static str {
    use super::model::DrawKind;
    match kind {
        DrawKind::Pen => "Pen",
        DrawKind::Line => "Line",
        DrawKind::Arrow => "Arrow",
        DrawKind::Rectangle => "Rectangle",
        DrawKind::Ellipse => "Ellipse",
        DrawKind::Highlighter => "Highlighter",
        DrawKind::Triangle => "Triangle",
        DrawKind::Hexagon => "Hexagon",
    }
}

fn tool_kind(tool: DrawTool) -> super::model::DrawKind {
    use super::model::DrawKind::*;
    match tool {
        DrawTool::Pen => Pen,
        DrawTool::Line => Line,
        DrawTool::Arrow => Arrow,
        DrawTool::Rectangle => Rectangle,
        DrawTool::Ellipse => Ellipse,
        DrawTool::Triangle => Triangle,
        DrawTool::Hexagon => Hexagon,
        DrawTool::Highlighter => Highlighter,
        _ => Pen,
    }
}

fn cursor_for_tool(tool: DrawTool, fill: bool) -> Option<gtk::gdk::Cursor> {
    let icon = match tool {
        DrawTool::Select => return gtk::gdk::Cursor::from_name("default", None),
        DrawTool::Pen => "draw-pen",
        DrawTool::Line => "draw-line",
        DrawTool::Arrow => "draw-arrow",
        DrawTool::Rectangle => "draw-rectangle",
        DrawTool::Ellipse => "draw-ellipse",
        DrawTool::Triangle => "draw-triangle",
        DrawTool::Hexagon => "draw-hexagon",
        DrawTool::Highlighter => "draw-highlighter",
        DrawTool::Eraser => "draw-eraser",
    };
    let filled = fill && tool_kind(tool).is_closed_shape();
    super::draw_pointer::cursor(super::draw_pointer::Pointer { icon, filled }, "crosshair")
}

fn is_drawing_tool(tool: DrawTool) -> bool {
    matches!(
        tool,
        DrawTool::Pen
            | DrawTool::Line
            | DrawTool::Arrow
            | DrawTool::Rectangle
            | DrawTool::Ellipse
            | DrawTool::Triangle
            | DrawTool::Hexagon
            | DrawTool::Highlighter
    )
}

fn should_preview_gesture(tool: DrawTool, gesture: &DrawGesture) -> bool {
    is_drawing_tool(tool)
        && (gesture.points.len() > 1 || gesture.current != gesture.start)
        && !gesture.selecting_box
}

fn draw_pen_cursor(cr: &gtk::cairo::Context, x: f64, y: f64, diameter: f64) {
    let radius = (diameter / 2.).max(0.75);
    cr.save().ok();
    cr.set_antialias(gtk::cairo::Antialias::Best);
    cr.arc(x, y, radius, 0., std::f64::consts::TAU);
    cr.set_source_rgba(1., 1., 1., 0.95);
    cr.set_line_width(3.);
    let _ = cr.stroke_preserve();
    cr.set_source_rgba(0., 0., 0., 0.95);
    cr.set_line_width(1.);
    let _ = cr.stroke();
    cr.restore().ok();
}

fn draw_marquee(
    cr: &gtk::cairo::Context,
    d: (f64, f64, f64, f64),
    start: (f32, f32),
    end: (f32, f32),
) {
    let (x, y, w, h) = d;
    let left = x + start.0.min(end.0) as f64 * w;
    let top = y + start.1.min(end.1) as f64 * h;
    let width = (end.0 - start.0).abs() as f64 * w;
    let height = (end.1 - start.1).abs() as f64 * h;
    cr.save().ok();
    cr.set_source_rgba(0.2, 0.55, 1., 0.12);
    cr.rectangle(left, top, width, height);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(0.2, 0.55, 1., 0.95);
    cr.set_line_width(1.);
    cr.set_dash(&[4., 3.], 0.);
    let _ = cr.stroke();
    cr.restore().ok();
}

fn annotation_intersects_rect(
    item: &super::model::DrawAnnotation,
    min: (f32, f32),
    max: (f32, f32),
) -> bool {
    if item.points.len() < 2 {
        return false;
    }
    let (minx, maxx, miny, maxy) = item
        .points
        .iter()
        .fold((1f32, 0f32, 1f32, 0f32), |(a, b, c, d), p| {
            (a.min(p.0), b.max(p.0), c.min(p.1), d.max(p.1))
        });
    minx <= max.0 && maxx >= min.0 && miny <= max.1 && maxy >= min.1
}

#[cfg(test)]
mod draw_ui_tests {
    use super::*;

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn draw_tool_keeps_outline_icons_with_contrast_on_light_and_dark_selections() {
        adw::init().unwrap();
        crate::register_bundled_icons();
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceLight);
        let display = gtk::gdk::Display::default().unwrap();
        gtk::IconTheme::for_display(&display).add_resource_path("/picrs/icons");
        for (theme, priority, selected_variant) in [
            (
                include_str!("../../themes/standard/theme.css"),
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
                "light",
            ),
            (
                include_str!("../../themes/teal/theme.css"),
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
                "light",
            ),
            (
                include_str!("../../themes/PIC-Default/theme.css"),
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
                "dark",
            ),
        ] {
            let mut providers = Vec::new();
            for (css, priority) in [
                (crate::css::BASE, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION),
                (
                    crate::css::EDIT_MODE,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
                ),
                (theme, priority),
            ] {
                let provider = gtk::CssProvider::new();
                provider.load_from_string(css);
                gtk::style_context_add_provider_for_display(&display, &provider, priority);
                providers.push(provider);
            }
            let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
            panel.add_css_class("pic-editor-panel");
            let group = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            group.add_css_class("editor-tool-group");
            panel.append(&group);
            let pen = draw_tool_button("draw-pen-symbolic", "Pen");
            let image = pen.child().unwrap().downcast::<gtk::Image>().unwrap();
            assert_eq!(image.pixel_size(), 24);
            pen.set_active(true);
            group.append(&pen);
            let window = gtk::Window::new();
            window.set_child(Some(&panel));
            window.present();
            let context = gtk::glib::MainContext::default();
            while context.pending() {
                context.iteration(false);
            }
            assert_eq!(image.width(), 24);
            assert!(image.height() >= 24);
            assert!(pen.height() >= image.height());
            assert_eq!(
                draw_icon_resource(&image).as_deref(),
                Some(format!("/picrs/icons/draw-pen-{selected_variant}.svg").as_str())
            );
            pen.set_active(false);
            assert_eq!(
                draw_icon_resource(&image).as_deref(),
                Some("/picrs/icons/draw-pen-light.svg")
            );
            window.close();
            for provider in providers {
                gtk::style_context_remove_provider_for_display(&display, &provider);
            }
        }
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn the_custom_button_is_marked_when_no_preset_matches() {
        gtk::init().unwrap();
        let (_, buttons, custom) = editor_colour_palette([1u32, 2, 3, 4, 5, 6, 7, 8]);
        mark_selected_swatch(&buttons, &custom, |preset| *preset == 3);
        let marked = |button: &gtk::Button| button.has_css_class("swatch-selected");
        assert!(marked(&buttons[2].0));
        assert_eq!(buttons.iter().filter(|(button, _)| marked(button)).count(), 1);
        assert!(!marked(&custom));
        mark_selected_swatch(&buttons, &custom, |preset| *preset == 42);
        assert!(buttons.iter().all(|(button, _)| !marked(button)));
        assert!(marked(&custom), "a picked colour marks the custom button");
    }

    /// Run under GDK_SCALE=2 (a 4K screen at 200 %) to prove the HiDPI path:
    /// `GDK_SCALE=2 xvfb-run ... cargo test draw_tool_icons_render_at_the_screen_scale -- --ignored`
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn draw_tool_icons_render_at_the_screen_scale() {
        adw::init().unwrap();
        crate::register_bundled_icons();
        let pen = draw_tool_button("draw-pen-symbolic", "Pen");
        let image = pen.child().unwrap().downcast::<gtk::Image>().unwrap();
        let window = gtk::Window::new();
        window.set_child(Some(&pen));
        window.present();
        let context = gtk::glib::MainContext::default();
        while context.pending() {
            context.iteration(false);
        }
        let scale = image.scale_factor();
        let paintable = image.paintable().expect("the outlined SVG as a texture");
        assert_eq!(paintable.intrinsic_width(), 24 * scale, "rendered for scale {scale}");
        assert_eq!(paintable.intrinsic_height(), 24 * scale);
        assert_eq!(image.pixel_size(), 24, "still 24 logical pixels");
        window.close();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn draw_tool_icons_take_the_terminal_green_on_a_live_theme_switch() {
        adw::init().unwrap();
        crate::register_bundled_icons();
        let display = gtk::gdk::Display::default().unwrap();
        gtk::IconTheme::for_display(&display).add_resource_path("/picrs/icons");
        let mut providers = Vec::new();
        for (css, priority) in [
            (crate::css::BASE, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION),
            (
                crate::css::EDIT_MODE,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
            ),
        ] {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(css);
            gtk::style_context_add_provider_for_display(&display, &provider, priority);
            providers.push(provider);
        }
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        panel.add_css_class("pic-editor-panel");
        let group = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        group.add_css_class("editor-tool-group");
        panel.append(&group);
        let pen = draw_tool_button("draw-pen-symbolic", "Pen");
        let line = draw_tool_button("draw-line-symbolic", "Line");
        line.set_group(Some(&pen));
        pen.set_active(true);
        group.append(&pen);
        group.append(&line);
        let window = gtk::Window::new();
        window.set_child(Some(&panel));
        window.present();
        let context = gtk::glib::MainContext::default();
        while context.pending() {
            context.iteration(false);
        }
        // Without Terminal the outlined SVG files are shown.
        for button in [&pen, &line] {
            let image = button.child().unwrap().downcast::<gtk::Image>().unwrap();
            assert!(draw_icon_resource(&image).is_some());
        }
        // Switch to Terminal with the panel open.
        let terminal = gtk::CssProvider::new();
        terminal.load_from_string(include_str!("../../themes/Terminal/theme.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &terminal,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
        );
        providers.push(terminal);
        crate::window::theme::notify_theme_applied();
        while context.pending() {
            context.iteration(false);
        }
        // Terminal's phosphor green, #72e498.
        let green = gtk::gdk::RGBA::parse("#72e498").unwrap();
        for button in [&pen, &line] {
            let image = button.child().unwrap().downcast::<gtk::Image>().unwrap();
            assert_eq!(draw_icon_resource(&image), None);
            assert!(image
                .icon_name()
                .is_some_and(|name| name.ends_with("-symbolic")));
            let colour = image.color();
            assert!(
                (colour.red() - green.red()).abs() < 0.01
                    && (colour.green() - green.green()).abs() < 0.01
                    && (colour.blue() - green.blue()).abs() < 0.01,
                "draw icon is {colour}, not Terminal green"
            );
        }
        window.close();
        for provider in providers {
            gtk::style_context_remove_provider_for_display(&display, &provider);
        }
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn history_jump_drops_the_drawing_selection() {
        use super::super::model::{DrawAnnotation, DrawKind};
        gtk::init().unwrap();
        let stroke = |color| DrawAnnotation {
            kind: DrawKind::Line,
            points: vec![(0.2, 0.3), (0.7, 0.8)],
            color,
            width: 0.01,
            opacity: 1.0,
            arrow_start: false,
            arrow_end: false,
            filled: false,
            corner: 0.0,
        };
        let parent = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let session = Rc::new(RefCell::new(EditSession::new(EditRecipe::default())));
        let (_, select_drawing, forget_selection, layer_keys) = build_draw_panel(
            &parent,
            &gtk::DrawingArea::new(),
            session.clone(),
            Rc::new(Cell::new((100, 100))),
            Rc::new(Cell::new(0.0)),
            Rc::new(Cell::new(false)),
            gtk::ScrolledWindow::new(),
            gtk::ToggleButton::new(),
            Rc::new(|| {}),
            Rc::new(|| {}),
            Rc::new(|_| false),
        );
        let swatch = {
            let mut stack = vec![parent.clone().upcast::<gtk::Widget>()];
            let mut found = None;
            while let Some(widget) = stack.pop() {
                if widget.has_css_class("text-colour-swatch")
                    && widget.first_child().is_none()
                    && found.is_none()
                {
                    found = widget.downcast_ref::<gtk::Button>().cloned();
                }
                let mut child = widget.first_child();
                while let Some(next) = child {
                    child = next.next_sibling();
                    stack.push(next);
                }
            }
            found.expect("a colour swatch")
        };
        // Draw a stroke, select it, then Undo it (the editor's Undo, Redo and
        // Reset all end in `sync_controls`, which forgets the selection).
        session
            .borrow_mut()
            .mutate(|r| r.drawings.push(stroke(0x111111ff)));
        select_drawing(0);
        assert!(session.borrow_mut().undo());
        forget_selection();
        // A new stroke at the same index was never selected: a colour click
        // sets the pen colour and leaves the stroke alone.
        session
            .borrow_mut()
            .mutate(|r| r.drawings.push(stroke(0x222222ff)));
        swatch.emit_clicked();
        assert_eq!(session.borrow().recipe.drawings[0].color, 0x222222ff);
        // The clicked colour, and only it, carries the selection ring.
        let marked_swatches = || {
            let mut marked = Vec::new();
            let mut child = swatch.parent().unwrap().first_child();
            while let Some(next) = child {
                if next.has_css_class("swatch-selected") {
                    marked.push(next.clone());
                }
                child = next.next_sibling();
            }
            marked
        };
        assert_eq!(marked_swatches(), vec![swatch.clone().upcast::<gtk::Widget>()]);
        layer_keys(LayerKey::Delete);
        assert_eq!(session.borrow().recipe.drawings.len(), 1);
        select_drawing(0);
        // A layer-list selection leaves the pen colour (and its ring) alone.
        assert_eq!(marked_swatches(), vec![swatch.clone().upcast::<gtk::Widget>()]);
        layer_keys(LayerKey::Delete);
        assert!(session.borrow().recipe.drawings.is_empty());
        assert!(session.borrow_mut().undo());
        assert_eq!(session.borrow().recipe.drawings.len(), 1);
        // Copy then Paste twice: each copy lands a step further on, selected.
        select_drawing(0);
        layer_keys(LayerKey::Copy);
        layer_keys(LayerKey::Paste);
        layer_keys(LayerKey::Paste);
        let drawings = session.borrow().recipe.drawings.clone();
        assert_eq!(drawings.len(), 3);
        let step = |i: usize| drawings[i].points[0].0 - drawings[0].points[0].0;
        assert!((step(1) - LAYER_PASTE_OFFSET).abs() < 1e-6);
        assert!((step(2) - 2.0 * LAYER_PASTE_OFFSET).abs() < 1e-6);
        assert!(session.borrow_mut().undo());
        assert_eq!(session.borrow().recipe.drawings.len(), 2);
        LAYER_CLIPBOARD.with(|clipboard| *clipboard.borrow_mut() = LayerClipboard::default());
    }

    #[test]
    fn shift_resize_keeps_the_shape_proportions() {
        let free = resize_scale((0.2, 0.1), (0.2, 0.0), false);
        assert!((free.0 - 2.0).abs() < 1e-6 && (free.1 - 1.0).abs() < 1e-6);
        let locked = resize_scale((0.2, 0.1), (0.2, 0.0), true);
        assert!((locked.0 - 2.0).abs() < 1e-6 && (locked.1 - 2.0).abs() < 1e-6);
        let shrink = resize_scale((0.2, 0.1), (0.0, -0.08), true);
        assert!((shrink.0 - shrink.1).abs() < 1e-6 && shrink.0 < 1.0);
    }

    #[test]
    fn selection_and_eraser_gestures_are_not_draw_previews() {
        let gesture = DrawGesture {
            start: (0.1, 0.2),
            current: (0.7, 0.8),
            points: vec![(0.1, 0.2), (0.7, 0.8)],
            ..Default::default()
        };
        assert!(!should_preview_gesture(DrawTool::Select, &gesture));
        assert!(!should_preview_gesture(DrawTool::Eraser, &gesture));
        assert!(should_preview_gesture(DrawTool::Ellipse, &gesture));
    }

    #[test]
    fn selection_marquee_intersects_annotation_bounds() {
        let annotation = super::super::model::DrawAnnotation {
            kind: super::super::model::DrawKind::Line,
            points: vec![(0.2, 0.3), (0.7, 0.8)],
            color: 0xff0000ff,
            width: 0.01,
            opacity: 1.0,
            arrow_start: false,
            arrow_end: false,
            filled: false,
            corner: 0.0,
        };
        assert!(annotation_intersects_rect(
            &annotation,
            (0.65, 0.7),
            (0.8, 0.9)
        ));
        assert!(!annotation_intersects_rect(
            &annotation,
            (0.75, 0.85),
            (0.9, 0.95)
        ));
    }
}

fn draw_annotation_on_canvas(
    cr: &gtk::cairo::Context,
    item: &super::model::DrawAnnotation,
    d: (f64, f64, f64, f64),
    pw: i32,
    ph: i32,
) {
    use super::model::DrawKind;
    if item.points.len() < 2 {
        return;
    }
    let (x, y, w, h) = d;
    let (r, g, b, a) = (
        ((item.color >> 24) & 255) as f64 / 255.,
        ((item.color >> 16) & 255) as f64 / 255.,
        ((item.color >> 8) & 255) as f64 / 255.,
        (item.color & 255) as f64 / 255.,
    );
    cr.save().ok();
    cr.set_antialias(gtk::cairo::Antialias::Best);
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    cr.set_line_join(gtk::cairo::LineJoin::Round);
    cr.set_source_rgba(r, g, b, a * item.opacity as f64);
    cr.set_line_width(item.width as f64 * pw.min(ph).max(1) as f64 * w.max(1.) / pw.max(1) as f64);
    let p0 = item.points[0];
    let p1 = *item.points.last().unwrap();
    let ax = x + p0.0 as f64 * w;
    let ay = y + p0.1 as f64 * h;
    let bx = x + p1.0 as f64 * w;
    let by = y + p1.1 as f64 * h;
    match item.kind {
        DrawKind::Pen | DrawKind::Highlighter => {
            let first = item.points[0];
            cr.move_to(x + first.0 as f64 * w, y + first.1 as f64 * h);
            for i in 1..item.points.len() - 1 {
                let (px, py) = item.points[i];
                let (nx, ny) = item.points[i + 1];
                cr.curve_to(
                    x + px as f64 * w,
                    y + py as f64 * h,
                    x + px as f64 * w,
                    y + py as f64 * h,
                    x + (px + nx) as f64 * w / 2.,
                    y + (py + ny) as f64 * h / 2.,
                );
            }
            cr.line_to(x + p1.0 as f64 * w, y + p1.1 as f64 * h);
            let _ = cr.stroke();
        }
        DrawKind::Line | DrawKind::Arrow => {
            cr.move_to(ax, ay);
            cr.line_to(bx, by);
            let _ = cr.stroke();
            if item.kind == DrawKind::Arrow {
                let stroke = item.width as f64 * pw.min(ph).max(1) as f64 * w / pw.max(1) as f64;
                if item.arrow_end {
                    draw_arrow_head(cr, ax, ay, bx, by, stroke);
                }
                if item.arrow_start {
                    draw_arrow_head(cr, bx, by, ax, ay, stroke);
                }
            }
        }
        DrawKind::Rectangle | DrawKind::Triangle | DrawKind::Hexagon => {
            super::overlays::shape_path(cr, item, (ax, ay), (bx, by));
            super::overlays::finish_shape(cr, item.filled);
        }
        DrawKind::Ellipse => {
            cr.save().ok();
            cr.translate((ax + bx) / 2., (ay + by) / 2.);
            cr.scale((bx - ax).abs().max(0.1) / 2., (by - ay).abs().max(0.1) / 2.);
            cr.arc(0., 0., 1., 0., std::f64::consts::TAU);
            cr.restore().ok();
            super::overlays::finish_shape(cr, item.filled);
        }
    }
    cr.restore().ok();
}
fn draw_arrow_head(cr: &gtk::cairo::Context, ax: f64, ay: f64, bx: f64, by: f64, width: f64) {
    let ang = (by - ay).atan2(bx - ax);
    let len = (width * 4.).max(9.);
    cr.move_to(bx, by);
    cr.line_to(bx - len * (ang - 0.55).cos(), by - len * (ang - 0.55).sin());
    cr.move_to(bx, by);
    cr.line_to(bx - len * (ang + 0.55).cos(), by - len * (ang + 0.55).sin());
    let _ = cr.stroke();
}
fn draw_selection_box(
    cr: &gtk::cairo::Context,
    item: &super::model::DrawAnnotation,
    d: (f64, f64, f64, f64),
    _: i32,
    _: i32,
    show_resize_handle: bool,
) {
    let (x, y, w, h) = d;
    let pts = &item.points;
    let (minx, maxx, miny, maxy) = pts
        .iter()
        .fold((1f32, 0f32, 1f32, 0f32), |(a, b, c, d), p| {
            (a.min(p.0), b.max(p.0), c.min(p.1), d.max(p.1))
        });
    cr.save().ok();
    cr.set_source_rgba(0.2, 0.55, 1., 0.95);
    cr.set_line_width(1.);
    cr.set_dash(&[4., 3.], 0.);
    cr.rectangle(
        x + minx as f64 * w,
        y + miny as f64 * h,
        (maxx - minx) as f64 * w,
        (maxy - miny) as f64 * h,
    );
    let _ = cr.stroke();
    cr.set_dash(&[], 0.);
    if show_resize_handle {
        cr.rectangle(x + maxx as f64 * w - 4., y + maxy as f64 * h - 4., 8., 8.);
        cr.set_source_rgba(0.2, 0.55, 1., 1.);
        let _ = cr.fill();
    }
    cr.restore().ok();
}
fn annotation_hit(item: &super::model::DrawAnnotation, p: (f32, f32), _: i32, _: i32) -> bool {
    if item.points.len() < 2 {
        return false;
    }
    let (minx, maxx, miny, maxy) = item
        .points
        .iter()
        .fold((1f32, 0f32, 1f32, 0f32), |(a, b, c, d), p| {
            (a.min(p.0), b.max(p.0), c.min(p.1), d.max(p.1))
        });
    p.0 >= minx - 0.02 && p.0 <= maxx + 0.02 && p.1 >= miny - 0.02 && p.1 <= maxy + 0.02
}
