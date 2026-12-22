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

/// Paint the picked colour's dot and slider tracks (`mixer-of-picked`).
fn paint_picked(rgb: [f32; 3]) {
    thread_local!(static PAINT: gtk::CssProvider = {
        let provider = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().expect("the editor is on a display"),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8,
        );
        provider
    });
    let colour = |rgb: [f32; 3]| {
        let [r, g, b] = rgb.map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8);
        format!("rgb({r},{g},{b})")
    };
    let mut css = format!(
        ".pic-editor-panel .mixer-picked {{ background-color: {}; }}\n",
        colour(rgb)
    );
    for ((_, class, _), track) in MIXER_SLIDERS.iter().zip(MixerColour::tracks(rgb)) {
        css += &format!(
            ".pic-editor-panel .mixer-of-picked scale.{class} > trough {{ \
             background-image: linear-gradient(to right, {}); }}\n",
            track.map(colour).join(", ")
        );
    }
    PAINT.with(|paint| paint.load_from_string(&css));
}

/// Where the colour on show comes from.
#[derive(Clone, Copy, Default, PartialEq)]
enum MixerChoice {
    #[default]
    Row,
    Photo,
    /// A black, grey or white from the photo, by name: no slider changes it.
    Grey(&'static str),
}

#[derive(Clone)]
struct MixerControls {
    colour: Rc<Cell<MixerColour>>,
    choice: Rc<Cell<MixerChoice>>,
    // Weak: the widgets' own handlers hold these controls.
    /// Each colour's button, and the dot under it.
    swatches: Vec<(glib::WeakRef<gtk::Button>, glib::WeakRef<gtk::Label>)>,
    scales: Vec<glib::WeakRef<gtk::Scale>>,
    /// Holds the sliders; its class paints their tracks in the chosen colour.
    sliders: glib::WeakRef<gtk::Box>,
    title: glib::WeakRef<gtk::Label>,
    /// Before the title, in exactly the picked colour.
    picked_dot: glib::WeakRef<gtk::Box>,
    reset_colour: glib::WeakRef<gtk::Button>,
    pick: glib::WeakRef<gtk::ToggleButton>,
}

impl MixerControls {
    /// Build the section at the end of `parent`, with `reset` in its heading.
    fn new(
        parent: &gtk::Box,
        connection: &Rc<RefCell<Connection>>,
        reset: &SectionReset,
    ) -> Self {
        let content = editor_collapsible_section_with(
            parent,
            connection,
            "editor-section-mixer",
            "COLOUR MIXER",
            Some(reset),
        );

        let pick = pick_button(PICK, "Click a colour in the photo to choose it here");
        pick.add_css_class("mixer-pick");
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
                let dot = editor_change_dot();
                let cell = gtk::Box::new(gtk::Orientation::Vertical, 2);
                cell.append(&button);
                cell.append(&dot);
                row.append(&cell);
                (button.downgrade(), dot.downgrade())
            })
            .to_vec();

        let picked_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        picked_dot.set_valign(gtk::Align::Center);
        picked_dot.add_css_class("mixer-picked");
        picked_dot.set_tooltip_text(Some("The colour you picked"));
        let title = gtk::Label::new(None);
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.set_wrap(true);
        title.add_css_class("mixer-title");
        let reset_colour = editor_reset_button("");
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        heading.append(&picked_dot);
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
            choice: Rc::default(),
            swatches,
            scales,
            sliders: sliders.downgrade(),
            title: title.downgrade(),
            picked_dot: picked_dot.downgrade(),
            reset_colour: reset_colour.downgrade(),
            pick: pick.downgrade(),
        }
    }

    /// Show the chosen colour's values, and a dot on every changed colour.
    /// Call with the editor's `syncing` set.
    fn sync(&self, recipe: &EditRecipe) {
        let mut mix = match self.choice.get() {
            MixerChoice::Grey(_) => Mix::default(),
            _ => recipe.mixer.get(self.colour.get()),
        };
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
        let choice = self.choice.get();
        let grey = matches!(choice, MixerChoice::Grey(_));
        if let Some(sliders) = self.sliders.upgrade() {
            let of = match choice {
                MixerChoice::Row => &name,
                MixerChoice::Photo => "picked",
                MixerChoice::Grey(_) => "grey",
            };
            sliders.set_css_classes(&[&format!("mixer-of-{of}")]);
            sliders.set_sensitive(!grey);
        }
        if let Some(dot) = self.picked_dot.upgrade() {
            dot.set_visible(choice != MixerChoice::Row);
        }
        if let Some(title) = self.title.upgrade() {
            title.set_text(&match choice {
                MixerChoice::Grey(name) => format!("{name}: no colour to change"),
                _ => format!("{}s", chosen.label()),
            });
        }
        if let Some(reset) = self.reset_colour.upgrade() {
            reset.set_visible(!grey);
            reset.set_label(&format!("Reset {name}s"));
            reset.set_sensitive(!recipe.mixer.get(chosen).is_neutral());
        }
        for ((button, dot), colour) in self.swatches.iter().zip(MixerColour::EACH) {
            let (Some(button), Some(dot)) = (button.upgrade(), dot.upgrade()) else {
                return;
            };
            set_swatch_selected(&button, colour == chosen && !grey);
            let changed = !recipe.mixer.get(colour).is_neutral();
            // Not hidden: the row keeps its height.
            dot.set_opacity(if changed { 1.0 } else { 0.0 });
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
        canvas: &CanvasPick,
        proxy: &ProxyFeed,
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
        // From the row, or as the colour picked from the photo.
        let choose: Rc<dyn Fn(Option<MixerColour>, Option<[f32; 3]>)> = {
            let (chosen, choice) = (self.colour.clone(), self.choice.clone());
            let show = show.clone();
            Rc::new(move |colour, from_photo| {
                if let Some(colour) = colour {
                    chosen.set(colour);
                }
                choice.set(match (colour, from_photo) {
                    (_, None) => MixerChoice::Row,
                    (Some(_), Some(_)) => MixerChoice::Photo,
                    (None, Some(rgb)) => MixerChoice::Grey(MixerColour::grey_name(rgb)),
                });
                if let Some(rgb) = from_photo {
                    paint_picked(rgb);
                }
                show();
            })
        };
        for ((button, _), colour) in self.swatches.iter().zip(MixerColour::EACH) {
            let choose = choose.clone();
            let button = button.upgrade().expect("built with the section");
            button.connect_clicked(move |_| choose(Some(colour), None));
        }

        let reset_colour = self.reset_colour.upgrade().expect("built with the section");
        let (colour, session) = (self.colour.clone(), session.clone());
        let (queue_preview, update_history) = (queue_preview.clone(), update_history.clone());
        reset_colour.connect_clicked(move |_| {
            // One Undo step.
            session
                .borrow_mut()
                .mutate(|recipe| *recipe.mixer.get_mut(colour.get()) = Mix::default());
            show();
            update_history();
            queue_preview();
        });

        let pick = self.pick.upgrade().expect("built with the section");
        let (loupe, proxy) = (canvas.loupe.clone(), proxy.clone());
        canvas.connect(&pick, PICK, "Picking from photo", move |point| {
            let (loupe, choose) = (loupe.clone(), choose.clone());
            proxy.colour_at(PickStage::Mixer, point.at, move |rgb| {
                let colour = MixerColour::of(rgb);
                let name = colour.map(|colour| format!("{}s", colour.label()));
                let name = name.as_deref().unwrap_or(MixerColour::grey_name(rgb));
                loupe.show_colour(rgb, name);
                if point.clicked {
                    choose(colour, Some(rgb));
                }
            });
        });
    }
}
