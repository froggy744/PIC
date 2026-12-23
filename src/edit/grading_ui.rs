// Editor fragment included by editor.rs: the COLOUR GRADING section of the
// Tools tab. A shape on the wheel gives the shadows, midtones and highlights
// colours that go together; dragging one of its dots turns the whole shape.

use super::colour_grading::{full_colour, ColourGrading, Harmony, Tint};

/// A shape's button text, its name, and what it is for.
fn harmony_text(harmony: Harmony) -> (&'static str, &'static str, &'static str) {
    match harmony {
        Harmony::Analogous => (
            "3",
            "Neighbouring colours",
            "Three neighbouring colours: calm and natural.",
        ),
        Harmony::SplitComplementary => (
            "Y",
            "Split complementary",
            "Shadows opposite midtones and highlights: the film look.",
        ),
        Harmony::Single => (
            "Line",
            "One colour",
            "One colour, strongest in the highlights.",
        ),
        Harmony::Triad => (
            "Tri",
            "Triad",
            "Three colours evenly spread: bold, so keep it weak.",
        ),
        Harmony::Free => ("Free", "Free", "Move each dot by itself."),
    }
}

/// Shadows, midtones and highlights: name, dot, and the ring round it.
const GRADE_TONES: [(&str, f64, f64); 3] = [
    ("Shadows", 0.08, 1.0),
    ("Midtones", 0.55, 1.0),
    ("Highlights", 1.0, 0.15),
];
const GRADE_WHEEL_HEIGHT: i32 = 200;
const GRADE_DOT: f64 = 7.0;
/// A press this near a dot takes it where it is; elsewhere, the nearest dot
/// comes to the pointer.
const GRADE_GRAB_RADIUS: f64 = 14.0;
/// One arrow-key step: degrees round the wheel, and strength.
const GRADE_KEY_STEP: (f32, f32) = (2.0, 0.01);

/// The wheel inside its widget.
#[derive(Clone, Copy)]
struct GradeWheel {
    centre: (f64, f64),
    radius: f64,
}

impl GradeWheel {
    /// Room for a whole dot on the rim.
    fn of(width: i32, height: i32) -> Self {
        let (width, height) = (f64::from(width), f64::from(height));
        Self {
            centre: (width / 2.0, height / 2.0),
            radius: (width.min(height) / 2.0 - GRADE_DOT - 2.0).max(1.0),
        }
    }

    fn to_widget(self, tint: Tint) -> (f64, f64) {
        let [x, y] = tint.place().map(f64::from);
        (
            self.centre.0 + x * self.radius,
            self.centre.1 - y * self.radius,
        )
    }

    fn place_of(self, (x, y): (f64, f64)) -> [f32; 2] {
        [
            ((x - self.centre.0) / self.radius) as f32,
            ((self.centre.1 - y) / self.radius) as f32,
        ]
    }

    /// The dot nearest to a point, and how far it is.
    fn nearest(self, tints: [Tint; 3], (x, y): (f64, f64)) -> (usize, f64) {
        let far = tints.map(|tint| {
            let at = self.to_widget(tint);
            (at.0 - x).hypot(at.1 - y)
        });
        // Dots on one place: the last is drawn on top.
        let near = (0..3).rev().min_by(|&a, &b| far[a].total_cmp(&far[b]));
        near.map_or((1, 0.0), |index| (index, far[index]))
    }
}

#[derive(Clone)]
struct GradingControls {
    /// What the wheel shows: the recipe's grade.
    shown: Rc<Cell<ColourGrading>>,
    /// The dot last held: the arrow keys move it.
    dot: Rc<Cell<usize>>,
    // Weak: the widgets' own handlers hold these controls.
    wheel: glib::WeakRef<gtk::DrawingArea>,
    shapes: Vec<glib::WeakRef<gtk::ToggleButton>>,
    about: glib::WeakRef<gtk::Label>,
    strength: glib::WeakRef<gtk::Scale>,
    balance: glib::WeakRef<gtk::Scale>,
}

