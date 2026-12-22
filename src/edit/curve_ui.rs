// Editor fragment included by editor.rs: the Tools tab's graph (#307). The
// tone curve is drawn over the photo's histogram. The section sits below
// Light, or above it or below Reset adjustments when the user moves it there.

use super::tone_curve::CurveChannel;

/// Library settings: "top" puts the graph above Light, "bottom" under Reset
/// adjustments (default: right under Light);
/// "false" hides the histogram behind the curve.
const CURVE_PLACE_SETTING: &str = "editor-curve-place";
const HISTOGRAM_SETTING: &str = "editor-histogram";

/// Fits the free space under Reset adjustments in a 1080-pixel-high window.
const CURVE_GRAPH_HEIGHT: i32 = 134;
/// Space round the graph, so a point in a corner is whole.
const CURVE_GRAPH_INSET: f64 = 7.0;
const CURVE_GRAB_RADIUS: f64 = 13.0;
/// One arrow-key step, in output levels.
const CURVE_KEY_STEP: f32 = 1.0 / 255.0;

/// The graph rectangle inside the widget, and the mapping to curve units.
#[derive(Clone, Copy)]
struct CurveGraph {
    width: f64,
    height: f64,
}

impl CurveGraph {
    fn of(width: i32, height: i32) -> Self {
        Self {
            width: (width as f64 - 2.0 * CURVE_GRAPH_INSET).max(1.0),
            height: (height as f64 - 2.0 * CURVE_GRAPH_INSET).max(1.0),
        }
    }

    fn to_widget(self, x: f32, y: f32) -> (f64, f64) {
        (
            CURVE_GRAPH_INSET + x as f64 * self.width,
            CURVE_GRAPH_INSET + (1.0 - y as f64) * self.height,
        )
    }

    fn level_at(self, widget_x: f64) -> f32 {
        ((widget_x - CURVE_GRAPH_INSET) / self.width).clamp(0.0, 1.0) as f32
    }

    /// The point under the pointer.
    fn point_at(self, curve: &super::tone_curve::ToneCurve, x: f64, y: f64) -> Option<usize> {
        curve
            .points()
            .iter()
            .enumerate()
            .map(|(index, point)| {
                let (px, py) = self.to_widget(point.x, point.y);
                (index, (px - x).hypot(py - y))
            })
            .filter(|(_, distance)| *distance <= CURVE_GRAB_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }
}

/// What the graph needs from the editor.
struct CurvePanelHooks {
    connection: Rc<RefCell<Connection>>,
    session: Rc<RefCell<EditSession>>,
    proxy: super::photo_proxy::ProxyFeed,
    /// After each value (history buttons, preview).
    changed: Rc<dyn Fn()>,
    /// After a drag closed its Undo step.
    settled: Rc<dyn Fn()>,
}

/// Which curve the graph edits, and its selected point.
#[derive(Clone, Default)]
struct CurveFocus {
    channel: Rc<Cell<CurveChannel>>,
    point: Rc<Cell<Option<usize>>>,
}

impl CurveFocus {
    fn curve(&self, session: &RefCell<EditSession>) -> super::tone_curve::ToneCurve {
        *session.borrow().recipe.curves.get(self.channel.get())
    }

    /// `edit` applied to this curve of a recipe.
    fn apply<'a>(
        &self,
        edit: impl FnOnce(&mut super::tone_curve::ToneCurve) + 'a,
    ) -> impl FnOnce(&mut EditRecipe) + 'a {
        let channel = self.channel.get();
        move |recipe| edit(recipe.curves.get_mut(channel))
    }
}

