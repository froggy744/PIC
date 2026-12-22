// Editor fragment included by editor.rs: the COLOUR MIXER section of the
// Tools tab. A colour, chosen from the row or picked from the photo, decides
// what the three sliders change.

use super::colour_mixer::{Mix, MixerColour};

/// A slider: its label, the CSS class of its track, its lowest value, and what
/// it changes.
type MixerSlider = (&'static str, &'static str, f64, fn(&mut Mix) -> &mut f32);

const COLOUR_SLIDERS: [MixerSlider; 3] = [
    ("Hue", "mixer-hue", -1.0, |mix| &mut mix.hue),
    ("Saturation", "mixer-saturation", -1.0, |mix| {
        &mut mix.saturation
    }),
    ("Luminance", "mixer-luminance", -1.0, |mix| {
        &mut mix.luminance
    }),
];
/// For blacks, greys and whites: they have no colour, so one is added.
const NEUTRAL_SLIDERS: [MixerSlider; 3] = [
    ("Colour", "mixer-tint", -1.0, |mix| &mut mix.hue),
    ("Amount", "mixer-amount", 0.0, |mix| &mut mix.saturation),
    ("Luminance", "mixer-light", -1.0, |mix| &mut mix.luminance),
];
/// Choosing a tint while its amount is 0 gives it this much, or nothing would
/// be seen to happen.
const FIRST_AMOUNT: f32 = 0.4;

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
    for ((_, class, ..), track) in COLOUR_SLIDERS.iter().zip(MixerColour::tracks(rgb)) {
        css += &format!(
            ".pic-editor-panel .mixer-of-picked scale.{class} > trough {{ \
             background-image: linear-gradient(to right, {}); }}\n",
            track.map(colour).join(", ")
        );
    }
    PAINT.with(|paint| paint.load_from_string(&css));
}

#[derive(Clone)]
struct MixerControls {
    colour: Rc<Cell<MixerColour>>,
    /// The colour came from the photo, not from the row.
    picked: Rc<Cell<bool>>,
    // Weak: the widgets' own handlers hold these controls.
    /// Each colour's button, and the dot under it.
    swatches: Vec<(glib::WeakRef<gtk::Button>, glib::WeakRef<gtk::Label>)>,
    /// [`COLOUR_SLIDERS`], then [`NEUTRAL_SLIDERS`].
    scales: Vec<glib::WeakRef<gtk::Scale>>,
    /// Holds the colour sliders; its class paints their tracks in the chosen
    /// colour.
    colour_sliders: glib::WeakRef<gtk::Box>,
    neutral_sliders: glib::WeakRef<gtk::Box>,
    title: glib::WeakRef<gtk::Label>,
    /// Before the title, in exactly the picked colour.
    picked_dot: glib::WeakRef<gtk::Box>,
    reset_colour: glib::WeakRef<gtk::Button>,
    pick: glib::WeakRef<gtk::ToggleButton>,
}

impl MixerControls {
    /// Build the section at the end of `parent`, with `reset` in its heading.
    fn new(parent: &gtk::Box, connection: &Rc<RefCell<Connection>>, reset: &SectionReset) -> Self {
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
            .iter()
            .chain(&MixerColour::NEUTRALS)
            .map(|colour| {
                let button = gtk::Button::new();
                button.set_halign(gtk::Align::Center);
                button.add_css_class("mixer-swatch");
                button.add_css_class(&format!("mixer-{}", colour.label().to_lowercase()));
                button.set_tooltip_text(Some(&format!("{}s", colour.label())));
                let dot = editor_change_dot();
                let cell = gtk::Box::new(gtk::Orientation::Vertical, 2);
                cell.append(&button);
                cell.append(&dot);
                row.append(&cell);
                (button.downgrade(), dot.downgrade())
            })
            .collect();

        let picked_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        picked_dot.set_valign(gtk::Align::Center);
        picked_dot.add_css_class("mixer-picked");
        picked_dot.set_tooltip_text(Some("The colour you picked"));
        let title = gtk::Label::new(None);
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.add_css_class("mixer-title");
        let reset_colour = editor_reset_button("");
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        heading.append(&picked_dot);
        heading.append(&title);
        heading.append(&reset_colour);
        content.append(&heading);

        let build = |table: &[MixerSlider]| {
            let sliders = gtk::Box::new(gtk::Orientation::Vertical, 8);
            content.append(&sliders);
            let scales: Vec<_> = table
                .iter()
                .map(|(label, class, min, _)| {
                    let scale = add_slider(&sliders, label, *min, 1.0, 0.02, 2);
                    scale.add_css_class(class);
                    scale.downgrade()
                })
                .collect();
            (sliders.downgrade(), scales)
        };
        let (colour_sliders, mut scales) = build(&COLOUR_SLIDERS);
        let (neutral_sliders, neutral_scales) = build(&NEUTRAL_SLIDERS);
        scales.extend(neutral_scales);
        Self {
            colour: Rc::default(),
            picked: Rc::default(),
            swatches,
            scales,
            colour_sliders,
            neutral_sliders,
            title: title.downgrade(),
            picked_dot: picked_dot.downgrade(),
            reset_colour: reset_colour.downgrade(),
            pick: pick.downgrade(),
        }
    }