impl GradingControls {
    /// Build the section at the end of `parent`, with `reset` in its heading.
    fn new(parent: &gtk::Box, connection: &Rc<RefCell<Connection>>, reset: &SectionReset) -> Self {
        let content = editor_collapsible_section_with(
            parent,
            connection,
            "editor-section-grading",
            "COLOUR GRADING",
            Some(reset),
        );
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        row.set_homogeneous(true);
        content.append(&row);
        let shapes = Harmony::EACH.map(|harmony| {
            let (text, name, _) = harmony_text(harmony);
            let icon = gtk::DrawingArea::new();
            icon.set_content_width(34);
            icon.set_content_height(34);
            icon.set_halign(gtk::Align::Center);
            icon.set_draw_func(move |icon, cr, width, height| {
                draw_grade_icon(cr, f64::from(width.min(height)), harmony, &icon.color());
            });
            let label = gtk::Label::new(Some(text));
            let face = gtk::Box::new(gtk::Orientation::Vertical, 2);
            face.append(&icon);
            face.append(&label);
            let button = gtk::ToggleButton::new();
            button.set_child(Some(&face));
            button.set_tooltip_text(Some(&format!("{name}. Click again to clear.")));
            button.update_property(&[gtk::accessible::Property::Label(name)]);
            editor_neutral_button(&button);
            button.add_css_class("grade-shape");
            row.append(&button);
            button.downgrade()
        });
        let about = gtk::Label::new(None);
        about.set_xalign(0.0);
        about.set_wrap(true);
        // Two lines of every text, so the wheel never moves.
        about.set_lines(2);
        about.set_height_request(34);
        about.set_yalign(0.0);
        about.add_css_class("dim-label");
        about.add_css_class("caption");
        content.append(&about);

        let shown = Rc::new(Cell::new(ColourGrading::default()));
        let dot = Rc::new(Cell::new(1));
        let wheel = gtk::DrawingArea::new();
        wheel.set_content_height(GRADE_WHEEL_HEIGHT);
        wheel.set_hexpand(true);
        wheel.set_focusable(true);
        wheel.set_cursor_from_name(Some("grab"));
        wheel.add_css_class("editor-grade-wheel");
        wheel.set_tooltip_text(Some(
            "Drag a dot: round for the colour, outwards for more. Arrow keys work too.",
        ));
        wheel.update_property(&[gtk::accessible::Property::Label("Colour grading wheel")]);
        {
            let (shown, dot) = (shown.clone(), dot.clone());
            // Painted once for each size.
            let face = RefCell::new(None::<(i32, gtk::cairo::ImageSurface)>);
            wheel.set_draw_func(move |wheel, cr, width, height| {
                let place = GradeWheel::of(width, height);
                let pixels = (place.radius * 2.0).ceil() as i32 * wheel.scale_factor();
                let mut face = face.borrow_mut();
                if face.as_ref().is_none_or(|(size, _)| *size != pixels) {
                    *face = grade_wheel_face(pixels).map(|face| (pixels, face));
                }
                if let Some((_, face)) = face.as_ref() {
                    let size = place.radius * 2.0 / f64::from(pixels);
                    let _ = cr.save();
                    cr.translate(place.centre.0 - place.radius, place.centre.1 - place.radius);
                    cr.scale(size, size);
                    let _ = cr.set_source_surface(face, 0.0, 0.0);
                    let _ = cr.paint();
                    let _ = cr.restore();
                }
                let held = wheel.has_visible_focus().then(|| dot.get());
                draw_grade_shape(cr, place, &shown.get(), held);
            });
        }
        content.append(&wheel);

        let key = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        key.set_homogeneous(true);
        for (name, fill, ring) in GRADE_TONES {
            let mark = gtk::DrawingArea::new();
            mark.set_content_width(12);
            mark.set_content_height(12);
            mark.set_valign(gtk::Align::Center);
            mark.set_draw_func(move |_, cr, _, _| grade_dot(cr, (6.0, 6.0), 4.5, fill, ring));
            let label = gtk::Label::new(Some(name));
            label.add_css_class("caption");
            let item = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            item.set_halign(gtk::Align::Center);
            item.append(&mark);
            item.append(&label);
            key.append(&item);
        }
        content.append(&key);

        let sliders = gtk::Box::new(gtk::Orientation::Vertical, 8);
        sliders.set_margin_top(8);
        content.append(&sliders);
        let strength = add_slider(&sliders, "Strength", 0.0, 1.0, 0.01, 2);
        let balance = add_slider(&sliders, "Balance", -1.0, 1.0, 0.02, 2);
        fill_from_middle(&balance);
        Self {
            shown,
            dot,
            wheel: wheel.downgrade(),
            shapes: shapes.into(),
            about: about.downgrade(),
            strength: strength.downgrade(),
            balance: balance.downgrade(),
        }
    }

