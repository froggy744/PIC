use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

use super::model::{
    AspectRatio, Background, CollageOrientation, CollageProject, LayoutKind, PhotoBorder,
};

const PREVIEW_CORNER_STEPS: i32 = 100;

thread_local! {
    // Bumped on every preview rebuild so late decode results from an older
    // preview are discarded.
    static PREVIEW_GENERATION: Cell<u64> = const { Cell::new(0) };
    // Trace a geometry snapshot only when something changes, never per GTK tick.
    static LAST_GEOMETRY_TRACE: RefCell<Option<String>> = const { RefCell::new(None) };
    // The collage stylesheet is installed once per process; build() runs per
    // collage session and must not stack a new display provider each time.
    static COLLAGE_CSS_INSTALLED: Cell<bool> = const { Cell::new(false) };
    // Sharper preview textures keyed by (path, rotation, recipe). Reused across
    // preview rebuilds so dragging does not re-decode every photo.
    static PREVIEW_SHARP_CACHE: RefCell<std::collections::HashMap<(String, i32, String), gtk::gdk::Paintable>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Decode a sharper preview source off the GTK thread. The editor preview
/// otherwise draws the 320 px cached thumbnail scaled up to the canvas tile.
fn schedule_preview_sharpen(
    picture: gtk::Picture,
    reference: String,
    rotation: i32,
    recipe: String,
    generation: u64,
) {
    let key = (reference.clone(), rotation, recipe.clone());
    if let Some(cached) = PREVIEW_SHARP_CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        picture.set_paintable(Some(&cached));
        return;
    }
    const PREVIEW_SHARP_SIZE: u32 = 1024;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = crate::edit::render::render_for_viewer(
            &reference,
            rotation,
            &crate::edit::EditRecipe::decode(&recipe),
            PREVIEW_SHARP_SIZE,
            PREVIEW_SHARP_SIZE,
        );
        let _ = sender.send(result);
    });
    glib::timeout_add_local(Duration::from_millis(25), move || {
        match receiver.try_recv() {
            Ok(Ok(image)) => {
                if PREVIEW_GENERATION.with(Cell::get) == generation {
                    let (width, height) = image.dimensions();
                    let bytes = glib::Bytes::from_owned(image.into_raw());
                    let texture = gtk::gdk::MemoryTexture::new(
                        width as i32,
                        height as i32,
                        gtk::gdk::MemoryFormat::R8g8b8a8,
                        &bytes,
                        width as usize * 4,
                    );
                    let paintable: gtk::gdk::Paintable = texture.upcast();
                    picture.set_paintable(Some(&paintable));
                    PREVIEW_SHARP_CACHE.with(|cache| {
                        cache.borrow_mut().insert(key.clone(), paintable);
                    });
                }
                glib::ControlFlow::Break
            }
            Ok(Err(_)) => glib::ControlFlow::Break,
            Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
        }
    });
}

fn collage_css() -> String {
    let mut css = String::from(
        ".collage-canvas { border: 1px solid alpha(@theme_fg_color, 0.28); }\
         .collage-white { background: #ffffff; }\
         .collage-black { background: #000000; }\
         .collage-light-gray { background: #eeeeee; }\
         .collage-photo { border: 0; border-radius: 0; box-shadow: 0 3px 12px alpha(#000000, 0.28); }\
         .collage-contained-photo { border: none; box-shadow: none; }\
         .collage-dragging { opacity: 0.62; }\
         .collage-drop-target { border: 3px solid #4d9fdb; box-shadow: 0 0 0 3px alpha(#4d9fdb, 0.45), 0 3px 12px alpha(#000000, 0.35); }\
         .collage-photo-rounded { }\
         button.collage-layout-tile { min-height: 74px; padding: 5px 3px; border: 1px solid alpha(@theme_fg_color, 0.17); border-radius: 8px; background-color: transparent; color: @theme_fg_color; box-shadow: none; }\
         button.collage-layout-tile:checked { border: 2px solid #3584e4; background-color: alpha(#3584e4, 0.08); color: @theme_fg_color; box-shadow: none; }\
         button.collage-layout-tile label { font-size: 11px; font-weight: normal; }\
         button.collage-compact-choice { min-height: 28px; padding: 3px 6px; }\
         button.collage-compact-choice label { font-weight: normal; font-size: 12px; }\
         .collage-shuffle { min-height: 28px; padding: 4px 8px; }\
         .collage-footer { border-top: 1px solid alpha(@theme_fg_color, 0.12); }\
         paned.collage-editor-paned > separator { min-width: 6px; background: transparent; border: 0; border-left: 1px solid alpha(@theme_fg_color, 0.20); box-shadow: none; }\
         .collage-radius-row { margin-top: 2px; }\
         .collage-tabs button { min-height: 34px; padding: 4px 10px; }\
         button.collage-color-swatch { min-height: 29px; min-width: 24px; padding: 2px; margin: 0; border-radius: 6px; border: 2px solid alpha(@theme_fg_color, 0.26); box-shadow: none; transition: none; }\
         button.collage-color-swatch.collage-swatch-none { background: alpha(@theme_fg_color, 0.09); color: @theme_fg_color; }\
         button.collage-color-swatch.collage-swatch-white { background: #ffffff; }\
         button.collage-color-swatch.collage-swatch-black { background: #000000; }\
         button.collage-color-swatch.collage-swatch-light-grey { background: #eeeeee; }\
         button.collage-color-swatch.collage-swatch-grey { background: #888888; }\
         button.collage-color-swatch:checked { border: 1px solid #3584e4; box-shadow: 0 0 0 1px alpha(#3584e4, 0.6); }\
         button.collage-color-swatch:focus-visible { outline: 2px solid #3584e4; outline-offset: 2px; }",
    );
    for radius in 0..=PREVIEW_CORNER_STEPS {
        css.push_str(&format!(
            ".collage-photo-radius-{radius} {{ border-radius: {}%; }}",
            radius as f32 / 2.0
        ));
    }
    css
}

struct PreviewFrame {
    /// The photo this tile shows; tiles are reused while the photos and
    /// their order stay the same.
    photo_id: i64,
    outer: gtk::Widget,
    inner: gtk::Fixed,
    photo: gtk::Frame,
    picture: gtk::Picture,
    outer_radius: Cell<i32>,
    photo_radius: Cell<i32>,
    border: gtk::DrawingArea,
    /// The plan's outline width, read by the border's draw func.
    border_px: Rc<Cell<i32>>,
}

/// Host-application hooks for tile interactions (threaded into
/// refresh_preview so per-tile menus can act on the library).
#[derive(Clone)]
struct TileHooks {
    /// Opens the photo editor for a library photo id.
    open_edit: Rc<dyn Fn(i64)>,
}

pub struct CollageEditor {
    pub root: gtk::Box,
    project: Rc<RefCell<CollageProject>>,
    canvas: gtk::Fixed,
    frames: Rc<RefCell<Vec<PreviewFrame>>>,
    status: gtk::Label,
    hooks: TileHooks,
    saved_photo_id: Rc<Cell<Option<i64>>>,
}

impl CollageEditor {
    pub fn photo_ids(&self) -> Vec<i64> {
        self.project
            .borrow()
            .items
            .iter()
            .map(|item| item.photo.id)
            .collect()
    }

    pub fn set_photos(&self, photos: Vec<crate::photo_object::PhotoObject>) {
        self.project.borrow_mut().set_photos(photos);
        self.status
            .set_text(&photo_count_text(self.project.borrow().items.len()));
        refresh_preview(&self.canvas, &self.frames, &self.project, &self.hooks);
    }

    /// Serialized draft snapshot for persistence (see DRAFT_SETTING_KEY).
    pub fn draft_json(&self) -> String {
        let mut draft = self.project.borrow().to_draft();
        draft.saved_photo_id = self.saved_photo_id.get();
        serde_json::to_string(&draft).unwrap_or_default()
    }

    /// Refresh embedded photo metadata for the given ids (used when
    /// returning from the photo editor) and redraw the preview.
    pub fn refresh_photo_metadata(&self, photos: &[crate::photo_object::PhotoObject]) {
        self.project.borrow_mut().refresh_photo_metadata(photos);
        rebuild_preview(&self.canvas, &self.frames, &self.project, &self.hooks);
    }
}

