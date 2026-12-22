// Editor fragment included by editor.rs: the COLOUR MIXER section of the
// Tools tab. Eight colour buttons choose what the three sliders change.

use super::colour_mixer::{Mix, MixerColour};

const MIXER_SLIDERS: [(&str, fn(&mut Mix) -> &mut f32); 3] = [
    ("Hue", |mix| &mut mix.hue),
    ("Saturation", |mix| &mut mix.saturation),
    ("Luminance", |mix| &mut mix.luminance),
];

#[derive(Clone)]
struct MixerControls {
    colour: Rc<Cell<MixerColour>>,
    // Weak: the widgets' own handlers hold these controls.
    buttons: Vec<glib::WeakRef<gtk::Button>>,
    scales: Vec<glib::WeakRef<gtk::Scale>>,
    /// Names the chosen colour: the sliders do nothing to a photo without it.
    hint: glib::WeakRef<gtk::Label>,
}

impl MixerControls {
    /// Build the section's controls in `content`.
    fn new(content: &gtk::Box, slider_pair: impl Fn(&gtk::Box) -> gtk::Box) -> Self {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        row.set_homogeneous(true);
        content.append(&row);
        let buttons = MixerColour::EACH
            .map(|colour| {
                let button = gtk::Button::new();
                button.set_size_request(0, 28);
                button.add_css_class("text-colour-swatch");
                button.add_css_class(&format!("mixer-{}", colour.label().to_lowercase()));
                button.set_tooltip_text(Some(colour.label()));
                row.append(&button);
                button.downgrade()
            })
            .to_vec();
        let hint = gtk::Label::new(None);
        hint.set_xalign(0.0);
        hint.set_wrap(true);
        hint.add_css_class("editor-clipping");
        content.append(&hint);
        let pair = slider_pair(content);
        let scales = MIXER_SLIDERS
            .iter()
            .enumerate()
            .map(|(index, (label, _))| {
                // Hue and Saturation side by side, Luminance under them.
                let parent = if index < 2 { &pair } else { content };
                add_slider(parent, label, -1.0, 1.0, 0.02, 2).downgrade()
            })
            .collect();
        Self {
            colour: Rc::default(),
            buttons,
            scales,
            hint: hint.downgrade(),
        }
    }

    /// Show the chosen colour's values, and a dot on every changed colour.
    /// Call with the editor's `syncing` set.
    fn sync(&self, recipe: &EditRecipe) {
        let mut mix = recipe.mixer.get(self.colour.get());
        for (scale, (_, value)) in self.scales.iter().zip(MIXER_SLIDERS) {
            if let Some(scale) = scale.upgrade() {
                scale.set_value(f64::from(*value(&mut mix)));
            }
        }
        self.mark(recipe);
    }

    fn mark(&self, recipe: &EditRecipe) {
        if let Some(hint) = self.hint.upgrade() {
            let colour = self.colour.get().label().to_lowercase();
            hint.set_text(&format!("Changes only the {colour}s in the photo"));
        }
        for (button, colour) in self.buttons.iter().zip(MixerColour::EACH) {
            let Some(button) = button.upgrade() else {
                return;
            };
            set_swatch_selected(&button, colour == self.colour.get());
            let changed = !recipe.mixer.get(colour).is_neutral();
            button.set_label(if changed { "•" } else { "" });
            let state = if changed { ", changed" } else { "" };
            let name = format!("{}{state}", colour.label());
            button.update_property(&[gtk::accessible::Property::Label(&name)]);
        }
    }

    fn connect(
        &self,
        session: &Rc<RefCell<EditSession>>,
        syncing: &Rc<Cell<bool>>,
        queue_preview: &Rc<dyn Fn()>,
        update_history: &Rc<dyn Fn()>,
    ) {
        for (scale, (_, value)) in self.scales.iter().zip(MIXER_SLIDERS) {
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
        for (button, colour) in self.buttons.iter().zip(MixerColour::EACH) {
            let button = button.upgrade().expect("built with the section");
            let controls = self.clone();
            let session = session.clone();
            let syncing = syncing.clone();
            button.connect_clicked(move |_| {
                controls.colour.set(colour);
                syncing.set(true);
                controls.sync(&session.borrow().recipe);
                syncing.set(false);
            });
        }
    }
}