    fn scales(&self) -> impl Iterator<Item = gtk::Scale> {
        [self.strength.upgrade(), self.balance.upgrade()]
            .into_iter()
            .flatten()
    }

    /// Show the recipe's grade. Call with the editor's `syncing` set.
    fn sync(&self, recipe: &EditRecipe) {
        let grade = recipe.grading;
        for (scale, value) in self.scales().zip([grade.strength, grade.balance]) {
            scale.set_value(f64::from(value));
        }
        self.mark(recipe);
    }

    /// Everything but the sliders' values.
    fn mark(&self, recipe: &EditRecipe) {
        let grade = recipe.grading;
        self.shown.set(grade);
        if let Some(wheel) = self.wheel.upgrade() {
            wheel.queue_draw();
        }
        let chosen = (!grade.is_neutral()).then(|| grade.harmony());
        for (button, harmony) in self.shapes.iter().zip(Harmony::EACH) {
            if let Some(button) = button.upgrade() {
                button.set_active(chosen == Some(harmony));
            }
        }
        if let Some(about) = self.about.upgrade() {
            about.set_text(
                chosen.map_or("Choose a shape, then turn it on the wheel.", |harmony| {
                    harmony_text(harmony).2
                }),
            );
        }
    }

    fn connect(
        &self,
        session: &Rc<RefCell<EditSession>>,
        syncing: &Rc<Cell<bool>>,
        queue_preview: &Rc<dyn Fn()>,
        update_history: &Rc<dyn Fn()>,
    ) {
        let slid: Rc<dyn Fn()> = {
            let (controls, session) = (self.clone(), session.clone());
            let update_history = update_history.clone();
            Rc::new(move || {
                controls.mark(&session.borrow().recipe);
                update_history();
            })
        };
        let assign: [fn(&mut EditRecipe, f32); 2] = [
            |recipe, value| recipe.grading.strength = value,
            |recipe, value| recipe.grading.balance = value,
        ];
        for (scale, assign) in self.scales().zip(assign) {
            connect_scale(
                &scale,
                session.clone(),
                syncing.clone(),
                queue_preview.clone(),
                slid.clone(),
                0.0,
                assign,
            );
        }

        // After a shape button, a drag or a key: the sliders follow.
        let changed: Rc<dyn Fn()> = {
            let (controls, session) = (self.clone(), session.clone());
            let (syncing, queue_preview) = (syncing.clone(), queue_preview.clone());
            let update_history = update_history.clone();
            Rc::new(move || {
                syncing.set(true);
                controls.sync(&session.borrow().recipe);
                syncing.set(false);
                update_history();
                queue_preview();
            })
        };
        for (button, harmony) in self.shapes.iter().zip(Harmony::EACH) {
            let button = button.upgrade().expect("built with the section");
            let (session, changed) = (session.clone(), changed.clone());
            button.connect_clicked(move |_| {
                session
                    .borrow_mut()
                    .mutate(|recipe| recipe.grading.toggle(harmony));
                changed();
            });
        }
        let settled: Rc<dyn Fn()> = {
            let (session, queue_preview) = (session.clone(), queue_preview.clone());
            let update_history = update_history.clone();
            Rc::new(move || {
                update_history();
                if drag_shows_drafts(&session.borrow()) {
                    queue_preview();
                }
            })
        };
        let wheel = self.wheel.upgrade().expect("built with the section");
        self.connect_pointer(&wheel, session, &changed, settled);
        self.connect_keys(&wheel, session.clone(), changed);
    }

