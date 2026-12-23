// Editor fragment included by editor.rs: the Tools page's three tabs with
// their counts and resets (`ToolsTabs`), and what the Light tab holds
// (`LightPanel`): the faders over the histogram or the tone curve, Contrast,
// Fill Light, and what RAW Auto chose. Also the rows and groups all tabs use,
// and the Detail tab (`detail_panel`).

use super::adjustments::by_key;

/// Library settings: the tab and the Light view that were open last.
const TOOLS_TAB_SETTING: &str = "editor-tools-tab";
const LIGHT_VIEW_SETTING: &str = "editor-light-view";

/// The faders, from dark to light, as the histogram behind them runs.
const FADERS: [&str; 5] = ["blacks", "shadows", "exposure", "highlights", "whites"];
/// The Light sliders under the faders and under the curve.
const LIGHT_ROWS: [&str; 2] = ["contrast", "fill"];
/// Height of the faders and of the curve, so switching moves nothing.
const LIGHT_GRAPH_HEIGHT: i32 = 230;
/// RAW Auto's own scale beside a fader: what fills half its height, in EV and
/// for the black point.
const AUTO_FULL_EV: f32 = 2.0;
const AUTO_FULL_BLACK: f32 = 0.2;
/// Between the middle of a fader and the middle of RAW Auto's bar.
const AUTO_BAR_OFFSET: f64 = 13.0;
const AUTO_BAR_WIDTH: f64 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ToolsTab {
    #[default]
    Light,
    Colour,
    Detail,
}

impl ToolsTab {
    const ALL: [Self; 3] = [Self::Light, Self::Colour, Self::Detail];

    /// The page's name, and what the library setting stores.
    fn key(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Colour => "colour",
            Self::Detail => "detail",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Colour => "Colour",
            Self::Detail => "Detail",
        }
    }

    fn sections(self) -> &'static [Section] {
        match self {
            Self::Light => &[Section::Light],
            Self::Colour => &[Section::Colour],
            Self::Detail => &[Section::Presence, Section::Detail, Section::Effects],
        }
    }

    fn sliders(self) -> impl Iterator<Item = &'static Adjustment> {
        self.sections()
            .iter()
            .flat_map(|section| section.adjustments())
    }

    /// How many settings of the tab are not neutral: each slider, each of the
    /// four curves, each colour of the mixer, and the grading, count one.
    /// These are what [`Self::clear`] resets, so 0 means nothing to reset.
    /// RAW Auto is not a slider value and never counts, nor does its strength.
    fn changes(self, recipe: &EditRecipe) -> usize {
        let sliders = self
            .sliders()
            .filter(|own| (own.get)(recipe).abs() >= super::tone::NEUTRAL_EPSILON)
            .count();
        sliders
            + match self {
                Self::Light => CurveChannel::EACH
                    .into_iter()
                    .filter(|channel| !recipe.curves.get(*channel).is_identity())
                    .count(),
                Self::Colour => {
                    let mixed = MixerColour::EACH
                        .into_iter()
                        .chain(MixerColour::NEUTRALS)
                        .filter(|colour| !recipe.mixer.get(*colour).is_neutral())
                        .count();
                    mixed + usize::from(!recipe.grading.is_neutral())
                }
                Self::Detail => 0,
            }
    }

    /// Make this tab neutral. RAW Auto stays: Reset adjustments takes it off.
    fn clear(self, recipe: &mut EditRecipe) {
        for adjustment in self.sliders() {
            (adjustment.set)(recipe, 0.0);
        }
        match self {
            Self::Light => recipe.curves = Default::default(),
            Self::Colour => {
                recipe.mixer = Default::default();
                recipe.grading = Default::default();
            }
            Self::Detail => {}
        }
    }
}

fn save_panel_setting(connection: &Rc<RefCell<Connection>>, key: &str, value: &str) {
    if let Err(error) = crate::db::set_setting(&connection.borrow(), key, value) {
        eprintln!("PIC_EDIT could not save {key}: {error}");
    }
}