pub fn build(
    parent: &gtk::Window,
    photos: Vec<crate::photo_object::PhotoObject>,
    on_add_photos: Rc<dyn Fn()>,
    on_close: Rc<dyn Fn()>,
    draft: Option<super::model::CollageDraft>,
    on_edit_photo: Rc<dyn Fn(i64)>,
) -> CollageEditor {
    let display = gtk::prelude::WidgetExt::display(parent);
    if !COLLAGE_CSS_INSTALLED.with(Cell::get) {
        let css = gtk::CssProvider::new();
        let css_data = collage_css();
        css.load_from_string(&css_data);
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        COLLAGE_CSS_INSTALLED.with(|cell| cell.set(true));
    }
    // A resumed draft restores settings and the saved arrangement before
    // any widget reads project state, so every control reflects it; it is
    // never solved first only to be replaced.
    let project = Rc::new(RefCell::new(match draft.as_ref() {
        Some(draft) => CollageProject::from_draft(draft, &photos),
        None => CollageProject::new(photos),
    }));
    let saved_photo_id = Rc::new(Cell::new(
        draft.as_ref().and_then(|draft| draft.saved_photo_id),
    ));
    let hooks = TileHooks {
        open_edit: on_edit_photo,
    };

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.set_hexpand(true);
    root.set_vexpand(true);
    let controls = gtk::Box::new(gtk::Orientation::Vertical, 12);
    controls.set_width_request(250);
    controls.set_margin_top(18);
    controls.set_margin_bottom(18);
    controls.set_margin_start(18);
    controls.set_margin_end(18);

    // The header contains the only Reset action, kept visually secondary.
    let reset_defaults = icon_label_button(
        "view-refresh-symbolic",
        "Reset",
        "Restore default collage settings",
    );
    reset_defaults.add_css_class("flat");
    let heading = gtk::Label::new(Some("Collage"));
    heading.set_halign(gtk::Align::Start);
    heading.add_css_class("title-2");
    let status = gtk::Label::new(Some(&photo_count_text(project.borrow().items.len())));
    status.set_halign(gtk::Align::Start);
    status.add_css_class("dim-label");
    let heading_column = gtk::Box::new(gtk::Orientation::Vertical, 3);
    heading_column.set_hexpand(true);
    heading_column.append(&heading);
    heading_column.append(&status);
    let heading_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    heading_row.set_valign(gtk::Align::Start);
    heading_row.append(&heading_column);
    heading_row.append(&reset_defaults);
    controls.append(&heading_row);

    let canvas = gtk::Fixed::new();
    canvas.set_hexpand(true);
    canvas.set_vexpand(true);
    canvas.add_css_class("collage-canvas");
    let aspect_frame =
        gtk::AspectFrame::new(0.5, 0.5, project.borrow().effective_aspect_ratio(), false);
    aspect_frame.set_hexpand(true);
    aspect_frame.set_vexpand(true);
    aspect_frame.set_halign(gtk::Align::Fill);
    aspect_frame.set_valign(gtk::Align::Fill);
    aspect_frame.set_margin_top(24);
    aspect_frame.set_margin_bottom(24);
    aspect_frame.set_margin_start(24);
    aspect_frame.set_margin_end(24);
    aspect_frame.set_child(Some(&preview_bounds(&canvas)));
    let frames: Rc<RefCell<Vec<PreviewFrame>>> = Rc::new(RefCell::new(Vec::new()));

    let refresh = {
        let project = project.clone();
        let canvas = canvas.clone();
        let frames = frames.clone();
        let hooks = hooks.clone();
        Rc::new(move || refresh_preview(&canvas, &frames, &project, &hooks))
    };
    refresh();
    {
        let last_size = Rc::new(Cell::new((0, 0)));
        let canvas_for_callback = canvas.clone();
        let frames = frames.clone();
        let project = project.clone();
        canvas.add_tick_callback(move |canvas, _| {
            let size = (canvas.width(), canvas.height());
            if last_size.get() != size {
                last_size.set(size);
                update_geometry(&canvas_for_callback, &frames, &project.borrow());
            }
            glib::ControlFlow::Continue
        });
    }

    // Layout selection and its related Shuffle action share one header.
    let layout_header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    layout_header.set_hexpand(true);
    let layout_heading = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layout_heading.set_hexpand(true);
    add_section_label(&layout_heading, "LAYOUT");
    layout_header.append(&layout_heading);
    let shuffle = icon_label_button(
        "media-playlist-shuffle-symbolic",
        "Shuffle",
        "Shuffle photo order",
    );
    shuffle.add_css_class("flat");
    shuffle.add_css_class("collage-shuffle");
    layout_header.append(&shuffle);
    controls.append(&layout_header);
    let mosaic_tile = gtk::ToggleButton::new();
    let smart_tile = gtk::ToggleButton::new();
    let grid_tile = gtk::ToggleButton::new();
    // Like the screensaver selector, preview drawings are vector-only.
    // Opening the picker never decodes photos or touches offline libraries.
    for (tile, kind, title, tooltip) in [
        (
            &mosaic_tile,
            LayoutKind::Mosaic,
            "Mosaic",
            "Mosaic: varied tile sizes, no dominant photo",
        ),
        (
            &smart_tile,
            LayoutKind::SmartMosaic,
            "Smart AI",
            "Smart AI: analyses thumbnails for the strongest focal layout",
        ),
        (
            &grid_tile,
            LayoutKind::Grid,
            "Grid",
            "Grid: uniform tiles, photos crop to fill",
        ),
    ] {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
        content.set_halign(gtk::Align::Center);
        content.append(&collage_layout_preview(kind));
        let label = gtk::Label::new(Some(title));
        label.add_css_class("caption");
        content.append(&label);
        tile.set_child(Some(&content));
        tile.set_tooltip_text(Some(tooltip));
        tile.add_css_class("collage-layout-tile");
    }
    smart_tile.set_group(Some(&mosaic_tile));
    grid_tile.set_group(Some(&mosaic_tile));
    match project.borrow().layout {
        LayoutKind::Mosaic => mosaic_tile.set_active(true),
        LayoutKind::SmartMosaic => smart_tile.set_active(true),
        LayoutKind::Grid => grid_tile.set_active(true),
    }
    let layout_tiles = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    // Independent outlined previews, rather than one wide segmented button.
    layout_tiles.set_homogeneous(true);
    for tile in [&mosaic_tile, &smart_tile, &grid_tile] {
        layout_tiles.append(tile);
    }
    controls.append(&layout_tiles);

    add_section_label(&controls, "CANVAS");
    // Fit and Fill describe photo scaling separately from canvas orientation.
    // Grid always crops to fill, so neither scaling choice is editable there.
    let fit_toggle = gtk::ToggleButton::with_label("Fit");
    fit_toggle.set_tooltip_text(Some("Fit photos inside their tiles (keep aspect ratio)"));
    let fill_toggle = gtk::ToggleButton::with_label("Fill");
    fill_toggle.set_group(Some(&fit_toggle));
    if project.borrow().keep_photo_aspect {
        fit_toggle.set_active(true);
    } else {
        fill_toggle.set_active(true);
    }
    let scaling_enabled = !matches!(project.borrow().layout, LayoutKind::Grid);
    fit_toggle.set_sensitive(scaling_enabled);
    fill_toggle.set_sensitive(scaling_enabled);
    let portrait_btn = gtk::ToggleButton::with_label("Portrait");
    portrait_btn.set_tooltip_text(Some("Portrait canvas"));
    let landscape_btn = gtk::ToggleButton::with_label("Landscape");
    landscape_btn.set_tooltip_text(Some("Landscape canvas"));
    portrait_btn.set_group(Some(&landscape_btn));
    if matches!(project.borrow().orientation, CollageOrientation::Portrait) {
        portrait_btn.set_active(true);
    } else {
        landscape_btn.set_active(true);
    }
    for button in [&fit_toggle, &fill_toggle, &portrait_btn, &landscape_btn] {
        button.add_css_class("collage-compact-choice");
    }
    let orientation_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    orientation_buttons.add_css_class("linked");
    orientation_buttons.set_homogeneous(true);
    orientation_buttons.append(&portrait_btn);
    orientation_buttons.append(&landscape_btn);
    controls.append(&labelled_control_row("Orientation", &orientation_buttons));
    let scaling_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    scaling_buttons.add_css_class("linked");
    scaling_buttons.set_homogeneous(true);
    scaling_buttons.append(&fit_toggle);
    scaling_buttons.append(&fill_toggle);
    controls.append(&labelled_control_row("Photo scaling", &scaling_buttons));
    {
        let project = project.clone();
        let refresh = refresh.clone();
        let fit_toggle = fit_toggle.clone();
        let fill_toggle = fill_toggle.clone();
        let apply_layout = Rc::new(move |layout_kind: LayoutKind| {
            {
                let mut project_data = project.borrow_mut();
                if project_data.layout == layout_kind {
                    return;
                }
                project_data.layout = layout_kind;
                project_data.relayout();
            }
            let scaling_enabled = !matches!(layout_kind, LayoutKind::Grid);
            fit_toggle.set_sensitive(scaling_enabled);
            fill_toggle.set_sensitive(scaling_enabled);
            refresh();
        });
        for (button, kind) in [
            (mosaic_tile.clone(), LayoutKind::Mosaic),
            (smart_tile.clone(), LayoutKind::SmartMosaic),
            (grid_tile.clone(), LayoutKind::Grid),
        ] {
            let apply_layout = apply_layout.clone();
            button.connect_toggled(move |tile| {
                if tile.is_active() {
                    apply_layout(kind);
                }
            });
        }
    }
    {
        let project = project.clone();
        let refresh = refresh.clone();
        fit_toggle.connect_toggled(move |button| {
            let mut project_data = project.borrow_mut();
            project_data.keep_photo_aspect = button.is_active();
            if matches!(
                project_data.layout,
                LayoutKind::Mosaic | LayoutKind::SmartMosaic
            ) {
                project_data.relayout();
                drop(project_data);
                refresh();
            }
        });
    }
    for (button, value) in [
        (&portrait_btn, CollageOrientation::Portrait),
        (&landscape_btn, CollageOrientation::Landscape),
    ] {
        let project = project.clone();
        let refresh = refresh.clone();
        let aspect_frame = aspect_frame.clone();
        button.connect_toggled(move |btn| {
            if !btn.is_active() {
                return;
            }
            let ratio = {
                let mut project_data = project.borrow_mut();
                project_data.orientation = value;
                project_data.relayout();
                project_data.effective_aspect_ratio()
            };
            aspect_frame.set_ratio(ratio);
            refresh();
        });
    }

    // The canvas presets share a compact row under orientation and scaling.
    let aspect = gtk::DropDown::from_strings(&["Square 1:1", "4:3", "3:2", "16:9", "Custom"]);
    aspect.set_selected(match project.borrow().aspect {
        AspectRatio::Square => 0,
        AspectRatio::FourThree => 1,
        AspectRatio::ThreeTwo => 2,
        AspectRatio::SixteenNine => 3,
        AspectRatio::Custom => 4,
    });
    aspect.set_tooltip_text(Some("Canvas aspect ratio"));
    let (background, background_swatches) = colour_swatch_picker(&[
        ("White background", "collage-swatch-white"),
        ("Black background", "collage-swatch-black"),
        ("Light grey background", "collage-swatch-light-grey"),
    ]);
    background_swatches[match project.borrow().background {
        Background::White => 0,
        Background::Black => 1,
        Background::LightGray => 2,
    }]
    .set_active(true);
    // Equal halves via a homogeneous grid, matching the edit panel's
    // aspect-preset grid geometry; each dropdown keeps a small title.
    let aspect_background_grid = gtk::Grid::new();
    aspect_background_grid.set_column_homogeneous(true);
    aspect_background_grid.set_column_spacing(8);
    aspect_background_grid.set_hexpand(true);
    let aspect_column = titled_control("Aspect ratio", &aspect);
    let background_column = titled_control("Background", &background);
    aspect_background_grid.attach(&aspect_column, 0, 0, 1, 1);
    aspect_background_grid.attach(&background_column, 1, 0, 1, 1);
    controls.append(&aspect_background_grid);
    let custom_width = gtk::SpinButton::with_range(1.0, 10_000.0, 1.0);
    custom_width.set_value((project.borrow().custom_aspect * 9.0).round().max(1.0) as f64);
    custom_width.set_numeric(true);
    custom_width.set_digits(0);
    custom_width.set_tooltip_text(Some("Custom aspect width"));
    let custom_height = gtk::SpinButton::with_range(1.0, 10_000.0, 1.0);
    custom_height.set_value(9.0);
    custom_height.set_numeric(true);
    custom_height.set_digits(0);
    custom_height.set_tooltip_text(Some("Custom aspect height"));
    let custom_ratio = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    custom_ratio.append(&custom_width);
    custom_ratio.append(&gtk::Label::new(Some(":")));
    custom_ratio.append(&custom_height);
    custom_ratio.set_visible(project.borrow().aspect == AspectRatio::Custom);
    controls.append(&custom_ratio);
    {
        let project = project.clone();
        let refresh = refresh.clone();
        let aspect_frame = aspect_frame.clone();
        let custom_ratio = custom_ratio.clone();
        aspect.connect_selected_notify(move |dropdown| {
            let value = match dropdown.selected() {
                0 => AspectRatio::Square,
                1 => AspectRatio::FourThree,
                2 => AspectRatio::ThreeTwo,
                3 => AspectRatio::SixteenNine,
                _ => AspectRatio::Custom,
            };
            let ratio = {
                let mut project_data = project.borrow_mut();
                project_data.aspect = value;
                project_data.relayout();
                project_data.effective_aspect_ratio()
            };
            aspect_frame.set_ratio(ratio);
            custom_ratio.set_visible(value == AspectRatio::Custom);
            refresh();
        });
    }
    for custom_control in [&custom_width, &custom_height] {
        let project = project.clone();
        let refresh = refresh.clone();
        let aspect_frame = aspect_frame.clone();
        let custom_width = custom_width.clone();
        let custom_height = custom_height.clone();
        custom_control.connect_value_changed(move |_| {
            let ratio = custom_width.value() as f32 / custom_height.value().max(1.0) as f32;
            let is_custom = {
                let mut project_data = project.borrow_mut();
                project_data.custom_aspect = ratio;
                let is_custom = project_data.aspect == AspectRatio::Custom;
                if is_custom {
                    project_data.relayout();
                }
                is_custom
            };
            if is_custom {
                aspect_frame.set_ratio(project.borrow().effective_aspect_ratio());
                refresh();
            }
        });
    }

    for (index, button) in background_swatches.iter().enumerate() {
        let project = project.clone();
        let canvas = canvas.clone();
        let frames = frames.clone();
        button.connect_toggled(move |button| {
            if !button.is_active() {
                return;
            }
            let background = match index {
                1 => Background::Black,
                2 => Background::LightGray,
                _ => Background::White,
            };
            project.borrow_mut().background = background;
            // CSS-only change: do not destroy 12 photo widgets, lose textures,
            // or schedule fresh thumbnail sharpening on a colour selection.
            update_preview_background(&canvas, &frames, background);
        });
    }

    add_section_label(&controls, "APPEARANCE");
    // Zero is square; any positive radius enables rounded corners.
    let corner_caption = gtk::Label::new(Some("Round corners"));
    corner_caption.set_halign(gtk::Align::Start);
    corner_caption.add_css_class("dim-label");
    controls.append(&corner_caption);
    let corner_radius = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 0.5, 0.005);
    corner_radius.set_value(if project.borrow().round_corners {
        project.borrow().corner_radius as f64
    } else {
        0.0
    });
    corner_radius.set_digits(3);
    corner_radius.set_draw_value(false);
    corner_radius.set_tooltip_text(Some(
        "0% is square; 50% produces a true circular crop for every photo",
    ));
    corner_radius.set_hexpand(true);
    controls.append(&corner_radius);
    {
        let project = project.clone();
        let canvas = canvas.clone();
        let frames = frames.clone();
        corner_radius.connect_value_changed(move |scale| {
            let radius = scale.value() as f32;
            {
                let mut project_data = project.borrow_mut();
                project_data.corner_radius = radius;
                project_data.round_corners = radius > 0.0;
            }
            // Corner radius changes only clipping and geometry. Rebuilding all
            // photo widgets here causes repeated thumbnail swaps and decode
            // scheduling for each tiny slider movement.
            update_geometry(&canvas, &frames, &project.borrow());
        });
    }

    let spacing_caption = gtk::Label::new(Some("Spacing"));
    spacing_caption.set_halign(gtk::Align::Start);
    spacing_caption.add_css_class("dim-label");
    controls.append(&spacing_caption);
    let spacing = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 0.08, 0.002);
    spacing.set_value(project.borrow().spacing as f64);
    spacing.set_draw_value(false);
    controls.append(&spacing);
    {
        let project = project.clone();
        let canvas = canvas.clone();
        let frames = frames.clone();
        spacing.connect_value_changed(move |scale| {
            let mut project = project.borrow_mut();
            project.spacing = scale.value() as f32;
            project.relayout_spacing();
            update_geometry(&canvas, &frames, &project);
        });
    }

    // One compact border color selector; width becomes relevant only when a
    // color is chosen. Border is independent from the collage background.
    let (photo_border, border_swatches) = colour_swatch_picker(&[
        ("No border", "collage-swatch-none"),
        ("White border", "collage-swatch-white"),
        ("Black border", "collage-swatch-black"),
        ("Grey border", "collage-swatch-grey"),
    ]);
    border_swatches[match project.borrow().border {
        PhotoBorder::None => 0,
        PhotoBorder::White => 1,
        PhotoBorder::Black => 2,
        PhotoBorder::Grey => 3,
    }]
    .set_active(true);
    controls.append(&labelled_control_row("Photo border", &photo_border));

    let border_thickness = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.005, 0.04, 0.001);
    border_thickness.set_value(project.borrow().border_width as f64);
    border_thickness.set_draw_value(false);
    border_thickness.set_hexpand(true);
    border_thickness.set_tooltip_text(Some("Border thickness relative to each photo's size"));
    border_thickness.set_sensitive(project.borrow().border != PhotoBorder::None);
    controls.append(&labelled_control_row("Thickness", &border_thickness));
    {
        let project = project.clone();
        let canvas = canvas.clone();
        let frames = frames.clone();
        let border_thickness = border_thickness.clone();
        for (index, button) in border_swatches.iter().enumerate() {
            let project = project.clone();
            let canvas = canvas.clone();
            let frames = frames.clone();
            let border_thickness = border_thickness.clone();
            button.connect_toggled(move |button| {
                if !button.is_active() {
                    return;
                }
                let color = match index {
                    1 => PhotoBorder::White,
                    2 => PhotoBorder::Black,
                    3 => PhotoBorder::Grey,
                    _ => PhotoBorder::None,
                };
                project.borrow_mut().border = color;
                border_thickness.set_sensitive(color != PhotoBorder::None);
                update_geometry(&canvas, &frames, &project.borrow());
            });
        }
    }
    {
        let project = project.clone();
        let canvas = canvas.clone();
        let frames = frames.clone();
        border_thickness.connect_value_changed(move |scale| {
            project.borrow_mut().border_width = scale.value() as f32;
            update_geometry(&canvas, &frames, &project.borrow());
        });
    }

    // Reset stays in the header and restores settings and the Smart canvas.
    {
        let project = project.clone();
        let smart_tile = smart_tile.clone();
        let portrait_btn = portrait_btn.clone();
        let landscape_btn = landscape_btn.clone();
        let fit_toggle = fit_toggle.clone();
        let fill_toggle = fill_toggle.clone();
        let aspect = aspect.clone();
        let custom_width = custom_width.clone();
        let custom_height = custom_height.clone();
        let background_swatches = background_swatches.clone();
        let border_swatches = border_swatches.clone();
        let refresh = refresh.clone();
        let border_thickness = border_thickness.clone();
        let corner_radius = corner_radius.clone();
        let spacing = spacing.clone();
        let aspect_frame = aspect_frame.clone();
        let custom_ratio = custom_ratio.clone();
        reset_defaults.connect_clicked(move |_| {
            let (aspect_index, orientation, canvas_ratio) = {
                let mut project_data = project.borrow_mut();
                project_data.layout = LayoutKind::SmartMosaic;
                project_data.custom_aspect = 16.0 / 9.0;
                project_data.background = Background::White;
                project_data.border = PhotoBorder::None;
                project_data.border_width = 0.012;
                project_data.round_corners = false;
                project_data.corner_radius = 0.0;
                project_data.spacing = 0.018;
                project_data.keep_photo_aspect = true;
                // Reset restores Smart AI itself, including its canvas
                // recommendation for the current photo selection.
                project_data.choose_smart_canvas();
                let aspect_index = match project_data.aspect {
                    AspectRatio::Square => 0,
                    AspectRatio::FourThree => 1,
                    AspectRatio::ThreeTwo => 2,
                    AspectRatio::SixteenNine => 3,
                    AspectRatio::Custom => 4,
                };
                (
                    aspect_index,
                    project_data.orientation,
                    project_data.effective_aspect_ratio(),
                )
            };
            smart_tile.set_active(true);
            if orientation == CollageOrientation::Portrait {
                portrait_btn.set_active(true);
            } else {
                landscape_btn.set_active(true);
            }
            fit_toggle.set_active(true);
            // The tile handler skips no-op activations, so re-assert the
            // fit sensitivity explicitly (it may have been greyed by Grid).
            fit_toggle.set_sensitive(true);
            fill_toggle.set_sensitive(true);
            aspect.set_selected(aspect_index);
            custom_width.set_value(16.0);
            custom_height.set_value(9.0);
            background_swatches[0].set_active(true);
            border_swatches[0].set_active(true);
            border_thickness.set_value(0.012);
            corner_radius.set_value(0.0);
            spacing.set_value(0.018);
            custom_ratio.set_visible(false);
            aspect_frame.set_ratio(canvas_ratio);
            let mut project_data = project.borrow_mut();
            project_data.relayout();
            drop(project_data);
            // If the previous controls were already on their defaults, none
            // of their toggled signals would request this final repaint.
            refresh();
        });
    }

    // Shuffle lives beside Layout, while Add Photos and Exit live in the
    // persistent footer below the scrollable settings.
    {
        let project = project.clone();
        let refresh = refresh.clone();
        shuffle.connect_clicked(move |_| {
            project.borrow_mut().shuffle();
            refresh();
        });
    }

    let export = gtk::Button::with_label("Create Collage…");
    if saved_photo_id.get().is_some() {
        export.set_label("Save Collage…");
    }
    export.add_css_class("suggested-action");
    export.set_tooltip_text(Some("Render and export the collage as a JPEG"));
    let close = icon_label_button("application-exit-symbolic", "Exit", "Exit collage");
    let add_photos = icon_label_button(
        "list-add-symbolic",
        "Add Photos",
        "Add photos from the library",
    );
    let footer_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer_actions.set_homogeneous(true);
    footer_actions.append(&add_photos);
    footer_actions.append(&close);
    export.set_hexpand(true);
    let footer = gtk::Box::new(gtk::Orientation::Vertical, 8);
    footer.add_css_class("collage-footer");
    footer.set_margin_top(0);
    footer.set_margin_bottom(16);
    footer.set_margin_start(0);
    footer.set_margin_end(0);
    let footer_content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    footer_content.set_margin_top(12);
    footer_content.set_margin_start(18);
    footer_content.set_margin_end(18);
    footer_content.append(&footer_actions);
    footer_content.append(&export);
    footer.append(&footer_content);
    {
        let project = project.clone();
        let parent = parent.clone();
        let saved_photo_id = saved_photo_id.clone();
        export.connect_clicked(move |_| {
            choose_export_path(&parent, project.clone(), saved_photo_id.clone())
        });
    }
    add_photos.connect_clicked(move |_| on_add_photos());
    close.connect_clicked(move |_| on_close());

    // Only the settings scroll. Footer actions remain reachable when the
    // window is short or the panel is narrow.
    let controls_scroll = gtk::ScrolledWindow::new();
    controls_scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    controls_scroll.set_vscrollbar_policy(gtk::PolicyType::Automatic);
    controls_scroll.set_propagate_natural_width(true);
    controls_scroll.set_propagate_natural_height(false);
    controls_scroll.set_vexpand(true);
    controls_scroll.set_min_content_width(320);
    controls_scroll.set_child(Some(&controls));
    let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sidebar.append(&controls_scroll);
    sidebar.append(&footer);
    // Same adjustable split pane as the edit mode tools panel: users can
    // drag the divider to give the controls or the canvas more room, the
    // panel starts at the same 360px width and never shrinks below 320px.
    let body = gtk::Paned::new(gtk::Orientation::Horizontal);
    body.set_hexpand(true);
    body.set_vexpand(true);
    body.set_position(360);
    body.set_resize_start_child(false);
    body.set_shrink_start_child(false);
    // Keep a generous drag target but render just one visible separator line.
    body.add_css_class("collage-editor-paned");
    body.set_wide_handle(true);
    body.set_start_child(Some(&sidebar));
    body.set_end_child(Some(&aspect_frame));
    root.append(&body);
    CollageEditor {
        root,
        saved_photo_id,
        project,
        canvas,
        frames,
        status,
        hooks,
    }
}