    /// The whole drag is one Undo step.
    fn connect_pointer(
        &self,
        wheel: &gtk::DrawingArea,
        session: &Rc<RefCell<EditSession>>,
        changed: &Rc<dyn Fn()>,
        settled: Rc<dyn Fn()>,
    ) {
        use super::continuous_edit::ContinuousEdit;
        let edit = Rc::new(RefCell::new(ContinuousEdit::default()));
        // Where the held dot was; movement is relative to it, so taking a dot
        // off-centre never makes it jump.
        let origin = Rc::new(Cell::new((0.0, 0.0)));
        let drag = gtk::GestureDrag::new();
        drag.set_button(1);
        {
            let (shown, dot) = (self.shown.clone(), self.dot.clone());
            let (session, changed) = (session.clone(), changed.clone());
            let (edit, origin) = (edit.clone(), origin.clone());
            drag.connect_drag_begin(move |gesture, x, y| {
                let Some(area) = gesture.widget() else {
                    return;
                };
                gesture.set_state(gtk::EventSequenceState::Claimed);
                area.grab_focus();
                area.set_cursor_from_name(Some("grabbing"));
                let wheel = GradeWheel::of(area.width(), area.height());
                let grade = shown.get();
                let (nearest, far) = wheel.nearest(grade.shown(), (x, y));
                // With no grade, all three are in the centre.
                let index = if grade.is_neutral() {
                    dot.get()
                } else {
                    nearest
                };
                dot.set(index);
                edit.borrow_mut().press(&mut session.borrow_mut());
                if far <= GRADE_GRAB_RADIUS {
                    origin.set(wheel.to_widget(grade.shown()[index]));
                    area.queue_draw();
                    return;
                }
                origin.set((x, y));
                edit.borrow_mut()
                    .change(&mut session.borrow_mut(), |recipe| {
                        recipe.grading.drag(index, wheel.place_of((x, y)));
                    });
                changed();
            });
        }
        {
            let dot = self.dot.clone();
            let (session, changed) = (session.clone(), changed.clone());
            let edit = edit.clone();
            drag.connect_drag_update(move |gesture, dx, dy| {
                let Some(area) = gesture.widget() else {
                    return;
                };
                if !edit.borrow().held() || (dx == 0.0 && dy == 0.0) {
                    return;
                }
                let wheel = GradeWheel::of(area.width(), area.height());
                let (x, y) = origin.get();
                edit.borrow_mut()
                    .change(&mut session.borrow_mut(), |recipe| {
                        recipe
                            .grading
                            .drag(dot.get(), wheel.place_of((x + dx, y + dy)));
                    });
                changed();
            });
        }
        let settle: Rc<dyn Fn()> = {
            let (session, wheel) = (session.clone(), wheel.downgrade());
            Rc::new(move || {
                if let Some(wheel) = wheel.upgrade() {
                    wheel.set_cursor_from_name(Some("grab"));
                }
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
        wheel.add_controller(drag);
    }

    /// Left and Right turn, Up and Down strengthen and weaken, Page Up and
    /// Page Down choose the dot that Free moves.
    fn connect_keys(
        &self,
        wheel: &gtk::DrawingArea,
        session: Rc<RefCell<EditSession>>,
        changed: Rc<dyn Fn()>,
    ) {
        use gtk::gdk::Key;
        let (shown, dot) = (self.shown.clone(), self.dot.clone());
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |controller, key, _, modifiers| {
            if modifiers
                .intersects(gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::ALT_MASK)
            {
                return glib::Propagation::Proceed;
            }
            let (turn, grow) = match key {
                Key::Left => (GRADE_KEY_STEP.0, 0.0),
                Key::Right => (-GRADE_KEY_STEP.0, 0.0),
                Key::Up => (0.0, GRADE_KEY_STEP.1),
                Key::Down => (0.0, -GRADE_KEY_STEP.1),
                Key::Page_Up | Key::Page_Down => {
                    let step = if key == Key::Page_Up { 1 } else { 2 };
                    dot.set((dot.get() + step) % 3);
                    if let Some(wheel) = controller.widget() {
                        wheel.queue_draw();
                    }
                    return glib::Propagation::Stop;
                }
                _ => return glib::Propagation::Proceed,
            };
            let tint = shown.get().shown()[dot.get()];
            let moved = Tint {
                hue: tint.hue + turn,
                amount: (tint.amount + grow).clamp(0.0, 1.0),
            };
            session
                .borrow_mut()
                .mutate(|recipe| recipe.grading.drag(dot.get(), moved.place()));
            changed();
            glib::Propagation::Stop
        });
        wheel.add_controller(keys);
        // The ring round the chosen dot shows only with keyboard focus.
        wheel.connect_has_focus_notify(|wheel| wheel.queue_draw());
    }
}

/// The colours of the wheel, grey in the centre: `pixels` wide and high.
fn grade_wheel_face(pixels: i32) -> Option<gtk::cairo::ImageSurface> {
    let mut face =
        gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, pixels, pixels).ok()?;
    let stride = face.stride() as usize;
    {
        let mut data = face.data().ok()?;
        let radius = pixels as f32 / 2.0;
        for (y, row) in data.chunks_exact_mut(stride).enumerate() {
            for (x, pixel) in row.chunks_exact_mut(4).take(pixels as usize).enumerate() {
                let place = [
                    (x as f32 + 0.5 - radius) / radius,
                    (radius - y as f32 - 0.5) / radius,
                ];
                let far = place[0].hypot(place[1]);
                let cover = ((1.0 - far) * radius + 0.5).clamp(0.0, 1.0);
                let part = far.min(1.0);
                let colour = full_colour(Tint::at(place).hue)
                    .map(|value| (0.5 + (0.16 + 0.74 * value - 0.5) * part) * cover);
                let [r, g, b, a] =
                    [colour[0], colour[1], colour[2], cover].map(|v| (v * 255.0).round() as u32);
                pixel.copy_from_slice(&(a << 24 | r << 16 | g << 8 | b).to_ne_bytes());
            }
        }
    }
    Some(face)
}

/// Lines from the centre to the dots, or round them for the triangle.
fn grade_lines(cr: &gtk::cairo::Context, centre: (f64, f64), dots: [(f64, f64); 3], round: bool) {
    if round {
        dots.iter().for_each(|&(x, y)| cr.line_to(x, y));
        cr.close_path();
    } else {
        for (x, y) in dots {
            cr.move_to(centre.0, centre.1);
            cr.line_to(x, y);
        }
    }
    let _ = cr.stroke();
}

fn grade_dot(cr: &gtk::cairo::Context, (x, y): (f64, f64), radius: f64, fill: f64, ring: f64) {
    cr.new_path();
    cr.arc(x, y, radius, 0.0, std::f64::consts::TAU);
    cr.set_source_rgb(fill, fill, fill);
    let _ = cr.fill_preserve();
    cr.set_source_rgb(ring, ring, ring);
    cr.set_line_width(radius * 0.28);
    let _ = cr.stroke();
}

fn draw_grade_shape(
    cr: &gtk::cairo::Context,
    wheel: GradeWheel,
    grade: &ColourGrading,
    held: Option<usize>,
) {
    let dots = grade.shown().map(|tint| wheel.to_widget(tint));
    let round = grade.harmony() == Harmony::Triad;
    // White on a dark edge: seen on every colour.
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    cr.set_line_join(gtk::cairo::LineJoin::Round);
    for (width, shade, alpha) in [(4.0, 0.0, 0.35), (2.0, 1.0, 1.0)] {
        cr.set_source_rgba(shade, shade, shade, alpha);
        cr.set_line_width(width);
        grade_lines(cr, wheel.centre, dots, round);
    }
    for (index, (at, (_, fill, ring))) in dots.into_iter().zip(GRADE_TONES).enumerate() {
        grade_dot(cr, at, GRADE_DOT, fill, ring);
        if held == Some(index) {
            cr.new_path();
            cr.arc(at.0, at.1, GRADE_DOT + 3.0, 0.0, std::f64::consts::TAU);
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.5);
            let _ = cr.stroke();
        }
    }
}

