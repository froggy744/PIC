#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FilterTileEffect {
    Preset(FilterPreset),
    BlackWhite,
    Sepia,
}

impl FilterTileEffect {
    fn sections() -> Vec<(&'static str, Vec<Self>)> {
        vec![
            ("ORIGINAL", vec![Self::Preset(FilterPreset::None)]),
            (
                "COLOUR",
                vec![
                    Self::Preset(FilterPreset::Wow),
                    Self::Preset(FilterPreset::Clarendon),
                    Self::Preset(FilterPreset::Juno),
                    Self::Preset(FilterPreset::Cinematic),
                    Self::Preset(FilterPreset::CoolNordic),
                    Self::Preset(FilterPreset::LowKey),
                    Self::Preset(FilterPreset::Twilight),
                ],
            ),
            (
                "FILM & VINTAGE",
                vec![
                    Self::Preset(FilterPreset::Gingham),
                    Self::Preset(FilterPreset::Kodachrome),
                    Self::Preset(FilterPreset::DisposableFilm),
                    Self::Preset(FilterPreset::DigicamFlash),
                    Self::Preset(FilterPreset::OldPhoto),
                    Self::Preset(FilterPreset::CrossProcess),
                    Self::Preset(FilterPreset::BleachBypass),
                    Self::Preset(FilterPreset::RoseFade),
                    Self::Sepia,
                ],
            ),
            (
                "BLACK & WHITE",
                vec![Self::BlackWhite, Self::Preset(FilterPreset::Noir)],
            ),
            (
                "CREATIVE",
                vec![
                    Self::Preset(FilterPreset::PencilSketch),
                    Self::Preset(FilterPreset::DreamGlow),
                    Self::Preset(FilterPreset::Newspaper),
                    Self::Preset(FilterPreset::Duotone),
                    Self::Preset(FilterPreset::PopColour),
                    Self::Preset(FilterPreset::NeonGradient),
                    Self::Preset(FilterPreset::Posterize),
                    Self::Preset(FilterPreset::Solarize),
                ],
            ),
        ]
    }

    fn all() -> Vec<Self> {
        Self::sections()
            .into_iter()
            .flat_map(|(_, effects)| effects)
            .collect()
    }

    fn label(self) -> &'static str {
        match self {
            Self::Preset(FilterPreset::None) => "Original",
            Self::Preset(preset) => preset.label(),
            Self::BlackWhite => "B&W",
            Self::Sepia => "Sepia",
        }
    }

    fn recipe(self, base: &EditRecipe) -> EditRecipe {
        let mut recipe = base.clone();
        // The picker is a catalogue of recognisable full-strength looks.
        // Otherwise setting Amount to 0% makes every preview tile look
        // identical, even though choosing a filter remains possible.
        recipe.filter_amount = 1.0;
        recipe.filter = FilterPreset::None;
        recipe.black_white = false;
        recipe.sepia = false;
        match self {
            Self::Preset(preset) => recipe.filter = preset,
            Self::BlackWhite => recipe.black_white = true,
            Self::Sepia => recipe.sepia = true,
        }
        recipe
    }
}

type FilterThumbnailPixels = (u32, u32, Vec<u8>);

fn render_filter_thumbnails(
    path: &str,
    rotation: i32,
    recipe: &EditRecipe,
) -> anyhow::Result<Vec<FilterThumbnailPixels>> {
    // Decode at twice the square on-screen preview size. The widget's fixed
    // size_request (FILTER_TILE_PREVIEW_*) owns the tile's natural size, so the
    // larger decode cannot inflate the grid; ContentFit::Cover then minifies
    // the texture ~2:1 with the GPU's mipmapped filtering.
    let base = super::render::decode_edit_base(
        path,
        rotation,
        recipe,
        (FILTER_TILE_PREVIEW_WIDTH.max(1) as u32) * FILTER_TILE_SUPERSAMPLE,
        (FILTER_TILE_PREVIEW_HEIGHT.max(1) as u32) * FILTER_TILE_SUPERSAMPLE,
    )?;
    let recipe = &base.display_recipe(recipe);
    let base = base.image;
    Ok(FilterTileEffect::all()
        .into_iter()
        .map(|effect| {
            let image = super::render::apply_recipe(base.clone(), &effect.recipe(recipe));
            let image = cover_crop_to_tile_size(image);
            (image.width(), image.height(), image.into_raw())
        })
        .collect())
}