/// The border is painted as an overlay *above* the photo, never as a GTK
/// CSS border. A CSS border consumes space in GtkFrame and shifts the child.
/// It fills the tile plan's border band, exactly the band the export paints:
/// from the tile's rounded edge to an inner rounded rectangle one stroke in.
fn draw_collage_border(
    context: &gtk::cairo::Context,
    width: i32,
    height: i32,
    color: PhotoBorder,
    stroke: i32,
    radius: f32,
) {
    let Some(rgb) = color.rgb() else {
        return;
    };
    if width < 2 || height < 2 || stroke <= 0 {
        return;
    }
    let Some(band) =
        super::tile_plan::border_band(width as u32, height as u32, radius, stroke as u32)
    else {
        return;
    };
    let w = width as f64;
    let h = height as f64;
    let inset = band.inset as f64;
    context.new_path();
    rounded_rect_path(
        context,
        0.0,
        0.0,
        w,
        h,
        band.outer_rx as f64,
        band.outer_ry as f64,
    );
    rounded_rect_path(
        context,
        inset,
        inset,
        w - 2.0 * inset,
        h - 2.0 * inset,
        band.inner_rx as f64,
        band.inner_ry as f64,
    );
    context.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
    context.set_source_rgb(
        rgb[0] as f64 / 255.0,
        rgb[1] as f64 / 255.0,
        rgb[2] as f64 / 255.0,
    );
    let _ = context.fill();
}

