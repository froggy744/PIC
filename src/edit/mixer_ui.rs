// Editor fragment included by editor.rs: the COLOUR MIXER section of the
// Tools tab. A colour, chosen from the row or picked from the photo, decides
// what the three sliders change.

use super::colour_mixer::{Mix, MixerColour};

/// Label, CSS class of the coloured track, and value.
const MIXER_SLIDERS: [(&str, &str, fn(&mut Mix) -> &mut f32); 3] = [
    ("Hue", "mixer-hue", |mix| &mut mix.hue),
    ("Saturation", "mixer-saturation", |mix| &mut mix.saturation),
    ("Luminance", "mixer-luminance", |mix| &mut mix.luminance),
];

const PICK: &str = "Pick from photo";
const PICKING: &str = "Picking from photo";
const PICKED_GREY: &str = "Grey there, pick a colour";

#[derive(Clone)]
struct MixerControls {
    colour: Rc<Cell<MixerColour>>,
    // Weak: the widgets' own handlers hold these controls.
    /// Each colour's button, and the dot under it.
    swatches: Vec<(glib::WeakRef<gtk::Button>, glib::WeakRef<gtk::Label>)>,
    scales: Vec<glib::WeakRef<gtk::Scale>>,
    /// Holds the sliders; its class paints their tracks in the chosen colour.
    sliders: glib::WeakRef<gtk::Box>,
    title: glib::WeakRef<gtk::Label>,
    reset_colour: glib::WeakRef<gtk::Button>,
    reset_all: glib::WeakRef<gtk::Button>,
    /// The dot beside the section's heading.
    changed: glib::WeakRef<gtk::Label>,
    pick: glib::WeakRef<gtk::ToggleButton>,
    pick_label: glib::WeakRef<gtk::Label>,
}

fn mixer_dot() -> gtk::Label {
    let dot = gtk::Label::new(Some("•"));
    dot.add_css_class("mixer-dot");
    dot.set_accessible_role(gtk::AccessibleRole::Presentation);
    dot
}

fn mixer_reset_button(label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.add_css_class("flat");
    button.add_css_class("editor-link-button");
    button.set_valign(gtk::Align::Center);
    button
}

impl MixerControls {
    /// Build the section at the end of `parent`.
    fn new(parent: &gtk::Box, connection: &Rc<RefCell<Connection>>) -> Self {
        let changed = mixer_dot();
        let reset_all = mixer_reset_button("Reset all");
        reset_all.set_tooltip_text(Some("Reset every colour"));
        let content = editor_collapsible_section_with(
            parent,
            connection,
            "editor-section-mixer",
            "COLOUR MIXER",
            Some((&changed, &reset_all)),
        );

        let pick = gtk::ToggleButton::new();
        editor_neutral_button(&pick);
        pick.add_css_class("mixer-pick");
        pick.set_tooltip_text(Some("Click a colour in the photo to choose it here"));
        let icon = gtk::Image::from_icon_name("color-select-symbolic");
        icon.set_pixel_size(16);
        let pick_label = gtk::Label::new(Some(PICK));
        pick_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let face = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        face.set_halign(gtk::Align::Center);
        face.append(&icon);
        face.append(&pick_label);
        pick.set_child(Some(&face));
        content.append(&pick);

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        row.set_homogeneous(true);
        content.append(&row);
        let swatches = MixerColour::EACH
            .map(|colour| {
                let button = gtk::Button::new();
                button.set_halign(gtk::Align::Center);
                button.add_css_class("mixer-swatch");
                button.add_css_class(&format!("mixer-{}", colour.label().to_lowercase()));
                button.set_tooltip_text(Some(colour.label()));
                let dot = mixer_dot();
                let cell = gtk::Box::new(gtk::Orientation::Vertical, 2);
                cell.append(&button);
                cell.append(&dot);
                row.append(&cell);
                (button.downgrade(), dot.downgrade())
            })
            .to_vec();

        let title = gtk::Label::new(None);
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.add_css_class("mixer-title");
        let reset_colour = mixer_reset_button("");
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        heading.append(&title);
        heading.append(&reset_colour);
        content.append(&heading);

        let sliders = gtk::Box::new(gtk::Orientation::Vertical, 8);
        content.append(&sliders);
        let scales = MIXER_SLIDERS
            .iter()
            .map(|(label, class, _)| {
                let scale = add_slider(&sliders, label, -1.0, 1.0, 0.02, 2);
                scale.add_css_class(class);
                scale.downgrade()
            })
            .collect();
        Self {
            colour: Rc::default(),
            swatches,
            scales,
            sliders: sliders.downgrade(),
            title: title.downgrade(),
            reset_colour: reset_colour.downgrade(),
            reset_all: reset_all.downgrade(),
            changed: changed.downgrade(),
            pick: pick.downgrade(),
            pick_label: pick_label.downgrade(),
        }
    }

    /// Show the chosen colour's values, and a dot on every changed colour.
    /// Call with the editor's `syncing` set.
    fn sync(&self, recipe: &EditRecipe) {
        let mut mix = recipe.mixer.get(self.colour.get());
        for (scale, (_, _, value)) in self.scales.iter().zip(MIXER_SLIDERS) {
            if let Some(scale) = scale.upgrade() {
                scale.set_value(f64::from(*value(&mut mix)));
            }
        }
        self.mark(recipe);
    }