// Center-crop to the tile preview's aspect ratio and downscale to its exact
// size — the same aspect-fill result ContentFit::Cover produces on the GPU,
// but resampled in one averaging step from a supersampled source instead of
// being displayed from a 1x texture.
fn cover_crop_to_tile_size(image: image::RgbaImage) -> image::RgbaImage {
    use image::imageops::FilterType;

    let target_ratio = FILTER_TILE_PREVIEW_WIDTH as f64 / FILTER_TILE_PREVIEW_HEIGHT as f64;
    let ratio = image.width() as f64 / image.height() as f64;
    let cropped = if ratio > target_ratio {
        let new_width =
            ((image.height() as f64 * target_ratio).round() as u32).clamp(1, image.width());
        let x = (image.width() - new_width) / 2;
        image::imageops::crop_imm(&image, x, 0, new_width, image.height()).to_image()
    } else {
        let new_height =
            ((image.width() as f64 / target_ratio).round() as u32).clamp(1, image.height());
        let y = (image.height() - new_height) / 2;
        image::imageops::crop_imm(&image, 0, y, image.width(), new_height).to_image()
    };
    image::imageops::resize(
        &cropped,
        FILTER_TILE_PREVIEW_WIDTH.max(1) as u32,
        FILTER_TILE_PREVIEW_HEIGHT.max(1) as u32,
        FilterType::Triangle,
    )
}

#[derive(Clone)]
struct Controls {
    /// A RAW photo, which alone has RAW Noise Reduction.
    is_raw: bool,
    straighten: gtk::Scale,
    /// The Tools tab's sliders, in panel order.
    adjustments: Vec<(&'static Adjustment, gtk::Scale)>,
    mixer: MixerControls,
    auto_contrast: gtk::ToggleButton,
    auto_color: gtk::ToggleButton,
    auto_brightness: gtk::ToggleButton,
    auto_enhance: gtk::ToggleButton,
    filter_amount: gtk::Scale,
    /// RAW Auto's strength; its row shows only while the edit has one.
    auto_strength: gtk::Scale,
    auto_strength_row: gtk::Box,
    black_white: gtk::ToggleButton,
    sepia: gtk::ToggleButton,
    filters: Vec<(FilterPreset, gtk::ToggleButton)>,
}

impl Controls {
    fn sync(&self, recipe: &EditRecipe) {
        self.straighten.set_value(recipe.straighten as f64);
        for (adjustment, scale) in &self.adjustments {
            scale.set_value((adjustment.get)(recipe) as f64);
            if adjustment.key == "rawnoise" {
                if let Some(row) = scale.parent() {
                    row.set_visible(recipe.scene2_settings(self.is_raw).is_some());
                }
            }
        }
        self.mixer.sync(recipe);
        self.auto_contrast.set_active(recipe.auto_contrast);
        self.auto_color.set_active(recipe.auto_color);
        self.auto_brightness.set_active(recipe.auto_brightness);
        self.auto_enhance.set_active(recipe.auto_enhance);
        self.filter_amount
            .set_value((recipe.filter_amount * 100.0) as f64);
        self.filter_amount
            .set_sensitive(recipe.has_adjustable_effect());
        self.auto_strength_row
            .set_visible(recipe.area_tone.is_some());
        if let Some(area) = &recipe.area_tone {
            self.auto_strength
                .set_value(f64::from(area.strength) * 100.0);
        }
        self.black_white.set_active(recipe.black_white);
        self.sepia.set_active(recipe.sepia);
        for (preset, button) in &self.filters {
            button.set_active(recipe.filter == *preset);
        }
    }
}

const FILTER_TILE_WIDTH: i32 = 88;
#[cfg(test)]
const FILTER_TILE_MIN_WIDTH: i32 = FILTER_TILE_WIDTH;
const FILTER_TILE_PREVIEW_WIDTH: i32 = FILTER_TILE_WIDTH - 4;
const FILTER_TILE_PREVIEW_HEIGHT: i32 = FILTER_TILE_PREVIEW_WIDTH;
// Tile previews decode at this multiple of their on-screen size and are then
// CPU-downscaled to the exact tile box; see render_filter_thumbnails.
const FILTER_TILE_SUPERSAMPLE: u32 = 2;

/// CPU thumbnail renderer is used only in CPU mode or when the GPU tile
/// renderer cannot initialize. In GPU mode normal tiles use shader GLAreas.
fn queue_cpu_filter_thumbnails(
    path: String,
    rotation: i32,
    recipe: EditRecipe,
    pictures: Vec<gtk::Picture>,
) {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(render_filter_thumbnails(&path, rotation, &recipe));
    });
    glib::timeout_add_local(Duration::from_millis(25), move || {
        match receiver.try_recv() {
            Ok(Ok(thumbnails)) => {
                for (picture, (width, height, pixels)) in pictures.iter().zip(thumbnails) {
                    let bytes = glib::Bytes::from_owned(pixels);
                    let texture = gtk::gdk::MemoryTexture::new(
                        width as i32,
                        height as i32,
                        gtk::gdk::MemoryFormat::R8g8b8a8,
                        &bytes,
                        width as usize * 4,
                    );
                    picture.set_paintable(Some(&texture));
                }
                glib::ControlFlow::Break
            }
            Ok(Err(error)) => {
                eprintln!("PIC_EDIT_FILTERS CPU thumbnail error: {error}");
                glib::ControlFlow::Break
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
        }
    });
}