/// A rectangle with elliptical corners, as one closed sub-path.
fn rounded_rect_path(
    context: &gtk::cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    rx: f64,
    ry: f64,
) {
    if rx <= 0.0 || ry <= 0.0 {
        context.rectangle(x, y, w, h);
        return;
    }
    use std::f64::consts::{FRAC_PI_2, PI};
    context.new_sub_path();
    for (cx, cy, start) in [
        (x + w - rx, y + ry, -FRAC_PI_2),
        (x + w - rx, y + h - ry, 0.0),
        (x + rx, y + h - ry, FRAC_PI_2),
        (x + rx, y + ry, PI),
    ] {
        context.save().ok();
        context.translate(cx, cy);
        context.scale(rx, ry);
        context.arc(0.0, 0.0, 1.0, start, start + FRAC_PI_2);
        context.restore().ok();
    }
    context.close_path();
}

fn set_preview_corner_class(widget: &impl IsA<gtk::Widget>, previous: &Cell<i32>, step: i32) {
    let old = previous.replace(step);
    if old == step {
        return;
    }
    if old > 0 {
        widget.remove_css_class(&format!("collage-photo-radius-{old}"));
    }
    if step > 0 {
        widget.add_css_class(&format!("collage-photo-radius-{step}"));
    }
}

/// Vector-only pictograms based on the screensaver style previews.
/// Their different shapes explain the layout before the user selects it.
fn collage_layout_preview(kind: LayoutKind) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(82);
    area.set_content_height(49);
    area.set_draw_func(move |_, cr, width, height| {
        if width <= 0 || height <= 0 {
            return;
        }
        cr.scale(width as f64 / 82.0, height as f64 / 49.0);
        let rect = |x: f64, y: f64, w: f64, h: f64, rgb: (f64, f64, f64)| {
            cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
            cr.rectangle(x, y, w, h);
            let _ = cr.fill();
        };
        let photo = |x: f64, y: f64, w: f64, h: f64, tint: usize| {
            let sky = [
                (0.42, 0.68, 0.80),
                (0.78, 0.61, 0.47),
                (0.49, 0.66, 0.63),
                (0.57, 0.57, 0.79),
            ][tint % 4];
            let ground = [
                (0.25, 0.42, 0.38),
                (0.55, 0.42, 0.28),
                (0.29, 0.45, 0.37),
                (0.40, 0.38, 0.58),
            ][tint % 4];
            rect(x, y, w, h, sky);
            rect(x, y + h * 0.65, w, h * 0.35, ground);
            rect(
                x + w * 0.70,
                y + h * 0.13,
                w * 0.12,
                h * 0.15,
                (0.98, 0.86, 0.61),
            );
        };
        rect(0.0, 0.0, 82.0, 49.0, (0.16, 0.19, 0.24));
        match kind {
            LayoutKind::Mosaic => {
                photo(2.0, 2.0, 32.0, 45.0, 0);
                photo(36.0, 2.0, 44.0, 19.0, 1);
                photo(36.0, 23.0, 21.0, 24.0, 2);
                photo(59.0, 23.0, 21.0, 24.0, 3);
            }
            LayoutKind::SmartMosaic => {
                photo(2.0, 2.0, 56.0, 29.0, 0);
                photo(60.0, 2.0, 20.0, 45.0, 1);
                photo(2.0, 33.0, 56.0, 14.0, 2);
            }
            LayoutKind::Grid => {
                for row in 0..2 {
                    for col in 0..3 {
                        photo(
                            2.0 + col as f64 * 27.0,
                            2.0 + row as f64 * 24.0,
                            25.0,
                            21.0,
                            row * 3 + col,
                        );
                    }
                }
            }
        }
    });
    area
}

/// Compact GTK4 radio-like colour blocks. Only the colour is visible;
/// descriptive hover tips and keyboard focus retain discoverability.
fn colour_swatch_picker(options: &[(&str, &str)]) -> (gtk::Box, Vec<gtk::ToggleButton>) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    row.set_hexpand(true);
    row.set_homogeneous(true);
    let mut buttons: Vec<gtk::ToggleButton> = Vec::with_capacity(options.len());
    for &(tooltip, css_class) in options {
        let button = gtk::ToggleButton::new();
        button.add_css_class("collage-color-swatch");
        button.add_css_class(css_class);
        button.set_hexpand(true);
        button.set_tooltip_text(Some(tooltip));
        if let Some(first) = buttons.first() {
            button.set_group(Some(first));
        }
        if css_class == "collage-swatch-none" {
            button.set_child(Some(&gtk::Image::from_icon_name("edit-clear-symbolic")));
        }
        row.append(&button);
        buttons.push(button);
    }
    (row, buttons)
}

/// The collage canvas and photo letterboxes share one background. Updating
/// their classes in place preserves the photo widgets and sharper textures.
fn update_preview_background(
    canvas: &gtk::Fixed,
    frames: &Rc<RefCell<Vec<PreviewFrame>>>,
    background: Background,
) {
    let classes = ["collage-white", "collage-black", "collage-light-gray"];
    let selected = match background {
        Background::White => "collage-white",
        Background::Black => "collage-black",
        Background::LightGray => "collage-light-gray",
    };
    for class in classes {
        canvas.remove_css_class(class);
    }
    canvas.add_css_class(selected);
    for frame in frames.borrow().iter() {
        for class in classes {
            frame.outer.remove_css_class(class);
        }
        frame.outer.add_css_class(selected);
    }
}

