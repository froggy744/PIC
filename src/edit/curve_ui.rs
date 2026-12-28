// Editor fragment included by editor.rs: the tone curve on the Light tab
// (#307). The tone curve is drawn over the photo's histogram.

use super::tone_curve::CurveChannel;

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

/// A curve's button text and its name.
fn channel_text(channel: CurveChannel) -> (&'static str, &'static str) {
    match channel {
        CurveChannel::All => ("RGB", "All colours"),
        CurveChannel::Red => ("R", "Red only"),
        CurveChannel::Green => ("G", "Green only"),
        CurveChannel::Blue => ("B", "Blue only"),
    }
}

/// Put the choice of curve in `head` and the graph in `body`.
/// Returns its refresh: redraw from the recipe.
fn curve_panel(head: &gtk::Box, body: &gtk::Box, hooks: CurvePanelHooks) -> Rc<dyn Fn()> {
    let CurvePanelHooks {
        session,
        proxy,
        changed,
        settled,
    } = hooks;
    let reset = gtk::Button::with_label("Reset curve");
    reset.set_tooltip_text(Some("Straighten this curve"));
    let focus = CurveFocus::default();
    let channels = CurveChannel::EACH.map(|channel| {
        let (label, name) = channel_text(channel);
        let button = gtk::ToggleButton::with_label(label);
        button.set_tooltip_text(Some(name));
        button.add_css_class("editor-curve-channel");
        button
    });
    for button in &channels[1..] {
        button.set_group(Some(&channels[0]));
    }
    channels[0].set_active(true);
    let actions_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    for action in channels
        .iter()
        .map(|button| button.upcast_ref::<gtk::Widget>())
        .chain([reset.upcast_ref()])
    {
        editor_neutral_button(action);
        action.add_css_class("editor-heading-action");
        actions_row.append(action);
    }
    reset.set_hexpand(true);
    reset.set_halign(gtk::Align::End);
    let graph = gtk::DrawingArea::new();
    graph.add_css_class("editor-curve-graph");
    graph.set_content_height(CURVE_HEIGHT);
    graph.set_hexpand(true);
    graph.set_focusable(true);
    graph.set_tooltip_text(Some("Drag to bend. Double-click a point to remove."));
    graph.update_property(&[gtk::accessible::Property::Label("Tone curve")]);
    let stage = gtk::Overlay::new();
    stage.set_child(Some(&graph));
    add_clipping_corners(&stage, &proxy);
    head.append(&actions_row);
    body.append(&stage);

    {
        let session = session.clone();
        let focus = focus.clone();
        let proxy = proxy.clone();
        graph.set_draw_func(move |widget, cr, width, height| {
            let frame = proxy.frame();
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
    let refresh: Rc<dyn Fn()> = {
        let graph = graph.downgrade();
        let session = session.clone();
        let focus = focus.clone();
        let reset = reset.downgrade();
        let channels = channels.each_ref().map(|button| button.downgrade());
        Rc::new(move || {
            if let (Some(graph), Some(reset)) = (graph.upgrade(), reset.upgrade()) {
                graph.queue_draw();
                reset.set_visible(!focus.curve(&session).is_identity());
            }
            let session = session.borrow();
            for (button, channel) in channels.iter().zip(CurveChannel::EACH) {
                let Some(button) = button.upgrade() else {
                    return;
                };
                let changed = !session.recipe.curves.get(channel).is_identity();
                let name = channel_text(channel).1;
                let state = if changed { ", changed" } else { "" };
                button.update_property(&[gtk::accessible::Property::Label(&format!(
                    "{name}{state}"
                ))]);
                if changed {
                    button.add_css_class("has-changes");
                } else {
                    button.remove_css_class("has-changes");
                }
            }
        })
    };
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
        fill_histogram(cr, graph, histogram, shown);
    }

    ink(0.12);
    cr.set_line_width(1.0);
    // The faders' columns, which run on below, and the middle of the output.
    let (width, height) = (
        graph.width + 2.0 * CURVE_GRAPH_INSET,
        graph.height + 2.0 * CURVE_GRAPH_INSET,
    );
    for x in fader_lines(width) {
        cr.move_to(x, 0.0);
        cr.line_to(x, height);
    }
    let middle = (height / 2.0).round() + 0.5;
    cr.move_to(0.0, middle);
    cr.line_to(width, middle);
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

    /// Owner, 2026-12-28: with G chosen nothing showed where red and blue
    /// are, so green could not be lined up with them.
    #[test]
    fn a_chosen_colour_shows_the_others_faintly_behind_it() {
        // Red dark, green in the middle, blue light, each a broad hill.
        let photo = image::RgbaImage::from_fn(60, 60, |x, y| {
            let level = |middle: u32| (middle + x + y % 7) as u8;
            image::Rgba([level(20), level(100), level(180), 255])
        });
        let histogram = super::super::photo_proxy::Histogram::of(&photo);
        // How strongly each hill is painted, just above the graph's floor.
        let painted = |channel: CurveChannel| {
            let (width, height) = (340, 180);
            let format = gtk::cairo::Format::ARgb32;
            let mut face = gtk::cairo::ImageSurface::create(format, width, height).unwrap();
            let graph = CurveGraph::of(width, height);
            {
                let cr = gtk::cairo::Context::new(&face).unwrap();
                fill_histogram(&cr, graph, &histogram, channel);
            }
            let stride = face.stride() as usize;
            let data = face.data().unwrap();
            [50.0, 130.0, 210.0].map(|level: f32| {
                let (x, y) = graph.to_widget(level / 255.0, 0.1);
                data[y as usize * stride + x as usize * 4 + 3]
            })
        };
        let together = painted(CurveChannel::All);
        let green = painted(CurveChannel::Green);
        assert_eq!(green[1], together[1], "the chosen colour stays as strong");
        for other in [0, 2] {
            assert!(green[other] > 0, "colour {other} is missing");
            assert!(green[other] < green[1] / 2, "colour {other} is faint");
        }
    }

    #[test]
    #[ignore = "requires a display"]
    fn a_blue_curve_drag_is_one_undo_step() {
        gtk::init().unwrap();
        let session = Rc::new(RefCell::new(EditSession::new(EditRecipe::default())));
        let parent = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let head = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        parent.append(&head);
        parent.append(&body);
        let refresh = curve_panel(
            &head,
            &body,
            CurvePanelHooks {
                session: session.clone(),
                proxy: super::super::photo_proxy::ProxyFeed::new(|| None),
                changed: Rc::new(|| {}),
                settled: Rc::new(|| {}),
            },
        );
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

        let stage = body.first_child().and_downcast::<gtk::Overlay>().unwrap();
        let area = stage.child().and_downcast::<gtk::DrawingArea>().unwrap();
        let row = head.first_child().expect("the choice of curve");
        let blue = std::iter::successors(row.first_child(), |widget| widget.next_sibling())
            .filter_map(|widget| widget.downcast::<gtk::ToggleButton>().ok())
            .find(|button| button.label().as_deref() == Some("B"))
            .expect("the blue button");
        let reset = row.last_child().unwrap();
        blue.set_active(true);
        assert!(!reset.is_visible() && !blue.has_css_class("has-changes"));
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
        refresh();
        assert!(reset.is_visible() && blue.has_css_class("has-changes"));
        let rgb = row
            .first_child()
            .and_downcast::<gtk::ToggleButton>()
            .unwrap();
        rgb.set_active(true);
        assert!(!reset.is_visible(), "this curve is straight");
        assert!(blue.has_css_class("has-changes") && !rgb.has_css_class("has-changes"));
        assert!(session.borrow_mut().undo());
        assert_eq!(session.borrow().recipe.curves, Default::default());
        assert!(!session.borrow().can_undo());
    }
}