/// A shape button's picture: the shape with the midtones at the top.
fn draw_grade_icon(cr: &gtk::cairo::Context, size: f64, harmony: Harmony, ink: &gtk::gdk::RGBA) {
    let wheel = GradeWheel {
        centre: (size / 2.0, size / 2.0),
        radius: size / 2.0 - 1.0,
    };
    let pen = |alpha: f64| {
        let [r, g, b] = [ink.red(), ink.green(), ink.blue()].map(f64::from);
        cr.set_source_rgba(r, g, b, alpha);
    };
    cr.set_line_width(1.0);
    pen(0.4);
    cr.arc(
        wheel.centre.0,
        wheel.centre.1,
        wheel.radius,
        0.0,
        std::f64::consts::TAU,
    );
    let _ = cr.stroke();
    let free =
        [(100.0, 0.7), (215.0, 0.75), (330.0, 0.5)].map(|(hue, amount)| Tint { hue, amount });
    let dots = harmony.tints(90.0).unwrap_or(free).map(|tint| {
        wheel.to_widget(Tint {
            amount: tint.amount * 0.76,
            ..tint
        })
    });
    if harmony != Harmony::Free {
        pen(0.9);
        grade_lines(cr, wheel.centre, dots, harmony == Harmony::Triad);
    }
    for (at, (_, fill, ring)) in dots.into_iter().zip(GRADE_TONES) {
        grade_dot(cr, at, 3.2, fill, ring);
    }
}