fn labelled_control_row(label_text: &str, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let label = gtk::Label::new(Some(label_text));
    label.set_halign(gtk::Align::Start);
    label.set_hexpand(true);
    row.append(&label);
    row.append(control);
    row
}

fn add_section_label(parent: &gtk::Box, text: &str) {
    // Same section heading construction as the edit mode panels: small,
    // bold, dimmed uppercase text (pass the text already uppercased).
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_margin_top(8);
    label.add_css_class("heading");
    label.add_css_class("edit-section-label");
    parent.append(&label);
}

fn photo_count_text(count: usize) -> String {
    if count == 1 {
        "1 photo".to_string()
    } else {
        format!("{count} photos")
    }
}

fn icon_label_button(icon: &str, label: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::new();
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    content.set_halign(gtk::Align::Center);
    let image = gtk::Image::from_icon_name(icon);
    if icon == "list-add-symbolic" {
        image.set_pixel_size(12);
    }
    content.append(&image);
    content.append(&gtk::Label::new(Some(label)));
    button.set_child(Some(&content));
    button.set_tooltip_text(Some(tooltip));
    button
}

/// Borderless menu entry for the per-tile popover menu.
fn flat_menu_button(icon: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::new();
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    content.set_halign(gtk::Align::Center);
    content.append(&gtk::Image::from_icon_name(icon));
    content.append(&gtk::Label::new(Some(label)));
    button.set_child(Some(&content));
    button.add_css_class("flat");
    button
}

/// A small title above a control, for compact side-by-side rows where a
/// full-width section label would waste a row.
fn titled_control(title: &str, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 3);
    let label = gtk::Label::new(Some(title));
    label.set_halign(gtk::Align::Start);
    label.add_css_class("dim-label");
    label.add_css_class("caption");
    column.append(&label);
    column.append(control);
    column
}

fn refresh_preview(
    canvas: &gtk::Fixed,
    frames: &Rc<RefCell<Vec<PreviewFrame>>>,
    project: &Rc<RefCell<CollageProject>>,
    hooks: &TileHooks,
) {
    // Same photos in the same order (layout, canvas, Fit, Reset, Spacing):
    // keep every tile widget and its texture and only move the tiles. A
    // rebuild re-creates widgets and reloads pictures for each photo.
    {
        let data = project.borrow();
        let same_tiles = {
            let frames = frames.borrow();
            !frames.is_empty()
                && frames.len() == data.items.len()
                && frames
                    .iter()
                    .zip(&data.items)
                    .all(|(frame, item)| frame.photo_id == item.photo.id)
        };
        if same_tiles {
            update_preview_background(canvas, frames, data.background);
            update_geometry(canvas, frames, &data);
            return;
        }
    }
    rebuild_preview(canvas, frames, project, hooks);
}

/// Re-create every tile: photos were added, removed, reordered or edited.
fn rebuild_preview(
    canvas: &gtk::Fixed,
    frames: &Rc<RefCell<Vec<PreviewFrame>>>,
    project: &Rc<RefCell<CollageProject>>,
    hooks: &TileHooks,
) {
    let generation = PREVIEW_GENERATION.with(|cell| {
        let value = cell.get().wrapping_add(1);
        cell.set(value);
        value
    });
    while let Some(child) = canvas.first_child() {
        canvas.remove(&child);
    }
    frames.borrow_mut().clear();
    canvas.remove_css_class("collage-white");
    canvas.remove_css_class("collage-black");
    canvas.remove_css_class("collage-light-gray");
    let project_data = project.borrow();
    canvas.add_css_class(match project_data.background {
        Background::White => "collage-white",
        Background::Black => "collage-black",
        Background::LightGray => "collage-light-gray",
    });

    for (index, item) in project_data.items.iter().enumerate() {
        let frame = gtk::Frame::new(None);
        frame.add_css_class("collage-photo");
        // In Contain mode GtkPicture leaves the letterbox transparent. Put
        // that background on the rounded, clipping tile rather than on the
        // picture so its corners are part of the tile too.
        frame.add_css_class(match project_data.background {
            Background::White => "collage-white",
            Background::Black => "collage-black",
            Background::LightGray => "collage-light-gray",
        });
        frame.set_overflow(if project_data.round_corners {
            gtk::Overflow::Hidden
        } else {
            gtk::Overflow::Visible
        });
        if project_data.round_corners {
            frame.add_css_class("collage-photo-rounded");
        }
        let tile = gtk::Overlay::new();
        let inner = gtk::Fixed::new();
        inner.set_hexpand(true);
        inner.set_vexpand(true);
        tile.set_child(Some(&inner));
        // The overlay never contributes to layout and cannot consume pointer
        // events; mouse drag and context actions continue to reach the frame.
        let border = gtk::DrawingArea::new();
        border.set_hexpand(true);
        border.set_vexpand(true);
        border.set_halign(gtk::Align::Fill);
        border.set_valign(gtk::Align::Fill);
        border.set_can_target(false);
        let border_project = project.clone();
        let border_px = Rc::new(Cell::new(0));
        let border_stroke = border_px.clone();
        border.set_draw_func(move |_, cr, width, height| {
            let data = border_project.borrow();
            let radius = super::tile_plan::radius(&data);
            draw_collage_border(cr, width, height, data.border, border_stroke.get(), radius);
        });
        tile.add_overlay(&border);
        tile.set_measure_overlay(&border, false);
        let picture = gtk::Picture::new();
        // Fit content inside a full-size tile, matching the export's
        // aspect-preserving contain geometry.
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_can_shrink(true);
        picture.set_hexpand(true);
        picture.set_vexpand(true);
        let sharp = PREVIEW_SHARP_CACHE.with(|cache| {
            cache
                .borrow()
                .get(&(
                    item.photo.path.clone(),
                    item.photo.library_rotation,
                    item.photo.edit_recipe.clone(),
                ))
                .cloned()
        });
        if let Some(sharp) = sharp.as_ref() {
            picture.set_paintable(Some(sharp));
        } else if let Some(path) = item
            .photo
            .thumbnail_path
            .as_deref()
            .filter(|path| std::path::Path::new(path).is_file())
        {
            if let Some(rotated) = crate::photo_texture::edited_thumbnail(
                path,
                item.photo.library_rotation,
                &item.photo.edit_recipe,
            ) {
                picture.set_paintable(Some(&rotated));
            } else {
                picture.set_filename(Some(path));
            }
        } else {
            picture.set_paintable(gtk::gdk::Paintable::NONE);
            picture.set_tooltip_text(Some("Thumbnail unavailable"));
        }
        // The cached thumbnail is only 320 px; for the canvas tile decode a
        // sharper source from the original off-thread and swap it in.
        if sharp.is_none() {
            schedule_preview_sharpen(
                picture.clone(),
                item.photo.path.clone(),
                item.photo.library_rotation,
                item.photo.edit_recipe.clone(),
                generation,
            );
        }
        let photo_frame = gtk::Frame::new(None);
        photo_frame.add_css_class("collage-contained-photo");
        photo_frame.set_child(Some(&picture));
        inner.put(&photo_frame, 0.0, 0.0);
        let offline_badge = gtk::Label::new(Some("!"));
        offline_badge.set_halign(gtk::Align::Start);
        offline_badge.set_valign(gtk::Align::Start);
        offline_badge.set_margin_top(8);
        offline_badge.set_margin_start(8);
        offline_badge.add_css_class("offline-badge");
        offline_badge.set_tooltip_text(Some("Original photo offline"));
        offline_badge.set_visible(!crate::source::folder_available(item.photo.folder_id));
        tile.add_overlay(&offline_badge);
        frame.set_child(Some(&tile));
        canvas.put(&frame, 0.0, 0.0);
        frame.set_cursor_from_name(Some("grab"));
        let drag = gtk::GestureDrag::new();
        let drag_start = Rc::new(Cell::new((0.0, 0.0)));
        let drop_target = Rc::new(Cell::new(None::<usize>));
        let frame_for_begin = frame.clone();
        let drop_target_for_begin = drop_target.clone();
        let drag_start_for_begin = drag_start.clone();
        drag.connect_drag_begin(move |_, start_x, start_y| {
            drag_start_for_begin.set((start_x, start_y));
            drop_target_for_begin.set(None);
            frame_for_begin.set_cursor_from_name(Some("grabbing"));
            frame_for_begin.add_css_class("collage-dragging");
        });
        let project_for_update = project.clone();
        let canvas_for_update = canvas.clone();
        let frames_for_update = frames.clone();
        let drop_target_for_update = drop_target.clone();
        let drag_start_for_update = drag_start.clone();
        drag.connect_drag_update(move |_, offset_x, offset_y| {
            let width = canvas_for_update.width().max(1) as f64;
            let height = canvas_for_update.height().max(1) as f64;
            let (start_x, start_y) = drag_start_for_update.get();
            let project = project_for_update.borrow();
            let Some(source) = project.items.get(index) else {
                return;
            };
            let pointer_x = source.x as f64 * width + start_x + offset_x;
            let pointer_y = source.y as f64 * height + start_y + offset_y;
            let normalized_x = pointer_x / width;
            let normalized_y = pointer_y / height;
            let target = project
                .items
                .iter()
                .enumerate()
                .rev()
                .find(|(candidate, item)| {
                    *candidate != index
                        && normalized_x >= item.x as f64
                        && normalized_x <= (item.x + item.width) as f64
                        && normalized_y >= item.y as f64
                        && normalized_y <= (item.y + item.height) as f64
                })
                .map(|(candidate, _)| candidate);
            let previous = drop_target_for_update.replace(target);
            if previous != target {
                if let Some(previous) = previous {
                    if let Some(frame) = frames_for_update.borrow().get(previous) {
                        frame.outer.remove_css_class("collage-drop-target");
                    }
                }
                if let Some(target) = target {
                    if let Some(frame) = frames_for_update.borrow().get(target) {
                        frame.outer.add_css_class("collage-drop-target");
                    }
                }
            }
        });
        let project_for_end = project.clone();
        let canvas_for_end = canvas.clone();
        let frames_for_end = frames.clone();
        let frame_for_end = frame.clone();
        let drop_target_for_end = drop_target.clone();
        drag.connect_drag_end(move |_, offset_x, offset_y| {
            frame_for_end.set_cursor_from_name(Some("grab"));
            frame_for_end.remove_css_class("collage-dragging");
            if let Some(target) = drop_target_for_end.take() {
                if let Some(frame) = frames_for_end.borrow().get(target) {
                    frame.outer.remove_css_class("collage-drop-target");
                }
            }
            let width = canvas_for_end.width().max(1) as f64;
            let height = canvas_for_end.height().max(1) as f64;
            let (start_x, start_y) = drag_start.get();
            let mut project = project_for_end.borrow_mut();
            let Some(source) = project.items.get(index) else {
                return;
            };
            let pointer_x = source.x as f64 * width + start_x + offset_x;
            let pointer_y = source.y as f64 * height + start_y + offset_y;
            let normalized_x = pointer_x / width;
            let normalized_y = pointer_y / height;
            let target = project
                .items
                .iter()
                .enumerate()
                .rev()
                .find(|(candidate, item)| {
                    *candidate != index
                        && normalized_x >= item.x as f64
                        && normalized_x <= (item.x + item.width) as f64
                        && normalized_y >= item.y as f64
                        && normalized_y <= (item.y + item.height) as f64
                })
                .map(|(candidate, _)| candidate);
            if let Some(target) = target {
                project.swap_item_positions(index, target);
            }
            update_geometry(&canvas_for_end, &frames_for_end, &project);
        });
        frame.add_controller(drag);
        // Right-click a tile for per-photo actions. The drag gesture above
        // only claims button 1, so the two controllers coexist.
        let menu = gtk::GestureClick::new();
        menu.set_button(3);
        {
            let project = project.clone();
            let canvas = canvas.clone();
            let frames = frames.clone();
            let frame_for_menu = frame.clone();
            let open_edit = hooks.open_edit.clone();
            let hooks = hooks.clone();
            let photo_id = item.photo.id;
            menu.connect_pressed(move |_, _, x, y| {
                let popover = gtk::Popover::new();
                let menu_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
                menu_box.set_margin_top(6);
                menu_box.set_margin_bottom(6);
                menu_box.set_margin_start(6);
                menu_box.set_margin_end(6);
                let edit_photo = flat_menu_button("document-edit-symbolic", "Edit Photo");
                let rotate_cw =
                    flat_menu_button("object-rotate-right-symbolic", "Rotate Clockwise");
                let rotate_ccw =
                    flat_menu_button("object-rotate-left-symbolic", "Rotate Counter-Clockwise");
                let remove = flat_menu_button("edit-delete-symbolic", "Remove Photo");
                menu_box.append(&edit_photo);
                menu_box.append(&rotate_cw);
                menu_box.append(&rotate_ccw);
                menu_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                menu_box.append(&remove);
                popover.set_child(Some(&menu_box));
                popover.set_parent(&frame_for_menu);
                let pointing = gtk::gdk::Rectangle::new(x as i32 - 8, y as i32 - 8, 16, 16);
                popover.set_pointing_to(Some(&pointing));
                popover.connect_closed(|popover| popover.unparent());
                {
                    let open_edit = open_edit.clone();
                    let popover = popover.clone();
                    edit_photo.connect_clicked(move |_| {
                        popover.popdown();
                        open_edit(photo_id);
                    });
                }
                {
                    let project = project.clone();
                    let canvas = canvas.clone();
                    let frames = frames.clone();
                    let popover = popover.clone();
                    rotate_cw.connect_clicked(move |_| {
                        {
                            let mut project_data = project.borrow_mut();
                            if let Some(item) = project_data.items.get_mut(index) {
                                item.rotation = (item.rotation + 90.0) % 360.0;
                            }
                        }
                        update_geometry(&canvas, &frames, &project.borrow());
                        popover.popdown();
                    });
                }
                {
                    let project = project.clone();
                    let canvas = canvas.clone();
                    let frames = frames.clone();
                    let popover = popover.clone();
                    rotate_ccw.connect_clicked(move |_| {
                        {
                            let mut project_data = project.borrow_mut();
                            if let Some(item) = project_data.items.get_mut(index) {
                                item.rotation = (item.rotation + 270.0) % 360.0;
                            }
                        }
                        update_geometry(&canvas, &frames, &project.borrow());
                        popover.popdown();
                    });
                }
                {
                    let project = project.clone();
                    let canvas = canvas.clone();
                    let frames = frames.clone();
                    let popover = popover.clone();
                    let hooks = hooks.clone();
                    remove.connect_clicked(move |_| {
                        {
                            let mut project_data = project.borrow_mut();
                            if index < project_data.items.len() {
                                project_data.items.remove(index);
                                project_data.relayout();
                            }
                        }
                        refresh_preview(&canvas, &frames, &project, &hooks);
                        popover.popdown();
                    });
                }
                popover.popup();
            });
        }
        frame.add_controller(menu);
        frames.borrow_mut().push(PreviewFrame {
            photo_id: item.photo.id,
            outer: frame.upcast(),
            inner,
            photo: photo_frame,
            picture,
            outer_radius: Cell::new(0),
            photo_radius: Cell::new(0),
            border,
            border_px,
        });
    }

    update_geometry(canvas, frames, &project_data);
}