fn filter_grid() -> gtk::FlowBox {
    let grid = gtk::FlowBox::new();
    grid.set_row_spacing(10);
    grid.set_column_spacing(6);
    grid.set_homogeneous(true);
    grid.set_min_children_per_line(1);
    grid.set_max_children_per_line(5);
    grid.set_selection_mode(gtk::SelectionMode::None);
    grid.add_css_class("filter-grid");
    grid
}

fn filter_tile(
    name: &str,
    gpu_thumbnail: bool,
) -> (gtk::ToggleButton, gtk::Picture, Option<LiveGpuCanvas>) {
    let button = gtk::ToggleButton::new();
    button.add_css_class("filter-tile");
    button.set_tooltip_text(Some(name));
    button.set_size_request(FILTER_TILE_WIDTH, -1);
    button.set_hexpand(false);
    button.set_halign(gtk::Align::Start);
    button.set_valign(gtk::Align::Start);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
    content.set_hexpand(false);
    content.set_halign(gtk::Align::Fill);

    // A square, compact preview keeps filter tiles from forcing the sidebar
    // wider than the editing controls need.
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Cover);
    picture.set_can_shrink(true);
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    picture.set_halign(gtk::Align::Fill);
    picture.set_valign(gtk::Align::Fill);
    picture.set_size_request(FILTER_TILE_PREVIEW_WIDTH, FILTER_TILE_PREVIEW_HEIGHT);
    picture.add_css_class("filter-tile-preview");
    picture.set_overflow(gtk::Overflow::Hidden);

    // Same OpenGL effect shaders as live Edit; the Picture stays available
    // underneath for the CPU renderer or an OpenGL initialization failure.
    let gpu_canvas = if gpu_thumbnail {
        let stage = gtk::Overlay::new();
        stage.set_size_request(FILTER_TILE_PREVIEW_WIDTH, FILTER_TILE_PREVIEW_HEIGHT);
        // Keep the GL framebuffer exactly the viewport passed to
        // set_thumbnail_cover; FlowBox may allocate extra width to the button.
        stage.set_hexpand(false);
        stage.set_vexpand(false);
        stage.set_halign(gtk::Align::Center);
        stage.set_valign(gtk::Align::Start);
        stage.set_child(Some(&picture));
        let canvas = LiveGpuCanvas::new();
        stage.add_overlay(&canvas.widget());
        content.append(&stage);
        Some(canvas)
    } else {
        content.append(&picture);
        None
    };

    let label = gtk::Label::new(Some(name));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_justify(gtk::Justification::Center);
    label.set_max_width_chars(9);
    label.add_css_class("filter-tile-label");
    content.append(&label);
    button.set_child(Some(&content));
    (button, picture, gpu_canvas)
}