fn panel_setting(connection: &Rc<RefCell<Connection>>, key: &str) -> Option<String> {
    crate::db::setting(&connection.borrow(), key).ok().flatten()
}

/// The tabs over the Tools page, a page for each, and the resets under them.
struct ToolsTabs {
    bar: gtk::Box,
    stack: gtk::Stack,
    pages: [gtk::Box; 3],
    footer: gtk::Box,
    reset_tab: gtk::Button,
    reset_all: gtk::Button,
    current: Rc<Cell<ToolsTab>>,
    counts: Rc<Cell<[usize; 3]>>,
    /// Each tab's button and its count.
    tabs: Vec<(gtk::ToggleButton, gtk::Label)>,
}

impl ToolsTabs {
    fn new(connection: &Rc<RefCell<Connection>>, scroll: &gtk::ScrolledWindow) -> Self {
        let saved = panel_setting(connection, TOOLS_TAB_SETTING);
        let first = ToolsTab::ALL
            .into_iter()
            .find(|tab| saved.as_deref() == Some(tab.key()))
            .unwrap_or_default();
        let current = Rc::new(Cell::new(first));
        let counts = Rc::new(Cell::new([0; 3]));

        let stack = gtk::Stack::new();
        // A short tab does not scroll because another one is long.
        stack.add_css_class("tools-pages");
        stack.set_vhomogeneous(false);
        stack.set_hhomogeneous(false);
        let pages = ToolsTab::ALL.map(|tab| {
            let page = gtk::Box::new(gtk::Orientation::Vertical, 10);
            page.set_valign(gtk::Align::Start);
            page.set_margin_top(12);
            page.set_margin_bottom(16);
            page.set_margin_start(16);
            page.set_margin_end(16);
            stack.add_named(&page, Some(tab.key()));
            page
        });
        stack.set_visible_child_name(first.key());

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.set_homogeneous(true);
        bar.set_margin_start(16);
        bar.set_margin_end(16);
        bar.add_css_class("tools-tabs");
        let tabs: Vec<(gtk::ToggleButton, gtk::Label)> = ToolsTab::ALL
            .into_iter()
            .map(|tab| {
                let title = gtk::Label::new(Some(tab.title()));
                let count = gtk::Label::new(None);
                count.set_valign(gtk::Align::Center);
                count.set_margin_bottom(9);
                count.add_css_class("tools-tab-count");
                let face = gtk::Box::new(gtk::Orientation::Horizontal, 5);
                face.append(&title);
                face.append(&count);
                let button = gtk::ToggleButton::new();
                button.set_child(Some(&face));
                button.add_css_class("flat");
                button.add_css_class("tools-tab");
                bar.append(&button);
                (button, count)
            })
            .collect();
        for (button, _) in &tabs[1..] {
            button.set_group(Some(&tabs[0].0));
        }
        let at = ToolsTab::ALL.iter().position(|tab| *tab == first);
        tabs[at.unwrap_or_default()].0.set_active(true);

        let reset_tab = gtk::Button::new();
        let reset_all = gtk::Button::with_label("Reset adjustments");
        reset_all.set_tooltip_text(Some("Reset Light, Colour, Detail and RAW Auto"));
        for button in [&reset_tab, &reset_all] {
            editor_neutral_button(button);
        }
        let buttons = editor_button_group(2, &[&reset_tab, &reset_all]);
        buttons.add_css_class("editor-action-row");
        let footer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        footer.add_css_class("tools-footer");
        footer.append(&buttons);

        let show_reset: Rc<dyn Fn()> = {
            let (button, current, counts) =
                (reset_tab.downgrade(), current.clone(), counts.clone());
            Rc::new(move || {
                if let Some(button) = button.upgrade() {
                    let tab = current.get();
                    button.set_label(&format!("Reset {}", tab.key()));
                    button.set_sensitive(counts.get()[tab as usize] > 0);
                }
            })
        };
        show_reset();
        for ((button, _), tab) in tabs.iter().zip(ToolsTab::ALL) {
            let (stack, scroll) = (stack.downgrade(), scroll.downgrade());
            let (current, connection) = (current.clone(), connection.clone());
            let show_reset = show_reset.clone();
            button.connect_toggled(move |button| {
                if !button.is_active() || current.get() == tab {
                    return;
                }
                current.set(tab);
                if let (Some(stack), Some(scroll)) = (stack.upgrade(), scroll.upgrade()) {
                    stack.set_visible_child_name(tab.key());
                    scroll.vadjustment().set_value(0.0);
                }
                show_reset();
                save_panel_setting(&connection, TOOLS_TAB_SETTING, tab.key());
            });
        }
        Self {
            bar,
            stack,
            pages,
            footer,
            reset_tab,
            reset_all,
            current,
            counts,
            tabs,
        }
    }