fn update_geometry(
    canvas: &gtk::Fixed,
    frames: &Rc<RefCell<Vec<PreviewFrame>>>,
    project: &CollageProject,
) {
    let (width, height) = preview_geometry_size(canvas);
    if width < 1.0 || height < 1.0 {
        return; // Wait for the first real allocation; never invent a minimum.
    }
    let border_px = super::tile_plan::stroke(project, width as u32, height as u32) as i32;
    // Log only when geometry inputs change, rather than every frame clock tick.
    let trace_key = if super::tile_plan::trace_enabled() {
        Some(format!(
            "{}x{} layout={:?} keep={} radius={} border={:?}/{} spacing={} items={:?}",
            width as i32,
            height as i32,
            project.layout,
            project.keep_photo_aspect,
            project.corner_radius,
            project.border,
            project.border_width,
            project.spacing,
            project
                .items
                .iter()
                .map(|item| (
                    item.photo.id,
                    item.x.to_bits(),
                    item.y.to_bits(),
                    item.width.to_bits(),
                    item.height.to_bits(),
                    item.rotation.to_bits()
                ))
                .collect::<Vec<_>>()
        ))
    } else {
        None
    };
    let should_log = trace_key.as_ref().is_some_and(|key| {
        LAST_GEOMETRY_TRACE.with(|last| {
            let mut last = last.borrow_mut();
            if last.as_ref() == Some(key) {
                false
            } else {
                *last = Some(key.clone());
                true
            }
        })
    });
    if should_log {
        eprintln!(
            "PIC_COLLAGE_TRACE preview_canvas={}x{} layout={:?} keep={} border={:?} stroke={} radius={:.3} spacing={:.4} count={}",
            width as i32, height as i32, project.layout, project.keep_photo_aspect,
            project.border, border_px, project.corner_radius, project.spacing, project.items.len()
        );
    }
    for (item, preview) in project.items.iter().zip(frames.borrow().iter()) {
        // The export draws this same plan (render.rs).
        let plan = super::tile_plan::TilePlan::of(project, item, width as u32, height as u32);
        let g = plan.geometry;
        let x = g.x as f64;
        let y = g.y as f64;
        let w = g.w as i32;
        let h = g.h as i32;
        let radius_step = ((plan.radius * 200.0).round() as i32).clamp(0, PREVIEW_CORNER_STEPS);
        preview.outer.set_overflow(if radius_step > 0 {
            gtk::Overflow::Hidden
        } else {
            gtk::Overflow::Visible
        });
        set_preview_corner_class(&preview.outer, &preview.outer_radius, radius_step);
        preview.outer.set_size_request(w, h);
        preview.border_px.set(plan.stroke as i32);
        preview.border.queue_draw();
        if should_log {
            eprintln!(
                "PIC_COLLAGE_TRACE preview_tile id={} slot=({},{},{}x{}) visible=({},{},{}x{}) center=({:.2},{:.2}) rounded={:.3} stroke={} turns={}",
                item.photo.id, g.slot_x, g.slot_y, g.slot_w, g.slot_h,
                g.x, g.y, g.w, g.h,
                g.x as f64 + g.w as f64 / 2.0,
                g.y as f64 + g.h as f64 / 2.0,
                plan.radius, plan.stroke, plan.quarter_turns
            );
        }
        // Where the photo sits in the upright tile; the widget is laid out
        // unturned and turned about its centre, so a sideways photo stays
        // inside its own tile.
        let source_w = (item.photo.aspect_ratio.max(0.01) * 1_000_000.0).round() as u32;
        let (cx, cy, cw, ch) = plan.content_rect(source_w, 1_000_000);
        let (pw, ph) = if plan.turned_sideways() {
            (ch, cw)
        } else {
            (cw, ch)
        };
        if should_log {
            eprintln!(
                "PIC_COLLAGE_TRACE preview_content id={} fit={} photo=({},{},{}x{})",
                item.photo.id, plan.contain, cx, cy, cw, ch,
            );
        }
        preview.photo.set_size_request(pw as i32, ph as i32);
        preview.picture.set_content_fit(if plan.contain {
            gtk::ContentFit::Fill
        } else {
            gtk::ContentFit::Cover
        });
        let left = cx as f32 + cw as f32 / 2.0 - pw as f32 / 2.0;
        let top = cy as f32 + ch as f32 / 2.0 - ph as f32 / 2.0;
        // A fitted photo gets its own rounded corners, as in the export.
        let photo_step = if plan.contain { radius_step } else { 0 };
        preview.photo.set_overflow(if photo_step > 0 {
            gtk::Overflow::Hidden
        } else {
            gtk::Overflow::Visible
        });
        set_preview_corner_class(&preview.photo, &preview.photo_radius, photo_step);
        canvas.move_(&preview.outer, x, y);
        if plan.quarter_turns > 0 {
            let transform = gtk::gsk::Transform::new()
                .translate(&gtk::graphene::Point::new(left, top))
                .translate(&gtk::graphene::Point::new(pw as f32 / 2.0, ph as f32 / 2.0))
                .rotate(90.0 * plan.quarter_turns as f32)
                .translate(&gtk::graphene::Point::new(
                    -(pw as f32 / 2.0),
                    -(ph as f32 / 2.0),
                ));
            preview
                .inner
                .set_child_transform(&preview.photo, Some(&transform));
        } else {
            // GtkFixed's move is its child transform: a plain translation.
            preview.inner.move_(&preview.photo, left as f64, top as f64);
        }
    }
}