/// Build the section in `parent`: right after `light_anchor`, right after
/// `top_anchor`, or at the end.
/// Returns its refresh: redraw from the recipe.
fn curve_panel(
    parent: &gtk::Box,
    top_anchor: &impl IsA<gtk::Widget>,
    light_anchor: &impl IsA<gtk::Widget>,
    hooks: CurvePanelHooks,
) -> Rc<dyn Fn()> {
    let CurvePanelHooks {
        connection,
        session,
        proxy,
        changed,
        settled,
    } = hooks;
    let setting = |key| crate::db::setting(&connection.borrow(), key).ok().flatten();
    let saved_place = setting(CURVE_PLACE_SETTING)
        .filter(|place| matches!(place.as_str(), "top" | "bottom"))
        .unwrap_or_else(|| "light".to_string());
    let show_histogram = Rc::new(Cell::new(
        setting(HISTOGRAM_SETTING).as_deref() != Some("false"),
    ));

    let section = gtk::Box::new(gtk::Orientation::Vertical, 6);
    section.set_hexpand(true);
    let reset = gtk::Button::with_label("Reset");
    reset.set_tooltip_text(Some("Reset this curve"));
    let focus = CurveFocus::default();
    let channels = CurveChannel::EACH.map(|channel| {
        let (label, name) = match channel {
            CurveChannel::All => ("RGB", "All colours"),
            CurveChannel::Red => ("R", "Red only"),
            CurveChannel::Green => ("G", "Green only"),
            CurveChannel::Blue => ("B", "Blue only"),
        };
        let button = gtk::ToggleButton::with_label(label);
        button.set_tooltip_text(Some(name));
        button.update_property(&[gtk::accessible::Property::Label(name)]);
        button.add_css_class("editor-curve-channel");
        button
    });
    for button in &channels[1..] {
        button.set_group(Some(&channels[0]));
    }
    channels[0].set_active(true);
    let options = gtk::MenuButton::new();
    options.set_icon_name("view-more-symbolic");
    options.set_tooltip_text(Some("Graph options"));
    options.update_property(&[gtk::accessible::Property::Label("Graph options")]);
    let content =
        editor_collapsible_section(&section, &connection, "editor-section-curve", "CURVE");
    // A row of their own: beside the heading they were wider than the
    // narrowest panel, which cut off the left side of the whole Tools page.
    let actions_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    for action in channels
        .iter()
        .map(|button| button.upcast_ref::<gtk::Widget>())
        .chain([reset.upcast_ref(), options.upcast_ref()])
    {
        editor_neutral_button(action);
        action.add_css_class("editor-heading-action");
        actions_row.append(action);
    }
    reset.set_hexpand(true);
    reset.set_halign(gtk::Align::End);
    content.append(&actions_row);
    let graph = gtk::DrawingArea::new();
    graph.add_css_class("editor-curve-graph");
    graph.set_content_height(CURVE_GRAPH_HEIGHT);
    graph.set_hexpand(true);
    graph.set_focusable(true);
    graph.set_tooltip_text(Some("Drag to bend. Double-click a point to remove."));
    graph.update_property(&[gtk::accessible::Property::Label("Tone curve")]);
    content.append(&graph);
    editor_section_divider(&section);
    let divider_below = section.last_child().expect("divider below the graph");
    parent.append(&section);

    let place: Rc<dyn Fn(&str)> = {
        let parent = parent.downgrade();
        let section = section.downgrade();
        let top_anchor = top_anchor.as_ref().downgrade();
        let light_anchor = light_anchor.as_ref().downgrade();
        Rc::new(move |place| {
            let (Some(parent), Some(section)) = (parent.upgrade(), section.upgrade()) else {
                return;
            };
            let anchor = match place {
                "top" => top_anchor.upgrade(),
                "bottom" => parent.last_child(),
                _ => light_anchor.upgrade(),
            };
            if let Some(anchor) = anchor.filter(|anchor| *anchor != section) {
                parent.reorder_child_after(&section, Some(&anchor));
            }
            divider_below.set_visible(place != "bottom");
        })
    };
    place(&saved_place);

    {
        let session = session.clone();
        let focus = focus.clone();
        let proxy = proxy.clone();
        let show_histogram = show_histogram.clone();
        graph.set_draw_func(move |widget, cr, width, height| {
            let frame = proxy.frame().filter(|_| show_histogram.get());
            draw_curve_graph(
                cr,
                CurveGraph::of(width, height),
                &widget.color(),
                frame.as_ref().map(|frame| &frame.histogram),
                &session.borrow().recipe.curves,
                &focus,
            );
        });
    }
    {
        // Nothing is measured while another tab hides the graph.
        let looking = graph.downgrade();
        let show_histogram = show_histogram.clone();
        let graph = graph.downgrade();
        proxy.add_viewer(
            move || {
                show_histogram.get() && looking.upgrade().is_some_and(|graph| graph.is_mapped())
            },
            move || {
                if let Some(graph) = graph.upgrade() {
                    graph.queue_draw();
                }
            },
        );
    }

    let refresh: Rc<dyn Fn()> = {
        let graph = graph.downgrade();
        let session = session.clone();
        let focus = focus.clone();
        let reset = reset.downgrade();
        Rc::new(move || {
            if let (Some(graph), Some(reset)) = (graph.upgrade(), reset.upgrade()) {
                graph.queue_draw();
                reset.set_sensitive(focus.curve(&session) != Default::default());
            }
        })
    };
    {
        let proxy = proxy.clone();
        graph.connect_map(move |_| proxy.refresh());
    }
    for (button, channel) in channels.iter().zip(CurveChannel::EACH) {
        let focus = focus.clone();
        let refresh = refresh.clone();
        button.connect_toggled(move |button| {
            if button.is_active() {
                focus.channel.set(channel);
                focus.point.set(None);
                refresh();
            }
        });
    }

    let actions = gtk::gio::SimpleActionGroup::new();
    let place_action = gtk::gio::SimpleAction::new_stateful(
        "place",
        Some(glib::VariantTy::STRING),
        &saved_place.to_variant(),
    );
    {
        let connection = connection.clone();
        place_action.connect_activate(move |action, value| {
            let Some(value) = value.and_then(|value| value.get::<String>()) else {
                return;
            };
            place(&value);
            action.set_state(&value.to_variant());
            save_curve_setting(&connection, CURVE_PLACE_SETTING, &value);
        });
    }
    actions.add_action(&place_action);
    let histogram_action =
        gtk::gio::SimpleAction::new_stateful("histogram", None, &show_histogram.get().to_variant());
    {
        let refresh = refresh.clone();
        histogram_action.connect_activate(move |action, _| {
            let shown = !show_histogram.get();
            show_histogram.set(shown);
            action.set_state(&shown.to_variant());
            save_curve_setting(&connection, HISTOGRAM_SETTING, &shown.to_string());
            refresh();
            proxy.refresh();
        });
    }
    actions.add_action(&histogram_action);
    section.insert_action_group("curve", Some(&actions));
    let menu = gtk::gio::Menu::new();
    let places = gtk::gio::Menu::new();
    places.append(Some("Show at top"), Some("curve.place::top"));
    places.append(Some("Show below Light"), Some("curve.place::light"));
    places.append(Some("Show at bottom"), Some("curve.place::bottom"));
    menu.append_section(None, &places);
    let shown = gtk::gio::Menu::new();
    shown.append(Some("Histogram"), Some("curve.histogram"));
    menu.append_section(None, &shown);
    options.set_menu_model(Some(&menu));

    {
        let session = session.clone();
        let changed = changed.clone();
        let focus = focus.clone();
        reset.connect_clicked(move |_| {
            session
                .borrow_mut()
                .mutate(focus.apply(|curve| *curve = Default::default()));
            focus.point.set(None);
            changed();
        });
    }
    connect_curve_pointer(&graph, &session, &focus, &changed, settled);
    connect_curve_keys(&graph, session, focus, changed);
    refresh();
    refresh
}

