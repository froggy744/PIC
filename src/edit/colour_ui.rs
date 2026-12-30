// Editor fragment included by editor.rs: what the Colour tab holds
// (`ColourPanel`). Adjust has the white balance, Vibrance, Saturation and the
// mixer (`mixer_ui.rs`); Grading has the wheel (`grading_ui.rs`).

/// Library setting: the Colour screen that was open last.
const COLOUR_VIEW_SETTING: &str = "editor-colour-view";
const COLOUR_VIEWS: [&str; 2] = ["adjust", "grading"];
/// The sliders over the mixer: heading, and what the sliders are.
const COLOUR_GROUPS: [(&str, [&str; 2]); 2] = [
    ("White balance", ["temp", "tint"]),
    ("Strength of colour", ["vibrance", "sat"]),
];

struct ColourPanel {
    mixer: MixerControls,
    grading: GradingControls,
    white_balance: WhiteBalanceButtons,
    resets: Vec<SectionReset>,
    /// Adjust and Grading.
    choices: Vec<gtk::ToggleButton>,
}

impl ColourPanel {
    /// Fill `page`, and add its sliders to `sliders`.
    fn new(
        page: &gtk::Box,
        connection: &Rc<RefCell<Connection>>,
        sliders: &mut Vec<(&'static Adjustment, gtk::Scale)>,
    ) -> Self {
        let (segments, choices) = editor_segments(&["Adjust", "Grading"]);
        page.append(&segments);
        let views = gtk::Stack::new();
        views.set_vhomogeneous(false);
        let [adjust, grading_page] = COLOUR_VIEWS.map(|name| {
            let view = gtk::Box::new(gtk::Orientation::Vertical, 10);
            view.set_valign(gtk::Align::Start);
            views.add_named(&view, Some(name));
            view
        });
        page.append(&views);
        connect_views(
            &views,
            &choices,
            COLOUR_VIEWS,
            connection,
            COLOUR_VIEW_SETTING,
        );

        let white_balance = WhiteBalanceButtons::new();
        let mut resets = Vec::new();
        for (heading, keys) in COLOUR_GROUPS {
            let own = keys.map(|key| by_key(key).expect("a Tools slider"));
            let buttons = keys
                .contains(&"temp")
                .then_some(white_balance.root.upcast_ref());
            resets.push(slider_group(&adjust, heading, own.into(), buttons, sliders));
        }

        let reset = SectionReset::new(
            "colour mixer",
            |recipe| !recipe.mixer.is_neutral(),
            |recipe| recipe.mixer = Default::default(),
        );
        editor_section_divider(&adjust);
        let mixer = MixerControls::new(&adjust, &reset);
        resets.push(reset);

        let reset = SectionReset::new(
            "colour grading",
            |recipe| !recipe.grading.is_neutral(),
            |recipe| recipe.grading = Default::default(),
        );
        let grading = GradingControls::new(&grading_page, &reset);
        resets.push(reset);
        Self {
            mixer,
            grading,
            white_balance,
            resets,
            choices,
        }
    }

    /// Mark the screens that hold changes, since only one is seen at a time.
    /// Holds the widgets weakly.
    fn follower(&self) -> impl Fn(&EditRecipe) {
        let choices: Vec<_> = self
            .choices
            .iter()
            .map(|choice| choice.downgrade())
            .collect();
        move |recipe| {
            let graded = !recipe.grading.is_neutral();
            let adjusted = ToolsTab::Colour.changes(recipe) > usize::from(graded);
            for ((choice, name), changed) in choices
                .iter()
                .zip(["Adjust", "Grading"])
                .zip([adjusted, graded])
            {
                let Some(choice) = choice.upgrade() else {
                    return;
                };
                let state = if changed { ", changed" } else { "" };
                choice.update_property(&[gtk::accessible::Property::Label(&format!(
                    "{name}{state}"
                ))]);
                if changed {
                    choice.add_css_class("has-changes");
                } else {
                    choice.remove_css_class("has-changes");
                }
            }
        }
    }
}