// The canvas contains explicit tile sizes, but none may contribute to the
// editor/window minimum. The ordinary child measures zero; the overlay canvas
// receives exactly the allocation that GtkAspectFrame has fitted to its parent.
fn preview_bounds(canvas: &gtk::Fixed) -> gtk::Overlay {
    let bounds = gtk::Overlay::new();
    bounds.set_child(Some(&gtk::DrawingArea::new()));
    bounds.add_overlay(canvas);
    bounds.set_measure_overlay(canvas, false);
    bounds.set_clip_overlay(canvas, true);
    bounds.connect_get_child_position(|bounds, _| {
        Some(gtk::gdk::Rectangle::new(
            0,
            0,
            bounds.width(),
            bounds.height(),
        ))
    });
    bounds
}

fn preview_geometry_size(canvas: &gtk::Fixed) -> (f32, f32) {
    // The allocation already accounts for headers, sidebar, controls, margins
    // and canvas CSS. Do not feed a whole-window height estimate back into it.
    (canvas.width().max(0) as f32, canvas.height().max(0) as f32)
}

#[cfg(test)]
mod sizing_tests {
    use super::*;
    use crate::collage::model::{CollageItem, CollagePhoto};

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn spacing_changes_do_not_propagate_preview_minimum_or_rebuild_tiles() {
        adw::init().expect("GTK display required");
        let window = gtk::Window::new();
        let editor = build(
            &window,
            Vec::new(),
            Rc::new(|| {}),
            Rc::new(|| {}),
            None,
            Rc::new(|_| {}),
        );
        editor.project.borrow_mut().items = (0..9)
            .map(|i| CollageItem {
                photo: CollagePhoto {
                    id: i,
                    folder_id: None,
                    path: String::new(),
                    filename: String::new(),
                    thumbnail_path: None,
                    library_rotation: 0,
                    edit_recipe: String::new(),
                    aspect_ratio: if i % 2 == 0 { 1.5 } else { 0.65 },
                    visual_weight: 0.5,
                },
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
                rotation: 0.0,
                z: i as usize,
            })
            .collect();
        editor.project.borrow_mut().relayout();
        {
            let mut project = editor.project.borrow_mut();
            project.border = PhotoBorder::Black;
            project.border_width = 0.025;
        }
        refresh_preview(
            &editor.canvas,
            &editor.frames,
            &editor.project,
            &editor.hooks,
        );
        let tiles = editor
            .frames
            .borrow()
            .iter()
            .map(|f| f.outer.clone())
            .collect::<Vec<_>>();
        // The start pane contains a sidebar (scrolling settings and fixed
        // footer). Find the spacing scale in the scrolling settings.
        let controls = editor
            .root
            .first_child()
            .unwrap()
            .downcast::<gtk::Paned>()
            .unwrap()
            .start_child()
            .unwrap()
            .downcast::<gtk::Box>()
            .unwrap()
            .first_child()
            .unwrap()
            .downcast::<gtk::ScrolledWindow>()
            .unwrap()
            .child()
            .and_then(|child| child.downcast::<gtk::Viewport>().ok())
            .and_then(|viewport| viewport.child())
            .expect("collage controls box");
        let mut child = controls.first_child();
        let spacing = loop {
            let widget = child.expect("Spacing control");
            if widget
                .clone()
                .downcast::<gtk::Label>()
                .is_ok_and(|l| l.text() == "Spacing")
            {
                break widget
                    .next_sibling()
                    .unwrap()
                    .downcast::<gtk::Scale>()
                    .unwrap();
            }
            child = widget.next_sibling();
        };
        let toast = adw::ToastOverlay::new();
        toast.set_child(Some(&editor.root));
        // Regression: the controls column must not leak its tall minimum
        // into the editor's size request. A 1366x768 window leaves roughly
        // 660px for the page stack once the header bar and the shared 58px
        // bottom bar are subtracted; GtkStack requests the max over all
        // pages (hidden ones included), so an unbounded editor minimum
        // pushes the bottom bar offscreen. The column scrolls instead.
        let (min_height, ..) = toast.measure(gtk::Orientation::Vertical, 1200);
        assert!(
            min_height <= 200,
            "collage editor minimum height {min_height} must stay bounded so short windows keep the bottom bar visible"
        );
        let (min_width, ..) = toast.measure(gtk::Orientation::Horizontal, -1);
        assert!(
            min_width <= 1200,
            "collage editor minimum width {min_width} must fit a 1366px window"
        );
        let baseline = toast.measure(gtk::Orientation::Vertical, 1200).0;
        let footer = editor
            .root
            .first_child()
            .unwrap()
            .downcast::<gtk::Paned>()
            .unwrap()
            .start_child()
            .unwrap()
            .downcast::<gtk::Box>()
            .unwrap()
            .last_child()
            .expect("fixed collage action footer");
        for (width, height) in [(1200, 800), (900, 720), (1400, 850), (900, 560)] {
            toast.allocate(width, height, -1, None);
            assert!(footer.height() > 0, "collage footer must stay visible");
            assert!(footer.height() <= height, "collage footer must fit");
            // Manual allocation has no frame clock; perform the resize tick
            // that the live canvas runs before painting each new allocation.
            update_geometry(&editor.canvas, &editor.frames, &editor.project.borrow());
            assert!(editor.canvas.width() > 0 && editor.canvas.height() > 0);
            // Test the regression reported on Fedora: toggling a border may
            // repaint over the photo but must never move, resize or rebuild a
            // tile (CSS borders used to consume GtkFrame content space).
            let baseline_tiles = editor
                .frames
                .borrow()
                .iter()
                .map(|frame| (frame.outer.width_request(), frame.outer.height_request()))
                .collect::<Vec<_>>();
            for color in [
                PhotoBorder::None,
                PhotoBorder::White,
                PhotoBorder::Black,
                PhotoBorder::Grey,
            ] {
                {
                    let mut data = editor.project.borrow_mut();
                    data.border = color;
                    data.border_width = 0.04;
                }
                update_geometry(&editor.canvas, &editor.frames, &editor.project.borrow());
                for (frame, original) in editor.frames.borrow().iter().zip(&baseline_tiles) {
                    assert_eq!(
                        (frame.outer.width_request(), frame.outer.height_request()),
                        *original,
                        "border {:?} changed the frame size",
                        color
                    );
                    assert_eq!(
                        frame.border.width_request(),
                        -1,
                        "border overlay must not request a tile size"
                    );
                }
            }
            {
                let mut data = editor.project.borrow_mut();
                data.border = PhotoBorder::Black;
                data.border_width = 0.025;
            }
            update_geometry(&editor.canvas, &editor.frames, &editor.project.borrow());
            // Every tile, large or small, gets exactly the same pixel stroke
            // at this canvas allocation. It may scale when the canvas resizes.
            let frame_borders = editor.frames.borrow();
            let expected = frame_borders[0].border_px.get();
            assert!(expected > 0, "black outline must be applied");
            assert!(
                frame_borders
                    .iter()
                    .all(|frame| frame.border_px.get() == expected),
                "different-sized collage photos must have identical border widths"
            );
            drop(frame_borders);
            for step in (0..=20).chain((0..20).rev()) {
                spacing.set_value(step as f64 * 0.004);
                toast.allocate(width, height, -1, None);
                assert_eq!(toast.measure(gtk::Orientation::Vertical, width).0, baseline);
                assert!(editor.canvas.height() <= height);
                assert!(editor.canvas.width() <= width);
                for (frame, original) in editor.frames.borrow().iter().zip(&tiles) {
                    assert_eq!(&frame.outer, original);
                    assert!(frame.outer.width_request() <= editor.canvas.width());
                    assert!(
                        frame.outer.height_request() <= editor.canvas.height(),
                        "step={step} bounds={width}x{height} requested={} canvas={}x{}",
                        frame.outer.height_request(),
                        editor.canvas.width(),
                        editor.canvas.height()
                    );
                }
            }
        }
        window.close();
    }
}