fn save_curve_setting(connection: &Rc<RefCell<Connection>>, key: &str, value: &str) {
    if let Err(error) = crate::db::set_setting(&connection.borrow(), key, value) {
        eprintln!("PIC_EDIT could not save {key}: {error}");
    }
}

/// Press on a point to drag it, press elsewhere to add one on the curve and
/// drag that; a double or right click removes a point. The whole gesture is
/// one Undo step.
fn connect_curve_pointer(
    graph: &gtk::DrawingArea,
    session: &Rc<RefCell<EditSession>>,
    focus: &CurveFocus,
    changed: &Rc<dyn Fn()>,
    settled: Rc<dyn Fn()>,
) {
    use super::continuous_edit::ContinuousEdit;
    let edit = Rc::new(RefCell::new(ContinuousEdit::default()));
    // The dragged point's place when the drag began; movement is relative to
    // it, so grabbing a point off-centre never makes it jump.
    let origin = Rc::new(Cell::new(super::tone_curve::CurvePoint::default()));
    let last_press = Rc::new(Cell::new(None::<(u32, usize)>));

    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    {
        let (session, focus, changed) = (session.clone(), focus.clone(), changed.clone());
        let (edit, origin) = (edit.clone(), origin.clone());
        drag.connect_drag_begin(move |gesture, x, y| {
            let Some(area) = gesture.widget() else {
                return;
            };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            area.grab_focus();
            let graph = CurveGraph::of(area.width(), area.height());
            let hit = graph.point_at(&focus.curve(&session), x, y);
            let time = gesture.current_event_time();
            let double = area.settings().gtk_double_click_time().max(0) as u32;
            let removes = hit.is_some_and(|hit| {
                last_press
                    .get()
                    .is_some_and(|(at, index)| index == hit && time.wrapping_sub(at) <= double)
            });
            let mut edit = edit.borrow_mut();
            edit.press(&mut session.borrow_mut());
            let index = match hit {
                Some(index) if removes => {
                    edit.change(
                        &mut session.borrow_mut(),
                        focus.apply(|curve| curve.remove(index)),
                    );
                    None
                }
                Some(index) => Some(index),
                None => {
                    let mut added = None;
                    edit.change(
                        &mut session.borrow_mut(),
                        focus.apply(|curve| added = curve.insert(graph.level_at(x))),
                    );
                    added
                }
            };
            focus.point.set(index);
            last_press.set(index.map(|index| (time, index)));
            if let Some(index) = index {
                origin.set(focus.curve(&session).points()[index]);
            }
            if removes || hit.is_none() {
                changed();
            }
            area.queue_draw();
        });
    }
    {
        let (session, focus, changed) = (session.clone(), focus.clone(), changed.clone());
        let edit = edit.clone();
        drag.connect_drag_update(move |gesture, dx, dy| {
            let (Some(area), Some(index)) = (gesture.widget(), focus.point.get()) else {
                return;
            };
            if !edit.borrow().held() || (dx == 0.0 && dy == 0.0) {
                return;
            }
            let graph = CurveGraph::of(area.width(), area.height());
            let from = origin.get();
            let x = from.x + (dx / graph.width) as f32;
            let y = from.y - (dy / graph.height) as f32;
            edit.borrow_mut().change(
                &mut session.borrow_mut(),
                focus.apply(|curve| curve.move_to(index, x, y)),
            );
            changed();
        });
    }
    let settle: Rc<dyn Fn()> = {
        let session = session.clone();
        Rc::new(move || {
            let closed = edit.borrow_mut().settle(&mut session.borrow_mut());
            if closed.is_some() {
                settled();
            }
        })
    };
    {
        let settle = settle.clone();
        drag.connect_drag_end(move |_, _, _| settle());
    }
    drag.connect_cancel(move |_, _| settle());
    graph.add_controller(drag);

    let remove = gtk::GestureClick::new();
    remove.set_button(3);
    let (session, focus, changed) = (session.clone(), focus.clone(), changed.clone());
    remove.connect_pressed(move |gesture, _, x, y| {
        let Some(area) = gesture.widget() else {
            return;
        };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let graph = CurveGraph::of(area.width(), area.height());
        let hit = graph.point_at(&focus.curve(&session), x, y);
        if let Some(index) = hit {
            session
                .borrow_mut()
                .mutate(focus.apply(|curve| curve.remove(index)));
            focus.point.set(None);
            changed();
        }
    });
    graph.add_controller(remove);
}