    /// Make the counts and the reset follow a recipe. Holds the widgets weakly.
    fn follower(&self) -> impl Fn(&EditRecipe) {
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .map(|(button, count)| (button.downgrade(), count.downgrade()))
            .collect();
        let reset = self.reset_tab.downgrade();
        let (current, counts) = (self.current.clone(), self.counts.clone());
        move |recipe| {
            let now = ToolsTab::ALL.map(|tab| tab.changes(recipe));
            counts.set(now);
            for (((button, label), tab), count) in tabs.iter().zip(ToolsTab::ALL).zip(now) {
                let (Some(button), Some(label)) = (button.upgrade(), label.upgrade()) else {
                    return;
                };
                let (shown, name) = match count {
                    0 => (String::new(), tab.title().to_string()),
                    _ => (
                        count.to_string(),
                        format!("{}, {count} changed", tab.title()),
                    ),
                };
                label.set_text(&shown);
                button.update_property(&[gtk::accessible::Property::Label(&name)]);
            }
            if let Some(reset) = reset.upgrade() {
                reset.set_sensitive(now[current.get() as usize] > 0);
            }
        }
    }
}

/// Two or more choices in one row, one of them on.
fn editor_segments(names: &[&str]) -> (gtk::Box, Vec<gtk::ToggleButton>) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.set_homogeneous(true);
    row.set_valign(gtk::Align::Center);
    row.add_css_class("editor-segments");
    let buttons: Vec<_> = names
        .iter()
        .map(|name| {
            let button = gtk::ToggleButton::with_label(name);
            button.add_css_class("flat");
            row.append(&button);
            button
        })
        .collect();
    for button in &buttons[1..] {
        button.set_group(Some(&buttons[0]));
    }
    (row, buttons)
}