/// Export options dialog (format, quality, size), then the destination
/// file chooser, then the background render with a completion dialog.
fn choose_export_path(
    window: &gtk::Window,
    project: Rc<RefCell<CollageProject>>,
    saved_photo_id: Rc<Cell<Option<i64>>>,
) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_spacing(12);
    content.set_margin_top(18);
    content.set_margin_bottom(6);
    content.set_margin_start(18);
    content.set_margin_end(18);

    let grid = gtk::Grid::new();
    grid.set_row_spacing(12);
    grid.set_column_spacing(12);

    fn grid_label(text: &str) -> gtk::Label {
        let label = gtk::Label::new(Some(text));
        label.set_xalign(0.0);
        label
    }

    // Format: JPEG (default) or PNG.
    let jpeg_toggle = gtk::ToggleButton::with_label("JPEG");
    jpeg_toggle.set_active(true);
    let png_toggle = gtk::ToggleButton::with_label("PNG");
    png_toggle.set_group(Some(&jpeg_toggle));
    let format_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    format_row.add_css_class("linked");
    format_row.append(&jpeg_toggle);
    format_row.append(&png_toggle);
    grid.attach(&grid_label("Format"), 0, 0, 1, 1);
    grid.attach(&format_row, 1, 0, 1, 1);

    // Quality: JPEG only, dimmed for PNG.
    let quality_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 60.0, 100.0, 1.0);
    quality_scale.set_value(92.0);
    quality_scale.set_digits(0);
    quality_scale.set_draw_value(false);
    quality_scale.set_hexpand(true);
    let quality_value = gtk::Label::new(Some("92"));
    quality_value.set_width_request(30);
    quality_value.add_css_class("dim-label");
    quality_value.add_css_class("edit-adjustment-value");
    let quality_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    quality_row.append(&quality_scale);
    quality_row.append(&quality_value);
    grid.attach(&grid_label("Quality"), 0, 1, 1, 1);
    grid.attach(&quality_row, 1, 1, 1, 1);
    {
        let quality_scale = quality_scale.clone();
        let quality_value = quality_value.clone();
        quality_scale.connect_value_changed(move |scale| {
            quality_value.set_text(&format!("{:.0}", scale.value()));
        });
        let quality_scale = quality_scale.clone();
        png_toggle.connect_toggled(move |toggle| {
            quality_scale.set_sensitive(!toggle.is_active());
        });
    }

    // Long-edge size presets; the render clamps to the collage aspect.
    let size = gtk::DropDown::from_strings(&[
        "4K (3840 px)",
        "2048 px",
        "Full HD (1920 px)",
        "HD (1280 px)",
    ]);
    size.set_selected(0);
    grid.attach(&grid_label("Size"), 0, 2, 1, 1);
    grid.attach(&size, 1, 2, 1, 1);

    content.append(&grid);
    let dialog = adw::AlertDialog::builder()
        .heading(if saved_photo_id.get().is_some() {
            "Save Collage"
        } else {
            "Export Collage"
        })
        .extra_child(&content)
        .close_response("cancel")
        .default_response("export")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("export", "Export");
    dialog.set_response_appearance("export", adw::ResponseAppearance::Suggested);
    {
        let window = window.clone();
        let project = project.clone();
        let png_toggle = png_toggle.clone();
        let quality_scale = quality_scale.clone();
        let size = size.clone();
        dialog.connect_response(Some("export"), move |_, _| {
            let options = super::render::ExportOptions {
                max_edge: match size.selected() {
                    1 => 2048,
                    2 => 1920,
                    3 => 1280,
                    _ => 3840,
                },
                format: if png_toggle.is_active() {
                    super::render::ExportFormat::Png
                } else {
                    super::render::ExportFormat::Jpeg
                },
                jpeg_quality: quality_scale.value().round().clamp(60.0, 100.0) as u8,
            };
            choose_export_destination(&window, project.clone(), options, saved_photo_id.clone());
        });
    }
    dialog.present(Some(window));
}

fn choose_export_destination(
    window: &gtk::Window,
    project: Rc<RefCell<CollageProject>>,
    options: super::render::ExportOptions,
    saved_photo_id: Rc<Cell<Option<i64>>>,
) {
    let extension = match options.format {
        super::render::ExportFormat::Jpeg => "jpg",
        super::render::ExportFormat::Png => "png",
    };
    let chooser_window = window.clone();
    let saved_path = saved_photo_id.get().and_then(|id| {
        let database = crate::db::active_database_path().ok()?;
        let connection = crate::db::open_existing(&database).ok()?;
        crate::db::photo(&connection, id)
            .ok()
            .flatten()
            .map(|photo| std::path::PathBuf::from(photo.path))
    });
    let initial_name = saved_path
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("collage.{extension}"));
    let save_title = if saved_path.is_some() {
        "Save Collage"
    } else {
        "Export Collage"
    };
    let action_label = if saved_path.is_some() {
        "Save"
    } else {
        "Export"
    };
    let initial_folder = saved_path
        .as_ref()
        .and_then(|path| path.parent())
        .map(std::path::Path::to_path_buf);
    let selected_window = chooser_window.clone();
    let retry_project = project.clone();
    let retry_options = options;
    let retry_saved_photo_id = saved_photo_id.clone();
    let on_selected = Rc::new(move |path: std::path::PathBuf, confirmed_replace| {
        let project = project.borrow().clone();
        let photo_id = saved_photo_id.get();
        let progress = adw::AlertDialog::builder()
            .heading("Saving collage…")
            .body("Rendering the image and saving its editable project.")
            .build();
        progress.set_can_close(false);
        progress.present(Some(&selected_window));
        let (sender, receiver) = std::sync::mpsc::channel();
        let database = crate::db::active_database_path();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<i64> {
                let connection = crate::db::open_existing(&database?)?;
                let id = super::persistence::export_project(
                    &connection,
                    &project,
                    photo_id,
                    &path,
                    &options,
                    confirmed_replace,
                )?;
                if let Some(photo) = crate::db::photo(&connection, id)? {
                    if let Err(error) =
                        crate::thumbnail::create(&photo.path, photo.mtime, photo.size_bytes)
                    {
                        eprintln!("Could not cache collage thumbnail: {error}");
                    }
                }
                Ok(id)
            })();
            let _ = sender.send(result.map_err(|error| error.to_string()));
        });
        let window = selected_window.clone();
        let saved_photo_id = saved_photo_id.clone();
        let retry_project = retry_project.clone();
        let retry_saved_photo_id = retry_saved_photo_id.clone();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            match receiver.try_recv() {
                Ok(Ok(id)) => {
                    saved_photo_id.set(Some(id));
                    progress.force_close();
                    let dialog = adw::AlertDialog::builder()
                        .heading("Collage exported")
                        .body("The collage and its editable project were saved. Reopen it from History.")
                        .close_response("close")
                        .build();
                    dialog.add_response("close", "Close");
                    dialog.present(Some(&window));
                    glib::ControlFlow::Break
                }
                Ok(Err(error)) => {
                    progress.force_close();
                    let dialog = adw::AlertDialog::builder()
                        .heading("Could not export collage")
                        .body(error)
                        .close_response("close")
                        .build();
                    dialog.add_response("close", "Close");
                    dialog.add_response("choose-another", "Choose another filename…");
                    dialog.set_response_appearance(
                        "choose-another",
                        adw::ResponseAppearance::Suggested,
                    );
                    let retry_window = window.clone();
                    let retry_project = retry_project.clone();
                    let retry_saved_photo_id = retry_saved_photo_id.clone();
                    dialog.connect_response(Some("choose-another"), move |_, _| {
                        choose_export_destination(
                            &retry_window,
                            retry_project.clone(),
                            retry_options,
                            retry_saved_photo_id.clone(),
                        );
                    });
                    dialog.present(Some(&window));
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    progress.force_close();
                    glib::ControlFlow::Break
                }
            }
        });
    });
    crate::save_dialog::choose_export_save_path(
        &chooser_window,
        save_title,
        action_label,
        &initial_name,
        Some(extension),
        initial_folder,
        on_selected,
    );
}

#[cfg(test)]
mod border_parity_tests {
    use super::*;
    use gtk::cairo;

    /// Elliptical-cornered rectangle, as GTK's percentage border-radius and
    /// the export's alpha mask both draw it.
    fn rounded_rect(cr: &cairo::Context, w: f64, h: f64, fraction: f64) {
        let (rx, ry) = (w * fraction, h * fraction);
        cr.new_path();
        if rx <= 0.0 || ry <= 0.0 {
            cr.rectangle(0.0, 0.0, w, h);
            return;
        }
        for (cx, cy, start) in [
            (w - rx, ry, -std::f64::consts::FRAC_PI_2),
            (w - rx, h - ry, 0.0),
            (rx, h - ry, std::f64::consts::FRAC_PI_2),
            (rx, ry, std::f64::consts::PI),
        ] {
            cr.save().unwrap();
            cr.translate(cx, cy);
            cr.scale(rx, ry);
            cr.arc(0.0, 0.0, 1.0, start, start + std::f64::consts::FRAC_PI_2);
            cr.restore().unwrap();
        }
        cr.close_path();
    }

    /// How much of each pixel the preview paints in the border colour (0..1).
    fn preview_border(w: i32, h: i32, fraction: f32, stroke: i32) -> Vec<f32> {
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).unwrap();
        {
            let cr = cairo::Context::new(&surface).unwrap();
            // The tile frame clips everything to its rounded shape.
            rounded_rect(&cr, w as f64, h as f64, fraction as f64);
            cr.clip();
            cr.set_source_rgb(1.0, 0.0, 0.0);
            cr.paint().unwrap();
            draw_collage_border(&cr, w, h, PhotoBorder::Black, stroke, fraction);
        }
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        (0..h as usize)
            .flat_map(|y| (0..w as usize).map(move |x| (x, y)))
            .map(|(x, y)| {
                let p = &data[y * stride + x * 4..y * stride + x * 4 + 4];
                // BGRA premultiplied over a red photo: the missing red is
                // the black outline's coverage.
                (p[3] as f32 - p[2] as f32) / 255.0
            })
            .collect()
    }

    fn export_border(w: u32, h: u32, fraction: f32, stroke: u32) -> Vec<f32> {
        let mut tile = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]));
        super::super::render::round_corners(&mut tile, fraction);
        super::super::render::draw_photo_border(&mut tile, fraction, [0, 0, 0], stroke);
        tile.pixels()
            .map(|p| (255.0 - p.0[0] as f32) / 255.0 * p.0[3] as f32 / 255.0)
            .collect()
    }

    #[test]
    fn the_preview_border_is_the_exported_border() {
        for (w, h, fraction, stroke) in [
            (120, 80, 0.0, 4),
            (120, 80, 0.2, 6),
            (90, 90, 0.5, 5),
            (200, 70, 0.1, 3),
        ] {
            let preview = preview_border(w, h, fraction, stroke);
            let export = export_border(w as u32, h as u32, fraction, stroke as u32);
            let border = export.iter().sum::<f32>();
            let differ = preview
                .iter()
                .zip(&export)
                .map(|(a, b)| (a - b).abs())
                .sum::<f32>();
            assert!(
                differ <= border * 0.04,
                "{w}x{h} radius={fraction} stroke={stroke}: {differ:.1} of {border:.1} border pixels differ"
            );
        }
    }
}