/// Arrow keys nudge the selected point, Page Up/Down select the next one,
/// Delete removes it.
fn connect_curve_keys(
    graph: &gtk::DrawingArea,
    session: Rc<RefCell<EditSession>>,
    focus: CurveFocus,
    changed: Rc<dyn Fn()>,
) {
    use gtk::gdk::Key;
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |controller, key, _, modifiers| {
        if modifiers
            .intersects(gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::ALT_MASK)
        {
            return glib::Propagation::Proceed;
        }
        let curve = focus.curve(&session);
        let count = curve.points().len();
        let current = focus.point.get().filter(|index| *index < count);
        if matches!(key, Key::Page_Up | Key::Page_Down) {
            focus.point.set(Some(match (current, key) {
                (None, _) => 0,
                (Some(index), Key::Page_Up) => (index + 1) % count,
                (Some(index), _) => (index + count - 1) % count,
            }));
            if let Some(area) = controller.widget() {
                area.queue_draw();
            }
            return glib::Propagation::Stop;
        }
        let Some(index) = current else {
            return glib::Propagation::Proceed;
        };
        let (dx, dy) = match key {
            Key::Left => (-CURVE_KEY_STEP, 0.0),
            Key::Right => (CURVE_KEY_STEP, 0.0),
            Key::Up => (0.0, CURVE_KEY_STEP),
            Key::Down => (0.0, -CURVE_KEY_STEP),
            Key::Delete | Key::KP_Delete => {
                session
                    .borrow_mut()
                    .mutate(focus.apply(|curve| curve.remove(index)));
                focus.point.set(None);
                changed();
                return glib::Propagation::Stop;
            }
            _ => return glib::Propagation::Proceed,
        };
        let point = curve.points()[index];
        session
            .borrow_mut()
            .mutate(focus.apply(|curve| curve.move_to(index, point.x + dx, point.y + dy)));
        changed();
        glib::Propagation::Stop
    });
    graph.add_controller(keys);
}