fn add_slider(
    parent: &gtk::Box,
    text: &str,
    min: f64,
    max: f64,
    step: f64,
    digits: i32,
) -> gtk::Scale {
    let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
    row.add_css_class("edit-adjustment-row");

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    let value = gtk::Label::new(None);
    value.set_xalign(1.0);
    value.add_css_class("dim-label");
    value.add_css_class("edit-adjustment-value");
    header.append(&label);
    header.append(&value);

    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
    scale.set_digits(digits);
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.add_css_class("edit-adjustment-scale");
    // Assistive technology (and the GUI harness) name the slider by its
    // visible label, e.g. "Exposure", instead of a bare "slider".
    scale.update_relation(&[gtk::accessible::Relation::LabelledBy(&[label.upcast_ref()])]);

    // Two-sided sliders show a sign so "+0.35" and "-0.35" read at a glance.
    let precision = digits.max(0) as usize;
    let signed = min < 0.0;
    let format = move |n: f64| {
        let text = format!("{:.*}", precision, n);
        if signed && n > 0.0 && text.trim_start_matches(['0', '.']) != "" {
            format!("+{text}")
        } else {
            text
        }
    };
    value.set_text(&format(scale.value()));
    {
        let value = value.clone();
        scale.connect_value_changed(move |scale| {
            value.set_text(&format(scale.value()));
        });
    }

    row.append(&header);
    row.append(&scale);
    parent.append(&row);
    scale
}

/// Show on a Tools slider's track what it does. Warmth, Tint, Saturation and
/// Vibrance have a coloured track (`track-*` in `editor_buttons.css`); any
/// other two-sided slider is filled from its middle.
fn show_slider_track(adjustment: &Adjustment, scale: &gtk::Scale) {
    if matches!(adjustment.key, "temp" | "tint" | "sat" | "vibrance") {
        scale.add_css_class(&format!("track-{}", adjustment.key));
    } else if adjustment.min < 0.0 {
        fill_from_middle(scale);
    }
}

/// Fill a slider with 0 in its middle from there to its handle, so at 0 it is
/// empty (`crate::css::centre_fill`).
fn fill_from_middle(scale: &gtk::Scale) {
    let range = scale.adjustment();
    let (min, max) = (range.lower(), range.upper());
    let shown = Cell::new(None::<i32>);
    let follow = move |scale: &gtk::Scale| {
        let percent = ((scale.value() - min) / (max - min) * 100.0).round() as i32;
        let before = shown.replace(Some(percent));
        if before == Some(percent) {
            return;
        }
        if let Some(before) = before {
            scale.remove_css_class(&format!("fill-to-{before}"));
        }
        scale.add_css_class(&format!("fill-to-{percent}"));
    };
    follow(scale);
    scale.connect_value_changed(follow);
}

fn add_scale_default_affordance(scale: &gtk::Scale, default_value: f64) {
    let adjustment = scale.adjustment();
    let is_center_default =
        default_value > adjustment.lower() && default_value < adjustment.upper();
    if is_center_default {
        // A small visible detent marks the neutral/default position.
        scale.add_mark(default_value, gtk::PositionType::Bottom, None);
        scale.set_tooltip_text(Some("Snaps to centre. Right-click to reset."));
    } else {
        scale.set_tooltip_text(Some("Right-click to reset"));
    }

    let reset = gtk::GestureClick::new();
    reset.set_button(3);
    reset.set_propagation_phase(gtk::PropagationPhase::Capture);
    let scale_for_reset = scale.clone();
    reset.connect_pressed(move |gesture, _, _, _| {
        scale_for_reset.set_value(default_value);
        gesture.set_state(gtk::EventSequenceState::Claimed);
    });
    scale.add_controller(reset);
}

fn slider_detent_value(
    value: f64,
    default_value: f64,
    lower: f64,
    upper: f64,
    step: f64,
) -> Option<f64> {
    let is_center_default = default_value > lower && default_value < upper;
    let detent_radius = step.abs() * 0.51;
    (is_center_default && (value - default_value).abs() <= detent_radius).then_some(default_value)
}

fn connect_scale(
    scale: &gtk::Scale,
    session: Rc<RefCell<EditSession>>,
    syncing: Rc<Cell<bool>>,
    queue_preview: Rc<dyn Fn()>,
    update_history: Rc<dyn Fn()>,
    default_value: f64,
    assign: impl Fn(&mut EditRecipe, f32) + 'static,
) {
    add_scale_default_affordance(scale, default_value);
    // value_changed already queues the final full-resolution recipe, so
    // settling the drag only closes its undo action. A drag of a Scene2 RAW
    // (45.5) or with Auto corrections shows drafts, though: settling queues
    // the exact frame.
    let changed: Rc<dyn Fn()> = {
        let update_history = update_history.clone();
        let queue_preview = queue_preview.clone();
        Rc::new(move || {
            update_history();
            queue_preview();
        })
    };
    let settled: Rc<dyn Fn()> = {
        let session = session.clone();
        Rc::new(move || {
            update_history();
            if drag_shows_drafts(&session.borrow()) {
                queue_preview();
            }
        })
    };
    super::continuous_edit::bind_scale(
        scale,
        session,
        super::continuous_edit::ScaleHooks {
            syncing,
            enabled: Rc::new(|| true),
            snap: Some(Rc::new(move |scale: &gtk::Scale| {
                let adjustment = scale.adjustment();
                slider_detent_value(
                    scale.value(),
                    default_value,
                    adjustment.lower(),
                    adjustment.upper(),
                    adjustment.step_increment(),
                )
            })),
            changed,
            settled,
            trace: true,
        },
        move |recipe, value| assign(recipe, value as f32),
    );
}