    fn sliders(&self) -> impl Iterator<Item = (Option<gtk::Scale>, MixerSlider, bool)> + '_ {
        let tables = COLOUR_SLIDERS.into_iter().chain(NEUTRAL_SLIDERS);
        let scales = self.scales.iter().zip(tables).enumerate();
        scales.map(|(i, (scale, slider))| (scale.upgrade(), slider, i >= COLOUR_SLIDERS.len()))
    }

    /// Show the chosen colour's values, and a dot on every changed colour.
    /// Call with the editor's `syncing` set.
    fn sync(&self, recipe: &EditRecipe) {
        let chosen = self.colour.get();
        let mut mix = recipe.mixer.get(chosen);
        for (scale, (.., value), neutral) in self.sliders() {
            if let Some(scale) = scale.filter(|_| neutral == chosen.is_neutral()) {
                scale.set_value(f64::from(*value(&mut mix)));
            }
        }
        self.mark(recipe);
    }

    /// Everything but the sliders' values.
    fn mark(&self, recipe: &EditRecipe) {
        let chosen = self.colour.get();
        let name = chosen.label().to_lowercase();
        let picked = self.picked.get();
        if let Some(sliders) = self.colour_sliders.upgrade() {
            let of = if picked { "picked" } else { &name };
            sliders.set_css_classes(&[&format!("mixer-of-{of}")]);
            sliders.set_visible(!chosen.is_neutral());
        }
        if let Some(sliders) = self.neutral_sliders.upgrade() {
            sliders.set_visible(chosen.is_neutral());
        }
        if let Some(dot) = self.picked_dot.upgrade() {
            dot.set_visible(picked);
        }
        if let Some(title) = self.title.upgrade() {
            title.set_text(&format!("{}s", chosen.label()));
        }
        if let Some(reset) = self.reset_colour.upgrade() {
            reset.set_label(&format!("Reset {name}s"));
            reset.set_sensitive(!recipe.mixer.get(chosen).is_neutral());
        }
        let colours = MixerColour::EACH.into_iter().chain(MixerColour::NEUTRALS);
        for ((button, dot), colour) in self.swatches.iter().zip(colours) {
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

    fn connect(
        &self,
        session: &Rc<RefCell<EditSession>>,
        syncing: &Rc<Cell<bool>>,
        queue_preview: &Rc<dyn Fn()>,
        update_history: &Rc<dyn Fn()>,
        canvas: &CanvasPick,
        proxy: &ProxyFeed,
    ) {
        for (scale, (_, class, _, value), _) in self.sliders() {
            let scale = scale.expect("built with the section");
            let colour = self.colour.clone();
            let is_tint = class == "mixer-tint";
            let changed: Rc<dyn Fn()> = {
                let (controls, session) = (self.clone(), session.clone());
                let (update_history, syncing) = (update_history.clone(), syncing.clone());
                Rc::new(move || {
                    if is_tint {
                        // Its first move also moved Amount.
                        syncing.set(true);
                        controls.sync(&session.borrow().recipe);
                        syncing.set(false);
                    } else {
                        controls.mark(&session.borrow().recipe);
                    }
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
                move |recipe, amount| {
                    let mix = recipe.mixer.get_mut(colour.get());
                    *value(mix) = amount;
                    if is_tint && mix.saturation <= 0.0 {
                        mix.saturation = FIRST_AMOUNT;
                    }
                },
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
        let choose: Rc<dyn Fn(MixerColour, Option<[f32; 3]>)> = {
            let (chosen, picked) = (self.colour.clone(), self.picked.clone());
            let show = show.clone();
            Rc::new(move |colour, from_photo| {
                chosen.set(colour);
                picked.set(from_photo.is_some());
                if let Some(rgb) = from_photo {
                    paint_picked(rgb);
                }
                show();
            })
        };
        let colours = MixerColour::EACH.into_iter().chain(MixerColour::NEUTRALS);
        for ((button, _), colour) in self.swatches.iter().zip(colours) {
            let choose = choose.clone();
            let button = button.upgrade().expect("built with the section");
            button.connect_clicked(move |_| choose(colour, None));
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
                loupe.show_colour(rgb, &format!("{}s", colour.label()));
                if point.clicked {
                    choose(colour, Some(rgb));
                }
            });
        });
    }
}