fn channel_colour(channel: CurveChannel) -> Option<(f64, f64, f64)> {
    match channel {
        CurveChannel::All => None,
        CurveChannel::Red => Some((0.95, 0.30, 0.30)),
        CurveChannel::Green => Some((0.25, 0.75, 0.35)),
        CurveChannel::Blue => Some((0.35, 0.55, 1.0)),
    }
}

fn draw_curve_graph(
    cr: &gtk::cairo::Context,
    graph: CurveGraph,
    colour: &gtk::gdk::RGBA,
    histogram: Option<&super::photo_proxy::Histogram>,
    curves: &super::tone_curve::ToneCurves,
    focus: &CurveFocus,
) {
    let ink = |alpha: f64| {
        cr.set_source_rgba(
            colour.red() as f64,
            colour.green() as f64,
            colour.blue() as f64,
            alpha,
        )
    };
    // A colour's curve is drawn in that colour, the shared one in the text
    // colour.
    let pen = |channel, alpha: f64| match channel_colour(channel) {
        Some((r, g, b)) => cr.set_source_rgba(r, g, b, alpha),
        None => ink(alpha),
    };
    let shown = focus.channel.get();
    let (left, top) = graph.to_widget(0.0, 1.0);
    let (right, bottom) = graph.to_widget(1.0, 0.0);

    if let Some(histogram) = histogram {
        for (heights, channel) in histogram.heights().iter().zip(&CurveChannel::EACH[1..]) {
            if shown != CurveChannel::All && shown != *channel {
                continue;
            }
            cr.move_to(left, bottom);
            for (level, height) in heights.iter().enumerate() {
                let (x, y) = graph.to_widget(level as f32 / 255.0, *height);
                cr.line_to(x, y);
            }
            cr.line_to(right, bottom);
            cr.close_path();
            let (r, g, b) = channel_colour(*channel).unwrap_or_default();
            cr.set_source_rgba(r, g, b, 0.38);
            let _ = cr.fill();
        }
    }

    ink(0.12);
    cr.set_line_width(1.0);
    for step in 0..=4 {
        let part = step as f32 / 4.0;
        let (x, y) = graph.to_widget(part, part);
        cr.move_to(x.round() + 0.5, top);
        cr.line_to(x.round() + 0.5, bottom);
        cr.move_to(left, y.round() + 0.5);
        cr.line_to(right, y.round() + 0.5);
    }
    let _ = cr.stroke();
    ink(0.22);
    cr.move_to(left, bottom);
    cr.line_to(right, top);
    let _ = cr.stroke();

    let trace = |curve: &super::tone_curve::ToneCurve| {
        let nodes = curve.nodes();
        let steps = graph.width.ceil() as usize;
        for step in 0..=steps {
            let level = step as f32 / steps as f32;
            let (x, y) = graph.to_widget(level, nodes.eval(level));
            cr.line_to(x, y);
        }
        let _ = cr.stroke();
    };
    // The other curves in use stay faintly visible.
    cr.set_line_width(1.2);
    for channel in CurveChannel::EACH {
        let curve = curves.get(channel);
        if channel != shown && !curve.is_identity() {
            pen(channel, 0.45);
            trace(curve);
        }
    }
    let curve = curves.get(shown);
    pen(shown, 0.95);
    cr.set_line_width(1.8);
    trace(curve);
    for (index, point) in curve.points().iter().enumerate() {
        let (x, y) = graph.to_widget(point.x, point.y);
        let radius = if focus.point.get() == Some(index) {
            5.5
        } else {
            3.5
        };
        cr.arc(x, y, radius, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }
}

#[cfg(test)]
mod curve_panel_tests {
    use super::*;

    #[test]
    #[ignore = "requires a display"]
    fn a_blue_curve_drag_is_one_undo_step_and_the_graph_moves_to_the_top() {
        gtk::init().unwrap();
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let session = Rc::new(RefCell::new(EditSession::new(EditRecipe::default())));
        let parent = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let anchor = gtk::Label::new(Some("anchor"));
        let sliders = gtk::Label::new(Some("sliders"));
        parent.append(&anchor);
        parent.append(&sliders);
        parent.append(&gtk::Label::new(Some("more sliders")));
        let build = |parent: &gtk::Box, anchor: &gtk::Label| {
            curve_panel(
                parent,
                anchor,
                &anchor.next_sibling().expect("the sliders"),
                CurvePanelHooks {
                    connection: connection.clone(),
                    session: session.clone(),
                    proxy: super::super::photo_proxy::ProxyFeed::new(|| None),
                    changed: Rc::new(|| {}),
                    settled: Rc::new(|| {}),
                },
            )
        };
        let _panel = build(&parent, &anchor);
        let window = gtk::Window::new();
        window.set_child(Some(&parent));
        window.set_default_size(340, 400);
        window.present();
        let context = glib::MainContext::default();
        for _ in 0..20 {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        let section = sliders.next_sibling().expect("the graph, below Light");
        assert!(section.is::<gtk::Box>());
        let content = section
            .first_child()
            .and_then(|heading| heading.next_sibling())
            .expect("the section's controls");
        let mut child = content.first_child();
        let area = loop {
            let widget = child.expect("the graph");
            if let Ok(area) = widget.clone().downcast::<gtk::DrawingArea>() {
                break area;
            }
            child = widget.next_sibling();
        };
        let blue = std::iter::successors(content.first_child(), |widget| widget.next_sibling())
            .flat_map(|row| {
                std::iter::successors(row.first_child(), |widget| widget.next_sibling())
            })
            .filter_map(|widget| widget.downcast::<gtk::ToggleButton>().ok())
            .find(|button| button.label().as_deref() == Some("B"))
            .expect("the blue button");
        blue.set_active(true);
        let drag = (0..)
            .map_while(|i| area.observe_controllers().item(i))
            .find_map(|item| item.downcast::<gtk::GestureDrag>().ok())
            .unwrap();
        let graph = CurveGraph::of(area.width(), area.height());
        let (x, y) = graph.to_widget(0.5, 0.2); // away from the curve
        drag.emit_by_name::<()>("drag-begin", &[&x, &y]);
        assert!(
            session.borrow().recipe.curves.is_identity(),
            "a press alone"
        );
        for step in 1..=5 {
            let dy = -graph.height * 0.04 * step as f64;
            drag.emit_by_name::<()>("drag-update", &[&0.0f64, &dy]);
        }
        drag.emit_by_name::<()>("drag-end", &[&0.0f64, &0.0f64]);
        let point = session
            .borrow()
            .recipe
            .curves
            .get(CurveChannel::Blue)
            .points()[1];
        assert!((point.x - 0.5).abs() < 0.001 && (point.y - 0.7).abs() < 0.001);
        assert!(session.borrow_mut().undo());
        assert_eq!(session.borrow().recipe.curves, Default::default());
        assert!(!session.borrow().can_undo());

        section
            .activate_action("curve.place", Some(&"top".to_variant()))
            .unwrap();
        assert_eq!(anchor.next_sibling(), Some(section.clone()));
        let reopened = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let anchor = gtk::Label::new(None);
        reopened.append(&anchor);
        reopened.append(&gtk::Label::new(None));
        let _second = build(&reopened, &anchor);
        assert_ne!(reopened.last_child(), anchor.next_sibling(), "remembered");
        section
            .activate_action("curve.place", Some(&"bottom".to_variant()))
            .unwrap();
        assert_eq!(parent.last_child(), Some(section));
    }
}