#[cfg(test)]
mod scale_action_tests {
    use super::*;

    #[test]
    #[ignore = "requires a display"]
    fn the_wheel_over_a_slider_scrolls_the_panel_and_keeps_the_value() {
        gtk::init().unwrap();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let scale = add_slider(&content, "Hue", -1.0, 1.0, 0.02, 2);
        let filler = gtk::Box::new(gtk::Orientation::Vertical, 0);
        filler.set_size_request(100, 3000);
        content.append(&filler);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&content));
        PanelWheel::install(&scroll).add(&scale);
        let window = gtk::Window::new();
        window.set_default_size(300, 400);
        window.set_child(Some(&scroll));
        window.present();
        let until = std::time::Instant::now() + Duration::from_millis(500);
        while std::time::Instant::now() < until {
            glib::MainContext::default().iteration(false);
        }
        scale.set_value(0.4);
        let controllers = scale.observe_controllers();
        let wheel = (0..controllers.n_items())
            .filter_map(|i| {
                controllers
                    .item(i)
                    .and_downcast::<gtk::EventControllerScroll>()
            })
            .find(|wheel| wheel.propagation_phase() == gtk::PropagationPhase::Capture)
            .unwrap();
        assert!(wheel.emit_by_name::<bool>("scroll", &[&0.0f64, &1.0f64]));
        assert_eq!(scale.value(), 0.4);
        let moved = scroll.vadjustment().value();
        let click = wheel_click_distance(scroll.vadjustment().page_size());
        assert!((moved - click).abs() < 0.001, "{moved} of {click}");

        // A mouse wheel click glides: some frames on the way, then all of it.
        let controllers = scroll.observe_controllers();
        let wheel = (0..controllers.n_items())
            .filter_map(|i| {
                controllers
                    .item(i)
                    .and_downcast::<gtk::EventControllerScroll>()
            })
            .find(|wheel| wheel.propagation_phase() == gtk::PropagationPhase::Capture)
            .unwrap();
        assert!(wheel.emit_by_name::<bool>("scroll", &[&0.0f64, &1.0f64]));
        let mut places = vec![moved];
        let until = std::time::Instant::now() + Duration::from_millis(700);
        while std::time::Instant::now() < until {
            glib::MainContext::default().iteration(false);
            let at = scroll.vadjustment().value();
            if places.last() != Some(&at) {
                places.push(at);
            }
        }
        assert!(places.len() > 4, "no glide: {places:?}");
        assert!(
            places.windows(2).all(|pair| pair[0] < pair[1]),
            "{places:?}"
        );
        let end = places.last().unwrap() - moved;
        assert!((end - click).abs() <= 1.0, "{end} of {click}");
        assert_eq!(scale.value(), 0.4);
    }

    #[test]
    fn small_scroll_movements_move_the_panel_a_little() {
        use gtk::gdk::ScrollUnit;
        let click = wheel_click_distance(1000.0);
        assert!((click - 100.0).abs() < 0.001);
        assert_eq!(wheel_clicks(1.0, ScrollUnit::Wheel, click), 1.0);
        assert_eq!(wheel_clicks(-0.125, ScrollUnit::Wheel, click), -0.125);
        let touchpad = wheel_clicks(4.0, ScrollUnit::Surface, click) * click;
        assert!((touchpad - 10.0).abs() < 0.001, "{touchpad} pixels");
    }

    #[test]
    fn detent_snaps_only_internal_defaults_within_half_a_step() {
        assert_eq!(slider_detent_value(0.04, 0.0, -1.0, 1.0, 0.1), Some(0.0));
        assert_eq!(slider_detent_value(-0.04, 0.0, -1.0, 1.0, 0.1), Some(0.0));
        assert_eq!(slider_detent_value(0.06, 0.0, -1.0, 1.0, 0.1), None);
        assert_eq!(slider_detent_value(0.0, 0.0, 0.0, 1.0, 0.1), None);
        assert_eq!(slider_detent_value(0.0, 0.0, -1.0, 1.0, 0.0), Some(0.0));
    }
}