    /// Everything but the sliders' values.
    fn mark(&self, recipe: &EditRecipe) {
        let chosen = self.colour.get();
        let name = chosen.label().to_lowercase();
        if let Some(sliders) = self.sliders.upgrade() {
            sliders.set_css_classes(&[&format!("mixer-of-{name}")]);
        }
        if let Some(title) = self.title.upgrade() {
            title.set_text(&format!("{}s", chosen.label()));
        }
        if let Some(reset) = self.reset_colour.upgrade() {
            reset.set_label(&format!("Reset {name}s"));
            reset.set_sensitive(!recipe.mixer.get(chosen).is_neutral());
        }
        let any = !recipe.mixer.is_neutral();
        if let Some(reset) = self.reset_all.upgrade() {
            reset.set_sensitive(any);
        }
        if let Some(changed) = self.changed.upgrade() {
            changed.set_visible(any);
        }
        for ((button, dot), colour) in self.swatches.iter().zip(MixerColour::EACH) {
            let (Some(button), Some(dot)) = (button.upgrade(), dot.upgrade()) else {
                return;
            };
            set_swatch_selected(&button, colour == chosen);
            let changed = !recipe.mixer.get(colour).is_neutral();
            // Not hidden: the row keeps its height.
            dot.set_opacity(if changed { 1.0 } else { 0.0 });
            let state = if changed { ", changed" } else { "" };
            let name = format!("{}{state}", colour.label());
            button.update_property(&[gtk::accessible::Property::Label(&name)]);
        }
    }

    /// Stop picking from the photo. Returns whether it was on.
    fn stop_picking(&self) -> bool {
        let pick = self.pick.upgrade().filter(|pick| pick.is_active());
        if let Some(pick) = &pick {
            pick.set_active(false);
        }
        pick.is_some()
    }

    fn connect(
        &self,
        session: &Rc<RefCell<EditSession>>,
        syncing: &Rc<Cell<bool>>,
        queue_preview: &Rc<dyn Fn()>,
        update_history: &Rc<dyn Fn()>,
        canvas: &CanvasPick,
        proxy: &super::photo_proxy::ProxyFeed,
    ) {
        for (scale, (_, _, value)) in self.scales.iter().zip(MIXER_SLIDERS) {
            let scale = scale.upgrade().expect("built with the section");
            let colour = self.colour.clone();
            let changed: Rc<dyn Fn()> = {
                let (controls, session) = (self.clone(), session.clone());
                let update_history = update_history.clone();
                Rc::new(move || {
                    controls.mark(&session.borrow().recipe);
                    update_history();
                })
            };
            connect_scale(
                &scale,
                session.clone(),
                syncing.clone(),
                queue_preview.clone(),
                changed,
                0.0,
                move |recipe, amount| *value(recipe.mixer.get_mut(colour.get())) = amount,
            );
        }

        let show: Rc<dyn Fn()> = {
            let (controls, session, syncing) = (self.clone(), session.clone(), syncing.clone());
            Rc::new(move || {
                syncing.set(true);
                controls.sync(&session.borrow().recipe);
                syncing.set(false);
            })
        };
        let choose: Rc<dyn Fn(MixerColour)> = {
            let (chosen, show) = (self.colour.clone(), show.clone());
            Rc::new(move |colour| {
                chosen.set(colour);
                show();
            })
        };
        for ((button, _), colour) in self.swatches.iter().zip(MixerColour::EACH) {
            let choose = choose.clone();
            let button = button.upgrade().expect("built with the section");
            button.connect_clicked(move |_| choose(colour));
        }

        // Each reset is one Undo step.
        let reset: Rc<dyn Fn(&dyn Fn(&mut EditRecipe))> = {
            let session = session.clone();
            let queue_preview = queue_preview.clone();
            let update_history = update_history.clone();
            Rc::new(move |change| {
                session.borrow_mut().mutate(|recipe| change(recipe));
                show();
                update_history();
                queue_preview();
            })
        };
        let reset_all = self.reset_all.upgrade().expect("built with the section");
        reset_all.connect_clicked({
            let reset = reset.clone();
            move |_| reset(&|recipe| recipe.mixer = Default::default())
        });
        let reset_colour = self.reset_colour.upgrade().expect("built with the section");
        let colour = self.colour.clone();
        reset_colour.connect_clicked(move |_| {
            reset(&|recipe| *recipe.mixer.get_mut(colour.get()) = Mix::default());
        });

        let pick = self.pick.upgrade().expect("built with the section");
        let label = self.pick_label.clone();
        let picked: Rc<dyn Fn((f64, f64))> = {
            let (label, proxy) = (label.clone(), proxy.clone());
            Rc::new(move |at| {
                let (label, choose) = (label.clone(), choose.clone());
                proxy.colour_at(at, move |rgb| {
                    let colour = MixerColour::of(rgb);
                    if let Some(colour) = colour {
                        choose(colour);
                    }
                    // Picking may have been turned off since the click.
                    if let Some(label) = label.upgrade().filter(|label| label.text() != PICK) {
                        label.set_text(if colour.is_some() { PICKING } else { PICKED_GREY });
                    }
                });
            })
        };
        let canvas = canvas.clone();
        pick.connect_toggled(move |pick| {
            let on = pick.is_active();
            canvas.set(on.then(|| picked.clone()));
            if let Some(label) = label.upgrade() {
                label.set_text(if on { PICKING } else { PICK });
            }
        });
        // Another tab, a closed section or a closed editor ends it.
        pick.connect_unmap(|pick| pick.set_active(false));
    }
}
