// Editor fragment included by editor.rs: picking a colour from the photo, for
// the panels that ask for one.

/// A pointer over the photo while a panel picks from it.
#[derive(Clone, Copy)]
struct PickPoint {
    /// From the photo's top left, `0..=1`.
    at: (f64, f64),
    /// A click, not only a pointer passing by.
    clicked: bool,
}

/// Lets a panel pick from the photo. While one does, the loupe follows the
/// pointer, a click goes to the panel, and a drag still pans.
#[derive(Clone)]
struct CanvasPick {
    /// Fills the canvas inside `scroll`; its cursor wins over the pan cursor.
    stage: gtk::Overlay,
    scroll: gtk::ScrolledWindow,
    picture: gtk::Picture,
    dimensions: Rc<Cell<(i32, i32)>>,
    /// Lies over `scroll`, as large as it.
    loupe: ColourLoupe,
    picker: Rc<RefCell<Option<ActivePicker>>>,
}

#[derive(Clone)]
struct ActivePicker {
    button: gtk::ToggleButton,
    picked: Rc<dyn Fn(PickPoint)>,
}

impl ActivePicker {
    /// Turn the active picker off. Returns whether one was on.
    fn stop(picker: &RefCell<Option<Self>>) -> bool {
        let active = picker.borrow().clone();
        if let Some(active) = &active {
            active.button.set_active(false);
        }
        active.is_some()
    }
}

/// A button that starts picking; see [`CanvasPick::connect`].
fn pick_button(label: &str, tooltip: &str) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::new();
    editor_neutral_button(&button);
    button.add_css_class("editor-pick-button");
    button.set_tooltip_text(Some(tooltip));
    let icon = gtk::Image::from_icon_name("color-select-symbolic");
    icon.set_pixel_size(16);
    let label = gtk::Label::new(Some(label));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let face = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    face.set_halign(gtk::Align::Center);
    face.append(&icon);
    face.append(&label);
    button.set_child(Some(&face));
    button
}

impl CanvasPick {
    /// A press that moves less than this is a click.
    const CLICK: f64 = 6.0;

    fn new(
        stage: &gtk::Overlay,
        scroll: &gtk::ScrolledWindow,
        picture: &gtk::Picture,
        dimensions: &Rc<Cell<(i32, i32)>>,
    ) -> Self {
        let pick = Self {
            stage: stage.clone(),
            scroll: scroll.clone(),
            picture: picture.clone(),
            dimensions: dimensions.clone(),
            loupe: ColourLoupe::new(),
            picker: Rc::default(),
        };
        let motion = gtk::EventControllerMotion::new();
        motion.set_propagation_phase(gtk::PropagationPhase::Capture);
        // `scroll` owns this handler: hold only the parts below it weakly.
        let hover = {
            let (stage, scroll) = (stage.downgrade(), scroll.downgrade());
            let (picture, loupe) = (picture.downgrade(), pick.loupe.downgrade());
            let (dimensions, picker) = (dimensions.clone(), pick.picker.clone());
            move |x: f64, y: f64| {
                let pick = Self {
                    stage: stage.upgrade()?,
                    scroll: scroll.upgrade()?,
                    picture: picture.upgrade()?,
                    dimensions: dimensions.clone(),
                    loupe: loupe.upgrade()?,
                    picker: picker.clone(),
                };
                pick.pointer((x, y), false);
                Some(())
            }
        };
        let enter = hover.clone();
        motion.connect_enter(move |_, x, y| {
            enter(x, y);
        });
        motion.connect_motion(move |_, x, y| {
            hover(x, y);
        });
        let loupe = pick.loupe.downgrade();
        motion.connect_leave(move |_| {
            if let Some(loupe) = loupe.upgrade() {
                loupe.move_to(None);
            }
        });
        scroll.add_controller(motion);

        let right_click = gtk::GestureClick::new();
        right_click.set_button(3);
        right_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let picker = pick.picker.clone();
        right_click.connect_pressed(move |click, _, _, _| {
            if ActivePicker::stop(&picker) {
                click.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        scroll.add_controller(right_click);
        pick
    }

    fn is_on(&self) -> bool {
        self.picker.borrow().is_some()
    }

    /// While `button` (from [`pick_button`]) is on, `picked` gets the pointer
    /// over the photo. Turning one button on turns the last one off, and so do
    /// a right-click on the photo, another tab, a closed section and a closed editor. The button says
    /// `idle` or `picking`.
    fn connect(
        &self,
        button: &gtk::ToggleButton,
        idle: &'static str,
        picking: &'static str,
        picked: impl Fn(PickPoint) + 'static,
    ) {
        let picked: Rc<dyn Fn(PickPoint)> = Rc::new(picked);
        let pick = self.clone();
        button.connect_toggled(move |button| {
            let on = button.is_active();
            let label = button.child().and_then(|face| face.last_child());
            if let Some(label) = label.and_downcast::<gtk::Label>() {
                label.set_text(if on { picking } else { idle });
            }
            let next = on.then(|| ActivePicker {
                button: button.clone(),
                picked: picked.clone(),
            });
            let current = pick.picker.borrow().clone();
            let other = current.filter(|current| current.button != *button);
            if !on && other.is_some() {
                return; // The other button took over.
            }
            pick.picker.replace(next);
            pick.loupe.move_to(None);
            pick.stage
                .set_cursor_from_name(on.then_some("crosshair"));
            if let Some(other) = other {
                other.button.set_active(false);
            }
        });
        button.connect_unmap(|button| button.set_active(false));
    }

    /// Stop picking. Returns whether something was.
    fn stop(&self) -> bool {
        ActivePicker::stop(&self.picker)
    }

    /// The pointer is at `x`, `y` in the canvas's viewport.
    fn pointer(&self, (x, y): (f64, f64), clicked: bool) {
        let Some(picker) = self.picker.borrow().clone() else {
            return;
        };
        let at = self.photo_point(x, y);
        self.loupe.move_to(at.map(|_| (x, y)));
        if let Some(at) = at {
            (picker.picked)(PickPoint { at, clicked });
        }
    }

    /// A press at `start` in the canvas's viewport ended after `dx`, `dy`.
    fn released(&self, start: (f64, f64), dx: f64, dy: f64) {
        if dx.hypot(dy) < Self::CLICK {
            self.pointer(start, true);
        }
    }

    fn photo_point(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let bounds = self.picture.compute_bounds(&self.scroll)?;
        let (width, height) = self.dimensions.get();
        let (left, top, width, height) = fit_photo_rect(
            f64::from(bounds.width()),
            f64::from(bounds.height()),
            f64::from(width),
            f64::from(height),
        );
        let (left, top) = (left + f64::from(bounds.x()), top + f64::from(bounds.y()));
        // `bounds` already holds the scroll position.
        normalized_image_point(x, y, left, top, width, height, 0.0, 0.0)
    }
}