/// Let `choices` show the pages `names` of `views`. The open one is saved under
/// `setting`; `shown` also hears of a change.
fn connect_views(
    views: &gtk::Stack,
    choices: &[gtk::ToggleButton],
    names: [&'static str; 2],
    connection: &Rc<RefCell<Connection>>,
    setting: &'static str,
    shown: impl Fn(&str) + Clone + 'static,
) {
    let saved = panel_setting(connection, setting);
    let open = usize::from(saved.as_deref() == Some(names[1]));
    choices[open].set_active(true);
    views.set_visible_child_name(names[open]);
    for (button, name) in choices.iter().zip(names) {
        let (views, connection) = (views.downgrade(), connection.clone());
        let shown = shown.clone();
        button.connect_toggled(move |button| {
            if !button.is_active() {
                return;
            }
            if let Some(views) = views.upgrade() {
                views.set_visible_child_name(name);
            }
            shown(name);
            save_panel_setting(&connection, setting, name);
        });
    }
}

/// A slider's value in a label, dim while it is 0.
fn show_tools_value(label: &gtk::Label, scale: &gtk::Scale) {
    let text = slider_value_text(2, scale.adjustment().lower() < 0.0);
    let show = move |label: &gtk::Label, value: f64| {
        let text = text(value);
        if text.contains(|c: char| ('1'..='9').contains(&c)) {
            label.remove_css_class("is-zero");
        } else {
            label.add_css_class("is-zero");
        }
        label.set_text(&text.replace('-', "\u{2212}"));
    };
    show(label, scale.value());
    let label = label.clone();
    scale.connect_value_changed(move |scale| show(&label, scale.value()));
}

/// One slider in a row: its name, the slider, its value.
fn tools_row(parent: &gtk::Box, label: &str, min: f64, max: f64, step: f64) -> gtk::Scale {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("edit-adjustment-row");
    row.add_css_class("tools-row");
    let name = gtk::Label::new(Some(label));
    name.set_xalign(0.0);
    name.set_size_request(76, -1);
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.add_css_class("edit-adjustment-scale");
    scale.add_css_class("neutral-slider");
    if min >= 0.0 {
        scale.add_css_class("from-zero");
    }
    scale.update_relation(&[gtk::accessible::Relation::LabelledBy(&[name.upcast_ref()])]);
    let value = gtk::Label::new(None);
    value.set_xalign(1.0);
    value.set_size_request(40, -1);
    value.add_css_class("tools-value");
    show_tools_value(&value, &scale);
    row.append(&name);
    row.append(&scale);
    row.append(&value);
    parent.append(&row);
    scale
}

/// A heading with its reset and, at its end, a button; the group's controls go
/// in the returned box.
fn tools_group(
    parent: &gtk::Box,
    heading: &str,
    reset: &SectionReset,
    action: Option<&gtk::ToggleButton>,
) -> gtk::Box {
    let title = gtk::Label::new(Some(heading));
    title.set_xalign(0.0);
    title.add_css_class("tools-group-title");
    let space = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    space.set_hexpand(true);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.add_css_class("tools-group-heading");
    row.append(&title);
    row.append(&reset.dot);
    row.append(&space);
    row.append(&reset.button);
    if let Some(action) = action {
        row.append(action);
    }
    let group = gtk::Box::new(gtk::Orientation::Vertical, 4);
    group.append(&row);
    parent.append(&group);
    group
}

/// A group of Tools sliders, added to `sliders`. Returns its reset.
fn slider_group(
    parent: &gtk::Box,
    heading: &str,
    own: Vec<&'static Adjustment>,
    action: Option<&gtk::ToggleButton>,
    sliders: &mut Vec<(&'static Adjustment, gtk::Scale)>,
) -> SectionReset {
    let (checked, cleared) = (own.clone(), own.clone());
    let reset = SectionReset::new(
        heading,
        move |recipe| {
            let on = |value: f32| value.abs() >= super::tone::NEUTRAL_EPSILON;
            checked.iter().any(|own| on((own.get)(recipe)))
        },
        move |recipe| cleared.iter().for_each(|own| (own.set)(recipe, 0.0)),
    );
    let group = tools_group(parent, heading, &reset, action);
    for adjustment in own {
        let Adjustment {
            label,
            min,
            max,
            step,
            ..
        } = *adjustment;
        sliders.push((adjustment, tools_row(&group, label, min, max, step)));
    }
    reset
}

/// What the sliders of the Detail tab do, where the name does not say it.
fn detail_hint(key: &str) -> Option<&'static str> {
    Some(match key {
        "texture" => "Brings out or softens medium detail such as bark, fabric and skin",
        "clarity" => "Contrast between neighbouring areas",
        "dehaze" => "Clears mist and haze, or adds it",
        "smooth" => "Smooths noise and fine texture",
        "colournoise" => "Evens out coloured speckles and keeps the detail",
        "rawnoise" => "Cleans the RAW file before anything else is done to it",
        _ => return None,
    })
}

/// Fill the Detail page. Returns the resets of its groups.
fn detail_panel(
    page: &gtk::Box,
    sliders: &mut Vec<(&'static Adjustment, gtk::Scale)>,
) -> Vec<SectionReset> {
    let first = sliders.len();
    let resets = ToolsTab::Detail
        .sections()
        .iter()
        .map(|section| {
            slider_group(
                page,
                section.heading(),
                section.adjustments(),
                None,
                sliders,
            )
        })
        .collect();
    // All sliders start in one line, also after the longest name.
    let names = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
    for (adjustment, scale) in &sliders[first..] {
        let Some(name) = scale.prev_sibling() else {
            continue;
        };
        names.add_widget(&name);
        if let Some(hint) = detail_hint(adjustment.key) {
            name.set_tooltip_text(Some(hint));
            scale.update_property(&[gtk::accessible::Property::Description(hint)]);
        }
    }
    resets
}

/// What RAW Auto does to a fader's tone at its present strength: the text
/// under the fader, and its bar as a share of half the height, up positive.
fn auto_mark(area: &crate::develop::AreaTone, fader: &str) -> Option<(String, f32)> {
    let ev = |value: f32| {
        let value = value * area.strength;
        (auto_number(value), value / AUTO_FULL_EV)
    };
    Some(match fader {
        "blacks" => {
            let black = area.black * area.strength;
            (format!("{:.0}%", black * 100.0), -black / AUTO_FULL_BLACK)
        }
        "shadows" => ev(area.shadows),
        "exposure" => ev(area.exposure),
        "highlights" => ev(-area.highlights),
        _ => return None,
    })
}

/// In tenths, with a real minus sign and no "-0.0".
fn auto_number(value: f32) -> String {
    let tenths = (value * 10.0).round() / 10.0;
    if tenths == 0.0 {
        "0".to_owned()
    } else {
        format!("{tenths:+.1}").replace('-', "\u{2212}")
    }
}

/// One fader's widgets that follow the edit.
struct Fader {
    key: &'static str,
    scale: glib::WeakRef<gtk::Scale>,
    auto: glib::WeakRef<gtk::Label>,
}

struct LightPanel {
    /// RAW Auto's strength, and the row that hides without RAW Auto.
    strength: gtk::Scale,
    auto_row: gtk::Box,
    legend: gtk::Box,
    graph: gtk::DrawingArea,
    /// Where the curve goes (`curve_panel`).
    curve_page: gtk::Box,
    views: gtk::Stack,
    auto: Rc<Cell<Option<crate::develop::AreaTone>>>,
    faders: Rc<Vec<Fader>>,
    /// What RAW Auto did to detail, on the Detail tab.
    detail_note: gtk::Label,
}

impl LightPanel {
    /// Fill the Light page. `sliders` gets its sliders, `detail` RAW Auto's
    /// note about detail.
    fn new(
        page: &gtk::Box,
        detail: &gtk::Box,
        connection: &Rc<RefCell<Connection>>,
        proxy: &ProxyFeed,
        sliders: &mut Vec<(&'static Adjustment, gtk::Scale)>,
    ) -> Self {
        page.add_css_class("tools-light");
        let auto = Rc::new(Cell::new(None::<crate::develop::AreaTone>));

        let auto_row = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let (strength, value) = editor_slider_column(
            &auto_row,
            "Auto, area by area",
            (0.0, 100.0, 1.0),
            100.0,
            |n| format!("{n:.0}%"),
        );
        strength.set_digits(0);
        strength.add_css_class("neutral-slider");
        strength.add_css_class("auto-strength");
        strength.set_tooltip_text(Some("RAW Auto strength"));
        strength.update_property(&[gtk::accessible::Property::Label("RAW Auto strength")]);
        value.add_css_class("editor-auto");
        if let Some(name) = value.prev_sibling() {
            name.add_css_class("editor-auto");
        }
        page.append(&auto_row);

        let legend = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        legend.set_hexpand(true);
        for (class, text) in [("legend-auto", "Auto"), ("legend-you", "You")] {
            let mark = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            mark.set_valign(gtk::Align::Center);
            mark.add_css_class("tools-legend");
            mark.add_css_class(class);
            legend.append(&mark);
            let label = gtk::Label::new(Some(text));
            label.set_margin_end(8);
            label.add_css_class("tools-caption");
            legend.append(&label);
        }
        let (segments, choices) = editor_segments(&["Faders", "Curve"]);
        segments.set_hexpand(true);
        segments.set_halign(gtk::Align::End);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&legend);
        head.append(&segments);
        page.append(&head);

        let views = gtk::Stack::new();
        let faders_page = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let curve_page = gtk::Box::new(gtk::Orientation::Vertical, 10);
        views.add_named(&faders_page, Some("faders"));
        views.add_named(&curve_page, Some("curve"));
        page.append(&views);

        let graph = gtk::DrawingArea::new();
        graph.add_css_class("editor-curve-graph");
        graph.set_content_height(LIGHT_GRAPH_HEIGHT);
        graph.set_hexpand(true);
        let stage = gtk::Overlay::new();
        stage.set_child(Some(&graph));
        let columns = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        columns.set_homogeneous(true);
        let names = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        names.set_homogeneous(true);
        let mut faders = Vec::with_capacity(FADERS.len());
        for key in FADERS {
            let adjustment = by_key(key).expect("a Light slider");
            let scale = gtk::Scale::with_range(
                gtk::Orientation::Vertical,
                adjustment.min,
                adjustment.max,
                adjustment.step,
            );
            scale.set_inverted(true); // Up is more.
            scale.set_draw_value(false);
            scale.set_halign(gtk::Align::Center);
            scale.set_size_request(36, -1);
            scale.set_margin_top(26); // Under the clipping marks.
            scale.set_margin_bottom(8);
            scale.add_css_class("neutral-slider");
            scale.add_css_class("light-fader");
            columns.append(&scale);

            let name = gtk::Label::new(Some(adjustment.label));
            name.add_css_class("fader-name");
            let value = gtk::Label::new(None);
            value.add_css_class("fader-value");
            show_tools_value(&value, &scale);
            let chosen = gtk::Label::new(None);
            chosen.add_css_class("fader-auto");
            chosen.add_css_class("editor-auto");
            let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
            text.append(&name);
            text.append(&value);
            text.append(&chosen);
            names.append(&text);
            scale.update_relation(&[gtk::accessible::Relation::LabelledBy(&[name.upcast_ref()])]);
            faders.push(Fader {
                key,
                scale: scale.downgrade(),
                auto: chosen.downgrade(),
            });
            sliders.push((adjustment, scale));
        }
        stage.add_overlay(&columns);
        add_clipping_corners(&stage, proxy, gtk::Align::Start);
        faders_page.append(&stage);
        faders_page.append(&names);
        let faders = Rc::new(faders);
        {
            let (proxy, faders, auto) = (proxy.clone(), faders.clone(), auto.clone());
            graph.set_draw_func(move |graph, cr, width, height| {
                draw_fader_graph(graph, cr, (width, height), &proxy, &faders, auto.get());
            });
        }
        watch_histogram(&graph, proxy, || {});

        for key in LIGHT_ROWS {
            let adjustment = by_key(key).expect("a Light slider");
            let Adjustment {
                label,
                min,
                max,
                step,
                ..
            } = *adjustment;
            sliders.push((adjustment, tools_row(page, label, min, max, step)));
        }

        let detail_note = gtk::Label::new(None);
        detail_note.set_xalign(0.0);
        detail_note.set_visible(false);
        detail_note.add_css_class("editor-auto");
        detail_note.add_css_class("tools-caption");
        detail_note.set_tooltip_text(Some("What RAW Auto chose for this photo"));
        detail.append(&detail_note);

        connect_views(
            &views,
            &choices,
            ["faders", "curve"],
            connection,
            LIGHT_VIEW_SETTING,
            {
                let (legend, auto) = (legend.downgrade(), auto.clone());
                move |view| {
                    if let Some(legend) = legend.upgrade() {
                        legend.set_visible(auto.get().is_some() && view == "faders");
                    }
                }
            },
        );
        Self {
            strength,
            auto_row,
            legend,
            graph,
            curve_page,
            views,
            auto,
            faders,
            detail_note,
        }
    }

    fn sync(&self, area: Option<&crate::develop::AreaTone>) {
        if let Some(area) = area {
            self.strength.set_value(f64::from(area.strength) * 100.0);
        }
    }

    /// Make RAW Auto's marks follow a recipe. Holds the widgets weakly.
    fn follower(&self) -> impl Fn(&EditRecipe) {
        let (row, legend) = (self.auto_row.downgrade(), self.legend.downgrade());
        let (views, graph) = (self.views.downgrade(), self.graph.downgrade());
        let note = self.detail_note.downgrade();
        let (auto, faders) = (self.auto.clone(), self.faders.clone());
        move |recipe| {
            let area = recipe.area_tone;
            auto.set(area);
            let (Some(row), Some(legend), Some(views), Some(graph), Some(note)) = (
                row.upgrade(),
                legend.upgrade(),
                views.upgrade(),
                graph.upgrade(),
                note.upgrade(),
            ) else {
                return;
            };
            row.set_visible(area.is_some());
            legend.set_visible(
                area.is_some() && views.visible_child_name().as_deref() == Some("faders"),
            );
            for fader in faders.iter() {
                let (Some(scale), Some(label)) = (fader.scale.upgrade(), fader.auto.upgrade())
                else {
                    return;
                };
                let chosen = area
                    .as_ref()
                    .and_then(|area| auto_mark(area, fader.key))
                    .map(|(text, _)| text);
                label.set_visible(area.is_some());
                label.set_text(chosen.as_deref().unwrap_or("\u{2013}"));
                match chosen {
                    Some(text) => {
                        let unit = if fader.key == "blacks" { "" } else { " EV" };
                        let about = format!("RAW Auto adds {text}{unit}");
                        scale.update_property(&[gtk::accessible::Property::Description(&about)]);
                    }
                    None => scale.reset_property(gtk::AccessibleProperty::Description),
                }
            }
            let detail = area.map_or(0.0, |area| area.detail * area.strength * 100.0);
            note.set_visible(detail.round() != 0.0);
            note.set_text(&format!("Auto, area by area: Detail {detail:+.0}%"));
            graph.queue_draw();
        }
    }
}

/// The histogram in one quiet colour, so that no part of it looks like RAW
/// Auto's amber, with a line between the faders and RAW Auto's bars.
fn draw_fader_graph(
    graph: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    (width, height): (i32, i32),
    proxy: &ProxyFeed,
    faders: &[Fader],
    auto: Option<crate::develop::AreaTone>,
) {
    let ink = graph.color();
    let pen = |colour: &gtk::gdk::RGBA, alpha: f64| {
        cr.set_source_rgba(
            f64::from(colour.red()),
            f64::from(colour.green()),
            f64::from(colour.blue()),
            alpha,
        )
    };
    let (w, h) = (f64::from(width), f64::from(height));
    if let Some(frame) = proxy.frame() {
        let [red, green, blue] = frame.histogram.heights();
        cr.move_to(0.0, h);
        for level in 0..256 {
            let tall = f64::from(red[level] + green[level] + blue[level]) / 3.0;
            cr.line_to(level as f64 / 255.0 * w, h - tall * (h - 26.0));
        }
        cr.line_to(w, h);
        cr.close_path();
        pen(&ink, 0.14);
        let _ = cr.fill();
    }
    pen(&ink, 0.08);
    cr.set_line_width(1.0);
    for line in 1..faders.len() {
        let x = (w * line as f64 / faders.len() as f64).round() + 0.5;
        cr.move_to(x, 0.0);
        cr.line_to(x, h);
    }
    let _ = cr.stroke();

    let Some(area) = auto else {
        return;
    };
    for fader in faders {
        let (Some(scale), Some(label)) = (fader.scale.upgrade(), fader.auto.upgrade()) else {
            continue;
        };
        let Some((_, share)) = auto_mark(&area, fader.key).filter(|(_, share)| *share != 0.0)
        else {
            continue;
        };
        let track = scale.range_rect();
        let middle = gtk::graphene::Point::new(
            track.x() as f32 + track.width() as f32 / 2.0,
            track.y() as f32 + track.height() as f32 / 2.0,
        );
        let Some(middle) = scale.compute_point(graph, &middle) else {
            continue;
        };
        let (x, y) = (f64::from(middle.x()), f64::from(middle.y()));
        let half = f64::from(track.height()) / 2.0;
        let tall = f64::from(share.clamp(-1.0, 1.0)) * half;
        pen(&label.color(), 1.0);
        cr.rectangle(
            x + AUTO_BAR_OFFSET - AUTO_BAR_WIDTH / 2.0,
            y - tall.max(0.0),
            AUTO_BAR_WIDTH,
            tall.abs().max(1.0),
        );
        let _ = cr.fill();
    }
}

#[cfg(test)]
mod light_tests {
    use super::*;

    #[test]
    fn a_tab_counts_what_its_reset_clears_and_raw_auto_never_counts() {
        let edit = EditRecipe::decode_for_photo(
            "v=1|rawproc=2|exposure=1|contrast=0.2|temp=0.1|sharpen=0.2|vignette=0.3\
             |curve=0,0;0.5,0.6;1,1|curver=0,0;0.5,0.4;1,1\
             |mixer=0.1,-0.2,0.3;0,0,0;0,0,0;0,0,0;0,0,0;0,0.4,0;0,0,0;0,0,0\
             |grade=tri;0.42;0.44;270,1;30,0.67;150,0.78|area=1,0.6,0.4,1.2,1.3,0.03,0.12",
            true,
        );
        assert!(edit.area_tone.is_some());
        let counts = |edit: &EditRecipe| ToolsTab::ALL.map(|tab| tab.changes(edit));
        assert_eq!(counts(&edit), [4, 4, 2]);
        for (at, tab) in ToolsTab::ALL.into_iter().enumerate() {
            let mut reset = edit.clone();
            tab.clear(&mut reset);
            let mut left = [4, 4, 2];
            left[at] = 0;
            assert_eq!(counts(&reset), left, "{tab:?} resets only itself");
            assert_eq!(reset.area_tone, edit.area_tone);
        }
        let mut only_auto = EditRecipe::default();
        only_auto.area_tone = edit.area_tone;
        assert_eq!(counts(&only_auto), [0, 0, 0]);
    }

    #[test]
    fn every_light_slider_is_on_the_light_tab_once() {
        let mut shown: Vec<_> = FADERS.into_iter().chain(LIGHT_ROWS).collect();
        let mut all: Vec<_> = ToolsTab::Light.sliders().map(|own| own.key).collect();
        shown.sort_unstable();
        all.sort_unstable();
        assert_eq!(shown, all);
    }

    #[test]
    fn auto_marks_fade_with_the_strength() {
        let mut area = crate::develop::AreaTone {
            strength: 1.0,
            exposure: 0.4,
            shadows: 1.2,
            highlights: 1.4,
            black: 0.06,
            detail: 0.12,
        };
        let texts = |area: &crate::develop::AreaTone| {
            FADERS.map(|key| {
                auto_mark(area, key)
                    .map(|(text, _)| text)
                    .unwrap_or_default()
            })
        };
        assert_eq!(texts(&area), ["6%", "+1.2", "+0.4", "\u{2212}1.4", ""]);
        assert!(auto_mark(&area, "highlights").unwrap().1 < 0.0);
        area.strength = 0.5;
        assert_eq!(texts(&area), ["3%", "+0.6", "+0.2", "\u{2212}0.7", ""]);
        area.strength = 0.0;
        assert_eq!(texts(&area), ["0%", "0", "0", "0", ""]);
    }
}