/// How far one wheel click scrolls a view of this height: GtkScrolledWindow's
/// own distance, so a panel scrolls alike over its sliders and beside them.
fn wheel_click_distance(page: f64) -> f64 {
    page.max(1.0).powf(2.0 / 3.0)
}

/// A scroll event in wheel clicks. A touchpad reports pixels, which
/// GtkScrolledWindow multiplies by 2.5.
fn wheel_clicks(delta: f64, unit: gtk::gdk::ScrollUnit, click: f64) -> f64 {
    match unit {
        gtk::gdk::ScrollUnit::Surface => delta * 2.5 / click,
        _ => delta,
    }
}

/// A panel's wheel: it glides the panel, also over a slider, so a slider that
/// comes under the pointer while scrolling keeps its value. A clicked slider
/// takes the wheel until the pointer leaves it. Ctrl+wheel always changes the
/// slider under the pointer.
struct PanelWheel {
    scroll: gtk::ScrolledWindow,
    /// The pointer is still on the slider it clicked.
    slider_has_wheel: Rc<Cell<bool>>,
}

impl PanelWheel {
    fn install(scroll: &gtk::ScrolledWindow) -> Self {
        let slider_has_wheel = Rc::new(Cell::new(false));
        let taken = slider_has_wheel.clone();
        crate::window::install_panel_wheel_glide(scroll, wheel_click_distance, move || taken.get());
        Self {
            scroll: scroll.clone(),
            slider_has_wheel,
        }
    }

    fn add(&self, scale: &gtk::Scale) {
        let press = gtk::GestureClick::new();
        press.set_button(1);
        press.set_propagation_phase(gtk::PropagationPhase::Capture);
        let taken = self.slider_has_wheel.clone();
        press.connect_pressed(move |press, _, _, _| {
            taken.set(true);
            if let Some(scale) = press.widget() {
                scale.add_css_class("has-wheel");
            }
        });
        scale.add_controller(press);
        let motion = gtk::EventControllerMotion::new();
        let taken = self.slider_has_wheel.clone();
        motion.connect_leave(move |motion| {
            taken.set(false);
            if let Some(scale) = motion.widget() {
                scale.remove_css_class("has-wheel");
            }
        });
        scale.add_controller(motion);

        let controller = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        // Before GtkScale's own handler, which would change the value.
        controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        let scroll = self.scroll.clone();
        let taken = self.slider_has_wheel.clone();
        controller.connect_scroll(move |controller, _, dy| {
            let panel = scroll.vadjustment();
            let click = wheel_click_distance(panel.page_size());
            let clicks = wheel_clicks(dy, controller.unit(), click);
            let ctrl = gtk::gdk::ModifierType::CONTROL_MASK;
            if taken.get() || controller.current_event_state().contains(ctrl) {
                if let Some(scale) = controller.widget().and_downcast::<gtk::Scale>() {
                    // Wheel up increases. One click is a twentieth of the way
                    // to the end; a smooth wheel or a touchpad moves it by
                    // their part of a click. set_value keeps to the ends.
                    let step = scale.adjustment().upper() / 20.0;
                    scale.set_value(scale.value() - clicks * step);
                }
            } else {
                let max = (panel.upper() - panel.page_size()).max(panel.lower());
                panel.set_value((panel.value() + clicks * click).clamp(panel.lower(), max));
            }
            glib::Propagation::Stop
        });
        scale.add_controller(controller);
    }
}

fn connect_toggle(
    button: &gtk::ToggleButton,
    effect_amount: &gtk::Scale,
    session: Rc<RefCell<EditSession>>,
    syncing: Rc<Cell<bool>>,
    queue_preview: Rc<dyn Fn()>,
    update_history: Rc<dyn Fn()>,
    assign: impl Fn(&mut EditRecipe, bool) + 'static,
) {
    let effect_amount = effect_amount.clone();
    button.connect_toggled(move |button| {
        if syncing.get() {
            return;
        }
        let value = button.is_active();
        session.borrow_mut().mutate(|recipe| assign(recipe, value));
        effect_amount.set_sensitive(session.borrow().recipe.has_adjustable_effect());
        update_history();
        queue_preview();
    });
}
