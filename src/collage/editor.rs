use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

use super::commands::{CollageCommand, CollageHistory, Effect};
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
    // Emptied when the collage closes (`forget_previews`): about 3 MB a photo.
    static PREVIEW_SHARP_CACHE: RefCell<std::collections::HashMap<PhotoKey, gtk::gdk::Paintable>> =
        RefCell::new(std::collections::HashMap::new());
}

/// A photo as the preview shows it: path, rotation, recipe.
pub(super) type PhotoKey = (String, i32, String);

pub(super) fn photo_key(photo: &super::model::CollagePhoto) -> PhotoKey {
    (
        photo.path.clone(),
        photo.library_rotation,
        photo.edit_recipe.clone(),
    )
}

/// The export's pixels a tile holds at 1:1: of which photo, at what size.
type ActualPhoto = Rc<RefCell<Option<(PhotoKey, (u32, u32))>>>;

/// How many sharp previews of photos no longer in the collage stay for Undo.
const SHARP_SPARE: usize = 24;

/// Drop the previews the collage no longer shows, once there are many.
fn trim_sharp<V>(
    cache: &mut std::collections::HashMap<PhotoKey, V>,
    shown: &std::collections::HashSet<PhotoKey>,
) {
    if cache.len() > shown.len() + SHARP_SPARE {
        cache.retain(|key, _| shown.contains(key));
    }
}

/// The collage closed: give its sharp previews back, and let decodes still
/// on their way arrive nowhere.
pub fn forget_previews() {
    next_preview_generation();
    PREVIEW_SHARP_CACHE.with(|cache| cache.take());
}

fn next_preview_generation() -> u64 {
    let generation = PREVIEW_GENERATION.with(|cell| {
        let value = cell.get().wrapping_add(1);
        cell.set(value);
        value
    });
    SHARPEN_GENERATION.store(generation, std::sync::atomic::Ordering::Relaxed);
    generation
}

/// The preview generation the sharpen workers serve (mirrors
/// `PREVIEW_GENERATION`, which lives on the GTK thread).
static SHARPEN_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(super) fn sharpen_pool() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(3)
            .thread_name(|index| format!("collage-sharpen-{index}"))
            .build()
            .expect("collage sharpen pool")
    })
}

/// Decode a sharper preview source off the GTK thread. The editor preview
/// otherwise draws the 320 px cached thumbnail scaled up to the canvas tile.
fn schedule_preview_sharpen(
    picture: gtk::Picture,
    key: PhotoKey,
    generation: u64,
    actual: ActualPhoto,
) {
    let (reference, rotation, recipe) = key.clone();
    const PREVIEW_SHARP_SIZE: u32 = 1024;
    let (sender, receiver) = std::sync::mpsc::channel();
    // A few at a time: thirty RAW develops at once spike CPU and memory,
    // and a newer preview makes the queued ones stale before they start.
    sharpen_pool().spawn(move || {
        if SHARPEN_GENERATION.load(std::sync::atomic::Ordering::Relaxed) != generation {
            return;
        }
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
                    if actual.borrow().is_none() {
                        picture.set_paintable(Some(&paintable));
                    }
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
         .collage-photo, .collage-contained-photo { border: none; border-radius: 0; box-shadow: none; outline: none; background: none; }\
         .collage-dragging { opacity: 0.62; }\
         .collage-canvas.collage-actual-size { border: none; }\
         .collage-actual-size-note { padding: 6px 14px; border-radius: 999px; }\
         .collage-drop-target { border: 3px solid @pic_drop_target; box-shadow: 0 0 0 3px alpha(@pic_drop_target, 0.45); }\
         .collage-photo-rounded { }\
         button.collage-layout-tile { min-height: 74px; padding: 5px 3px; border: 1px solid alpha(@theme_fg_color, 0.17); border-radius: 8px; background-color: transparent; color: @theme_fg_color; box-shadow: none; }\
         button.collage-layout-tile:checked { border: 2px solid @pic_choice; background-color: alpha(@pic_choice, 0.08); color: @theme_fg_color; box-shadow: none; }\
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
         button.collage-color-swatch:checked { border: 1px solid @pic_choice; box-shadow: 0 0 0 1px alpha(@pic_choice, 0.6); }\
         button.collage-color-swatch:focus-visible { outline: 2px solid @pic_choice; outline-offset: 2px; }",
    );
    for radius in 0..=PREVIEW_CORNER_STEPS {
        css.push_str(&format!(
            ".collage-photo-radius-{radius} {{ border-radius: {}%; }}",
            radius as f32 / 2.0
        ));
    }
    css
}

pub(super) struct PreviewFrame {
    /// The photo this tile shows; tiles are reused while the photos and
    /// their order stay the same.
    photo_id: i64,
    outer: gtk::Widget,
    inner: gtk::Fixed,
    /// Stops the photo where the export's photo stops, inside the outline.
    clip: super::photo_clip::PhotoClip,
    photo: gtk::Frame,
    picture: gtk::Picture,
    outer_radius: Cell<i32>,
    photo_radius: Cell<i32>,
    border: gtk::DrawingArea,
    /// The plan's outline width, read by the border's draw func.
    border_px: Rc<Cell<i32>>,
    /// What the outline frames in the tile (x, y, w, h): the whole tile when
    /// filling, the fitted photo with its gap in Fit.
    photo_rect: Rc<Cell<(i32, i32, i32, i32)>>,
    /// The photo in its Fit quality, and what it holds at 1:1 instead.
    key: PhotoKey,
    actual: ActualPhoto,
}

impl PreviewFrame {
    /// Whether the tile already holds the export's pixels of this photo.
    pub(super) fn holds(&self, key: &PhotoKey, size: (u32, u32)) -> bool {
        (self.actual.borrow().as_ref()).is_some_and(|(held, at)| held == key && *at == size)
    }

    /// Show the export's pixels; `size` is the place they were made for.
    pub(super) fn show_actual(&self, key: PhotoKey, size: (u32, u32), image: image::RgbaImage) {
        if key != self.key {
            return;
        }
        let (width, height) = image.dimensions();
        let texture = gtk::gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_owned(image.into_raw()),
            width as usize * 4,
        );
        self.picture.set_paintable(Some(&texture));
        self.actual.replace(Some((key, size)));
    }

    /// Back to the Fit quality; a tile without it yet keeps what it shows.
    pub(super) fn show_fit(&self) {
        if self.actual.take().is_some() {
            let sharp = PREVIEW_SHARP_CACHE.with(|cache| cache.borrow().get(&self.key).cloned());
            if let Some(sharp) = sharp {
                self.picture.set_paintable(Some(&sharp));
            }
        }
    }
}

/// Host-application hooks for tile interactions (threaded into
/// refresh_preview so per-tile menus can act on the library).
#[derive(Clone)]
struct TileHooks {
    /// Opens the photo editor for a library photo id.
    open_edit: Rc<dyn Fn(i64)>,
    /// Where tile gestures send their collage commands.
    commands: CommandSlot,
}

/// The editor's one way to change the collage (filled once the controls
/// exist): run a command, record it for Undo, redraw what it says.
type CommandSlot = Rc<RefCell<Option<Rc<dyn Fn(CollageCommand)>>>>;

fn send(slot: &CommandSlot, command: CollageCommand) {
    let run = slot.borrow().clone();
    if let Some(run) = run {
        run(command);
    }
}

pub struct CollageEditor {
    pub root: gtk::Box,
    project: Rc<RefCell<CollageProject>>,
    canvas: gtk::Fixed,
    frames: Rc<RefCell<Vec<PreviewFrame>>>,
    hooks: TileHooks,
    history: Rc<RefCell<CollageHistory>>,
    /// Shows the project in the controls and redraws what an effect says.
    after_change: Rc<dyn Fn(Effect)>,
    /// Undo (false) or Redo (true); false when there was nothing to do.
    step_history: Rc<dyn Fn(bool) -> bool>,
    saved_photo_id: Rc<Cell<Option<i64>>>,
    saved_draft_id: Rc<Cell<Option<i64>>>,
    actual_size: Rc<super::actual_size::ActualSize>,
}

impl CollageEditor {
    /// The bottom bar's 1:1: the canvas at the export's size, or back to Fit.
    pub fn set_actual_size(&self, on: bool) {
        self.actual_size.set_on(on);
    }

    pub fn photo_ids(&self) -> Vec<i64> {
        self.project
            .borrow()
            .items
            .iter()
            .map(|item| item.photo.id)
            .collect()
    }

    pub fn set_photos(&self, photos: Vec<crate::photo_object::PhotoObject>) {
        self.history.borrow_mut().checkpoint(&self.project.borrow());
        self.project.borrow_mut().set_photos(photos);
        (self.after_change)(Effect::Tiles);
    }

    /// Ctrl+Z in the collage. False when there is nothing to undo.
    pub fn undo(&self) -> bool {
        (self.step_history)(false)
    }

    /// Ctrl+Y in the collage.
    pub fn redo(&self) -> bool {
        (self.step_history)(true)
    }

    /// Keep the collage in the library, exported or not. Returns the draft to
    /// remember as the last one (see DRAFT_SETTING_KEY), or `None` for an
    /// empty collage, which is not kept.
    pub fn save(&self, connection: &rusqlite::Connection) -> anyhow::Result<Option<String>> {
        let mut draft = self.project.borrow().to_draft();
        if draft.items.is_empty() {
            return Ok(None);
        }
        let project = draft.to_json();
        draft.saved_photo_id = self.saved_photo_id.get();
        draft.saved_draft_id = self.saved_draft_id.get();
        draft.set_key(crate::db::save_collage(connection, draft.key(), &project)?);
        self.saved_photo_id.set(draft.saved_photo_id);
        self.saved_draft_id.set(draft.saved_draft_id);
        Ok(Some(draft.to_json()))
    }

    /// Refresh embedded photo metadata for the given ids (used when
    /// returning from the photo editor) and redraw the preview.
    pub fn refresh_photo_metadata(&self, photos: &[crate::photo_object::PhotoObject]) {
        self.project.borrow_mut().refresh_photo_metadata(photos);
        // Undo must not bring back a photo's old edits.
        for snapshot in self.history.borrow_mut().snapshots_mut() {
            snapshot.refresh_photo_metadata(photos);
        }
        rebuild_preview(&self.canvas, &self.frames, &self.project, &self.hooks);
        self.actual_size.changed();
    }
}

pub fn build(
    parent: &gtk::Window,
    photos: Vec<crate::photo_object::PhotoObject>,
    on_add_photos: Rc<dyn Fn()>,
    on_close: Rc<dyn Fn()>,
    draft: Option<super::model::CollageDraft>,
    on_edit_photo: Rc<dyn Fn(i64)>,
    on_saved: Rc<dyn Fn()>,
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
    let saved_draft_id = Rc::new(Cell::new(
        draft.as_ref().and_then(|draft| draft.saved_draft_id),
    ));
    // An exported collage lives beside its picture from now on.
    let on_saved: Rc<dyn Fn()> = {
        let saved_draft_id = saved_draft_id.clone();
        Rc::new(move || {
            if let (Some(id), Some(connection)) = (saved_draft_id.take(), library_connection()) {
                let draft = crate::db::CollageKey::Draft(id);
                if let Err(error) = crate::db::delete_collage(&connection, draft) {
                    eprintln!("Could not remove the exported collage's draft: {error:#}");
                }
            }
            on_saved();
        })
    };
    let commands: CommandSlot = Rc::new(RefCell::new(None));
    let history = Rc::new(RefCell::new(CollageHistory::default()));
    // True while the controls are set from the project: their own signals
    // must not send commands back.
    let syncing = Rc::new(Cell::new(false));
    let hooks = TileHooks {
        open_edit: on_edit_photo,
        commands: commands.clone(),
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
    let undo_button = gtk::Button::from_icon_name("edit-undo-symbolic");
    undo_button.set_tooltip_text(Some("Undo (Ctrl+Z)"));
    undo_button.add_css_class("flat");
    undo_button.set_sensitive(false);
    let redo_button = gtk::Button::from_icon_name("edit-redo-symbolic");
    redo_button.set_tooltip_text(Some("Redo (Ctrl+Y)"));
    redo_button.add_css_class("flat");
    redo_button.set_sensitive(false);
    let history_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    history_buttons.add_css_class("linked");
    history_buttons.append(&undo_button);
    history_buttons.append(&redo_button);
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
    heading_row.append(&history_buttons);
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
    let bounds = preview_bounds(&canvas);
    aspect_frame.set_child(Some(&bounds));
    let frames: Rc<RefCell<Vec<PreviewFrame>>> = Rc::new(RefCell::new(Vec::new()));
    let actual_size = super::actual_size::ActualSize::new(
        &aspect_frame,
        &bounds,
        &canvas,
        &project,
        &frames,
        export_edge,
    );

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
            "Mixed tile sizes",
        ),
        (
            &smart_tile,
            LayoutKind::SmartMosaic,
            "Smart AI",
            "Choose a focal photo automatically",
        ),
        (
            &grid_tile,
            LayoutKind::Grid,
            "Grid",
            "Equal tiles, cropped to fill",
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
    fit_toggle.set_tooltip_text(Some("Fit without cropping"));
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
    // Fit/Fill takes the Orientation pill's width so both pills line up.
    let canvas_pills = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
    canvas_pills.add_widget(&orientation_buttons);
    canvas_pills.add_widget(&scaling_buttons);
    controls.append(&labelled_control_row("Photo scaling", &scaling_buttons));
    // Each control sends one command; the dispatcher below changes the
    // project, records Undo and redraws (collage/commands.rs).
    for (button, kind) in [
        (mosaic_tile.clone(), LayoutKind::Mosaic),
        (smart_tile.clone(), LayoutKind::SmartMosaic),
        (grid_tile.clone(), LayoutKind::Grid),
    ] {
        let commands = commands.clone();
        button.connect_toggled(move |tile| {
            if tile.is_active() {
                send(&commands, CollageCommand::SetLayout(kind));
            }
        });
    }
    {
        let commands = commands.clone();
        fit_toggle.connect_toggled(move |button| {
            send(&commands, CollageCommand::SetFit(button.is_active()));
        });
    }
    for (button, value) in [
        (&portrait_btn, CollageOrientation::Portrait),
        (&landscape_btn, CollageOrientation::Landscape),
    ] {
        let commands = commands.clone();
        button.connect_toggled(move |btn| {
            if btn.is_active() {
                send(&commands, CollageCommand::SetOrientation(value));
            }
        });
    }

    // The canvas presets share a compact row under orientation and scaling.
    let aspect_labels = AspectRatio::CHOICES.map(AspectRatio::label);
    let aspect = gtk::DropDown::from_strings(&aspect_labels);
    aspect.set_selected(index_for_aspect(project.borrow().aspect));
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
    custom_width.set_tooltip_text(Some("Aspect ratio width"));
    let custom_height = gtk::SpinButton::with_range(1.0, 10_000.0, 1.0);
    custom_height.set_value(9.0);
    custom_height.set_numeric(true);
    custom_height.set_digits(0);
    custom_height.set_tooltip_text(Some("Aspect ratio height"));
    let custom_ratio = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    custom_ratio.append(&custom_width);
    custom_ratio.append(&gtk::Label::new(Some(":")));
    custom_ratio.append(&custom_height);
    custom_ratio.set_visible(project.borrow().aspect == AspectRatio::Custom);
    controls.append(&custom_ratio);
    {
        let commands = commands.clone();
        aspect.connect_selected_notify(move |dropdown| {
            send(
                &commands,
                CollageCommand::SetAspect(aspect_for_index(dropdown.selected())),
            );
        });
    }
    // While a custom ratio is typed or spun the arrangement only resizes;
    // one full solve follows 400 ms after the last change.
    let custom_settle: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    for custom_control in [&custom_width, &custom_height] {
        let commands = commands.clone();
        let custom_width = custom_width.clone();
        let custom_height = custom_height.clone();
        let custom_settle = custom_settle.clone();
        let syncing = syncing.clone();
        custom_control.connect_value_changed(move |_| {
            if syncing.get() {
                return;
            }
            let ratio = custom_width.value() as f32 / custom_height.value().max(1.0) as f32;
            send(&commands, CollageCommand::SetCustomAspect(ratio));
            if let Some(pending) = custom_settle.borrow_mut().take() {
                pending.remove();
            }
            let commands = commands.clone();
            let settle_slot = custom_settle.clone();
            let id = glib::timeout_add_local_once(Duration::from_millis(400), move || {
                settle_slot.borrow_mut().take();
                send(&commands, CollageCommand::SettleCustomAspect);
            });
            custom_settle.borrow_mut().replace(id);
        });
    }

    for (index, button) in background_swatches.iter().enumerate() {
        let commands = commands.clone();
        button.connect_toggled(move |button| {
            if button.is_active() {
                send(
                    &commands,
                    CollageCommand::SetBackground(background_for_index(index)),
                );
            }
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
        "0% square, 50% circular",
    ));
    corner_radius.set_hexpand(true);
    controls.append(&corner_radius);
    {
        let commands = commands.clone();
        corner_radius.connect_value_changed(move |scale| {
            send(
                &commands,
                CollageCommand::SetCornerRadius(scale.value() as f32),
            );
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
        let commands = commands.clone();
        spacing.connect_value_changed(move |scale| {
            send(&commands, CollageCommand::SetSpacing(scale.value() as f32));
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

    let border_thickness = gtk::Scale::with_range(
        gtk::Orientation::Horizontal,
        super::model::MIN_BORDER_WIDTH as f64,
        super::model::MAX_BORDER_WIDTH as f64,
        0.001,
    );
    border_thickness.set_value(project.borrow().border_width as f64);
    border_thickness.set_draw_value(false);
    border_thickness.set_hexpand(true);
    border_thickness.set_tooltip_text(Some("Border width relative to photo size"));
    border_thickness.set_sensitive(project.borrow().border != PhotoBorder::None);
    controls.append(&labelled_control_row("Thickness", &border_thickness));
    let border_gap = gtk::Scale::with_range(
        gtk::Orientation::Horizontal,
        0.0,
        super::model::MAX_BORDER_GAP as f64,
        0.001,
    );
    border_gap.set_value(project.borrow().border_gap as f64);
    border_gap.set_draw_value(false);
    border_gap.set_hexpand(true);
    border_gap.set_tooltip_text(Some(
        "Space inside the border",
    ));
    border_gap.set_sensitive(project.borrow().border != PhotoBorder::None);
    controls.append(&labelled_control_row("Gap", &border_gap));
    let border_opacity = gtk::Scale::with_range(
        gtk::Orientation::Horizontal,
        super::model::MIN_BORDER_OPACITY as f64,
        1.0,
        0.05,
    );
    border_opacity.set_value(project.borrow().border_opacity as f64);
    border_opacity.set_draw_value(false);
    border_opacity.set_hexpand(true);
    border_opacity.set_tooltip_text(Some("Border opacity"));
    border_opacity.set_sensitive(project.borrow().border != PhotoBorder::None);
    controls.append(&labelled_control_row("Opacity", &border_opacity));
    for (index, button) in border_swatches.iter().enumerate() {
        let commands = commands.clone();
        button.connect_toggled(move |button| {
            if button.is_active() {
                send(
                    &commands,
                    CollageCommand::SetBorder(border_for_index(index)),
                );
            }
        });
    }
    {
        let commands = commands.clone();
        border_thickness.connect_value_changed(move |scale| {
            send(
                &commands,
                CollageCommand::SetBorderWidth(scale.value() as f32),
            );
        });
    }
    {
        let commands = commands.clone();
        border_gap.connect_value_changed(move |scale| {
            send(
                &commands,
                CollageCommand::SetBorderGap(scale.value() as f32),
            );
        });
    }
    {
        let commands = commands.clone();
        border_opacity.connect_value_changed(move |scale| {
            send(
                &commands,
                CollageCommand::SetBorderOpacity(scale.value() as f32),
            );
        });
    }

    // Reset stays in the header and restores settings and the Smart canvas:
    // one command, one solve, one Undo step.
    {
        let commands = commands.clone();
        reset_defaults.connect_clicked(move |_| send(&commands, CollageCommand::Reset));
    }

    // Shuffle lives beside Layout, while Add Photos and Exit live in the
    // persistent footer below the scrollable settings.
    {
        let commands = commands.clone();
        shuffle.connect_clicked(move |_| send(&commands, CollageCommand::Shuffle));
    }

    // Every control now exists: show the project in them and redraw what a
    // command says, once.
    let after_change: Rc<dyn Fn(Effect)> = {
        let project = project.clone();
        let history = history.clone();
        let syncing = syncing.clone();
        let refresh = refresh.clone();
        let canvas = canvas.clone();
        let frames = frames.clone();
        let status = status.clone();
        let aspect_frame = aspect_frame.clone();
        let undo_button = undo_button.clone();
        let redo_button = redo_button.clone();
        let (mosaic_tile, smart_tile, grid_tile) =
            (mosaic_tile.clone(), smart_tile.clone(), grid_tile.clone());
        let (fit_toggle, fill_toggle) = (fit_toggle.clone(), fill_toggle.clone());
        let (portrait_btn, landscape_btn) = (portrait_btn.clone(), landscape_btn.clone());
        let aspect = aspect.clone();
        let custom_ratio = custom_ratio.clone();
        let (custom_width, custom_height) = (custom_width.clone(), custom_height.clone());
        let background_swatches = background_swatches.clone();
        let border_swatches = border_swatches.clone();
        let border_thickness = border_thickness.clone();
        let border_gap = border_gap.clone();
        let border_opacity = border_opacity.clone();
        let corner_radius = corner_radius.clone();
        let spacing = spacing.clone();
        let actual_size = actual_size.clone();
        Rc::new(move |effect: Effect| {
            {
                let data = project.borrow();
                syncing.set(true);
                match data.layout {
                    LayoutKind::Mosaic => mosaic_tile.set_active(true),
                    LayoutKind::SmartMosaic => smart_tile.set_active(true),
                    LayoutKind::Grid => grid_tile.set_active(true),
                }
                // Grid always crops to fill, so the choice is not editable.
                let scaling = !matches!(data.layout, LayoutKind::Grid);
                fit_toggle.set_sensitive(scaling);
                fill_toggle.set_sensitive(scaling);
                if data.keep_photo_aspect {
                    fit_toggle.set_active(true);
                } else {
                    fill_toggle.set_active(true);
                }
                if data.orientation == CollageOrientation::Portrait {
                    portrait_btn.set_active(true);
                } else {
                    landscape_btn.set_active(true);
                }
                aspect.set_selected(index_for_aspect(data.aspect));
                custom_ratio.set_visible(data.aspect == AspectRatio::Custom);
                let shown = custom_width.value() as f32 / custom_height.value().max(1.0) as f32;
                if (shown - data.custom_aspect).abs() > 0.001 {
                    custom_width.set_value((data.custom_aspect * 9.0).round().max(1.0) as f64);
                    custom_height.set_value(9.0);
                }
                background_swatches[index_for_background(data.background)].set_active(true);
                border_swatches[index_for_border(data.border)].set_active(true);
                border_thickness.set_value(data.border_width as f64);
                border_thickness.set_sensitive(data.border != PhotoBorder::None);
                border_gap.set_value(data.border_gap as f64);
                border_gap.set_sensitive(data.border != PhotoBorder::None);
                border_opacity.set_value(data.border_opacity as f64);
                border_opacity.set_sensitive(data.border != PhotoBorder::None);
                corner_radius.set_value(if data.round_corners {
                    data.corner_radius as f64
                } else {
                    0.0
                });
                spacing.set_value(data.spacing as f64);
                syncing.set(false);
                aspect_frame.set_ratio(data.effective_aspect_ratio());
                status.set_text(&photo_count_text(data.items.len()));
                let history = history.borrow();
                undo_button.set_sensitive(history.can_undo());
                redo_button.set_sensitive(history.can_redo());
            }
            match effect {
                Effect::None => {}
                Effect::Background => {
                    update_preview_background(&canvas, &frames, project.borrow().background)
                }
                Effect::Geometry => update_geometry(&canvas, &frames, &project.borrow()),
                Effect::Tiles => refresh(),
            }
            if effect != Effect::None {
                actual_size.changed();
            }
        })
    };
    {
        let project = project.clone();
        let history = history.clone();
        let syncing = syncing.clone();
        let after_change = after_change.clone();
        commands.replace(Some(Rc::new(move |command| {
            if syncing.get() {
                return;
            }
            let effect = history.borrow_mut().run(
                &mut project.borrow_mut(),
                command,
                std::time::Instant::now(),
            );
            if effect != Effect::None {
                after_change(effect);
            }
        })));
    }
    let step_history: Rc<dyn Fn(bool) -> bool> = {
        let project = project.clone();
        let history = history.clone();
        let after_change = after_change.clone();
        Rc::new(move |redo: bool| {
            let effect = {
                let mut history = history.borrow_mut();
                let mut project = project.borrow_mut();
                if redo {
                    history.redo(&mut project)
                } else {
                    history.undo(&mut project)
                }
            };
            effect.map(|effect| after_change(effect)).is_some()
        })
    };
    {
        let step_history = step_history.clone();
        undo_button.connect_clicked(move |_| {
            step_history(false);
        });
    }
    {
        let step_history = step_history.clone();
        redo_button.connect_clicked(move |_| {
            step_history(true);
        });
    }

    let export = gtk::Button::with_label("Export Collage…");
    if saved_photo_id.get().is_some() {
        export.set_label("Save Collage…");
    }
    export.add_css_class("suggested-action");
    export.set_tooltip_text(Some("Export as JPEG"));
    let close = icon_label_button(
        "application-exit-symbolic",
        "Exit",
        "Exit. The collage is kept in Collages.",
    );
    let add_photos = icon_label_button(
        "list-add-symbolic",
        "Add Photos",
        "Add photos from library",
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
        let size_chosen: Rc<dyn Fn()> = {
            let actual_size = actual_size.clone();
            Rc::new(move || actual_size.changed())
        };
        export.connect_clicked(move |_| {
            choose_export_path(
                &parent,
                project.clone(),
                saved_photo_id.clone(),
                on_saved.clone(),
                size_chosen.clone(),
            )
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
    sidebar.add_css_class("collage-panel");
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
    body.set_end_child(Some(&actual_size.root));
    root.append(&body);
    CollageEditor {
        root,
        history,
        after_change,
        step_history,
        saved_photo_id,
        saved_draft_id,
        project,
        canvas,
        frames,
        hooks,
        actual_size,
    }
}

/// The border is painted as an overlay *above* the photo, never as a GTK
/// CSS border. A CSS border consumes space in GtkFrame and shifts the child.
/// It fills the tile plan's border band, exactly the band the export paints:
/// from the tile's rounded edge to an inner rounded rectangle one stroke in.
/// `under` is what a see-through outline shows: the collage background.
fn draw_collage_border(
    context: &gtk::cairo::Context,
    width: i32,
    height: i32,
    color: PhotoBorder,
    stroke: i32,
    radius: f32,
    opacity: f32,
    under: Background,
    fitted: bool,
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
    if fitted {
        // A fitted photo is smaller than its tile: the outline's outer edge
        // is the photo's own rounded edge, smoothed here once.
        rounded_rect_path(
            context,
            0.0,
            0.0,
            w,
            h,
            band.outer_rx as f64,
            band.outer_ry as f64,
        );
    } else {
        // The tile's rounded clip is already this edge: run the outline past
        // it so only the clip smooths the edge, as the export's single mask.
        // Smoothing it twice lets the photo show through the rim.
        context.rectangle(-1.0, -1.0, w + 2.0, h + 2.0);
    }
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
    if opacity < 1.0 {
        let [r, g, b] = under.rgb();
        context.set_source_rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
        let _ = context.fill_preserve();
    }
    context.set_source_rgba(
        rgb[0] as f64 / 255.0,
        rgb[1] as f64 / 255.0,
        rgb[2] as f64 / 255.0,
        opacity.clamp(0.0, 1.0) as f64,
    );
    let _ = context.fill();
}

/// Where the preview's photo stops inside its rectangle `(x, y, w, h)`: at
/// the gap's inner edge, where the export's photo stops, so the canvas shows
/// in the gap; without a gap, halfway under the outline, so its rounded
/// corners meet the photo without a light seam. None without an outline.
fn photo_clip_shape(
    (x, y, w, h): (u32, u32, u32, u32),
    radius: f32,
    stroke: u32,
    gap: u32,
) -> Option<super::photo_clip::ClipShape> {
    let (inset, rx, ry) = if gap > 0 {
        let band = super::tile_plan::gap_band(w, h, radius, stroke, gap)?;
        (band.inner_inset, band.inner_rx, band.inner_ry)
    } else {
        let band = super::tile_plan::border_band(w, h, radius, stroke)?;
        let inset = band.inset / 2.0;
        (
            inset,
            (band.outer_rx - inset).max(0.0),
            (band.outer_ry - inset).max(0.0),
        )
    };
    Some(super::photo_clip::ClipShape {
        x: x as f32 + inset,
        y: y as f32 + inset,
        w: w as f32 - 2.0 * inset,
        h: h as f32 - 2.0 * inset,
        rx,
        ry,
    })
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

fn aspect_for_index(index: u32) -> AspectRatio {
    AspectRatio::CHOICES
        .get(index as usize)
        .copied()
        .unwrap_or(AspectRatio::Custom)
}

fn index_for_aspect(aspect: AspectRatio) -> u32 {
    AspectRatio::CHOICES
        .iter()
        .position(|choice| *choice == aspect)
        .unwrap_or(AspectRatio::CHOICES.len() - 1) as u32
}

fn background_for_index(index: usize) -> Background {
    match index {
        1 => Background::Black,
        2 => Background::LightGray,
        _ => Background::White,
    }
}

fn index_for_background(background: Background) -> usize {
    match background {
        Background::White => 0,
        Background::Black => 1,
        Background::LightGray => 2,
    }
}

fn border_for_index(index: usize) -> PhotoBorder {
    match index {
        1 => PhotoBorder::White,
        2 => PhotoBorder::Black,
        3 => PhotoBorder::Grey,
        _ => PhotoBorder::None,
    }
}

fn index_for_border(border: PhotoBorder) -> usize {
    match border {
        PhotoBorder::None => 0,
        PhotoBorder::White => 1,
        PhotoBorder::Black => 2,
        PhotoBorder::Grey => 3,
    }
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
    let generation = next_preview_generation();
    while let Some(child) = canvas.first_child() {
        canvas.remove(&child);
    }
    frames.borrow_mut().clear();
    canvas.remove_css_class("collage-white");
    canvas.remove_css_class("collage-black");
    canvas.remove_css_class("collage-light-gray");
    let project_data = project.borrow();
    let shown = project_data
        .items
        .iter()
        .map(|item| photo_key(&item.photo))
        .collect();
    PREVIEW_SHARP_CACHE.with(|cache| trim_sharp(&mut cache.borrow_mut(), &shown));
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
        let clip = super::photo_clip::PhotoClip::new(&inner);
        tile.set_child(Some(&clip));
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
        let photo_rect = Rc::new(Cell::new((0, 0, 0, 0)));
        let border_rect = photo_rect.clone();
        border.set_draw_func(move |_, cr, width, height| {
            let data = border_project.borrow();
            let radius = super::tile_plan::radius(&data);
            // Frame the photo itself: in Fit it is smaller than the tile.
            let (x, y, w, h) = border_rect.get();
            let fitted = w > 0 && h > 0 && (x, y, w, h) != (0, 0, width, height);
            let (width, height) = if w > 0 && h > 0 {
                cr.translate(x as f64, y as f64);
                (w, h)
            } else {
                (width, height)
            };
            draw_collage_border(
                cr,
                width,
                height,
                data.border,
                border_stroke.get(),
                radius,
                data.border_opacity,
                data.background,
                fitted,
            );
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
        let key = photo_key(&item.photo);
        let actual = ActualPhoto::default();
        let sharp = PREVIEW_SHARP_CACHE.with(|cache| cache.borrow().get(&key).cloned());
        let recipe = crate::edit::EditRecipe::decode(&item.photo.edit_recipe);
        let edited = crate::thumbnail::edited_source(
            &item.photo.path,
            Some(item.photo.mtime),
            Some(item.photo.size_bytes),
            &recipe,
            crate::thumbnail::DevelopMiss::Leave,
        );
        let cached_recipe = match &edited {
            crate::thumbnail::EditedSource::StandIn(display) => display.encode(),
            _ => item.photo.edit_recipe.clone(),
        };
        if let Some(sharp) = sharp.as_ref() {
            picture.set_paintable(Some(sharp));
        } else if let crate::thumbnail::EditedSource::Developed(path, recipe) = edited {
            picture.set_paintable(
                crate::photo_texture::edited_thumbnail(
                    &path.to_string_lossy(),
                    item.photo.library_rotation,
                    &recipe.encode(),
                    item.photo.source_long_edge,
                )
                .or_else(|| {
                    gtk::gdk::Texture::from_filename(&path)
                        .ok()
                        .map(|texture| texture.upcast())
                })
                .as_ref(),
            );
        } else if let Some(path) = item
            .photo
            .thumbnail_path
            .as_deref()
            .filter(|path| std::path::Path::new(path).is_file())
        {
            if let Some(rotated) = crate::photo_texture::edited_thumbnail(
                path,
                item.photo.library_rotation,
                &cached_recipe,
                item.photo.source_long_edge,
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
                key.clone(),
                generation,
                actual.clone(),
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
        // Where the tile sat when the drag began; it follows the pointer
        // from there, above the other tiles.
        let drag_origin = Rc::new(Cell::new((0.0, 0.0)));
        let drop_target = Rc::new(Cell::new(None::<usize>));
        {
            let frame = frame.clone();
            let canvas = canvas.clone();
            let drop_target = drop_target.clone();
            let drag_start = drag_start.clone();
            let drag_origin = drag_origin.clone();
            drag.connect_drag_begin(move |_, start_x, start_y| {
                drag_start.set((start_x, start_y));
                drag_origin.set(canvas.child_position(&frame));
                drop_target.set(None);
                frame.insert_before(&canvas, gtk::Widget::NONE);
                frame.set_cursor_from_name(Some("grabbing"));
                frame.add_css_class("collage-dragging");
            });
        }
        // The canvas point under the pointer, in canvas fractions.
        let pointer = {
            let canvas = canvas.clone();
            let drag_start = drag_start.clone();
            let drag_origin = drag_origin.clone();
            move |offset_x: f64, offset_y: f64| {
                let width = canvas.width().max(1) as f64;
                let height = canvas.height().max(1) as f64;
                let (start_x, start_y) = drag_start.get();
                let (origin_x, origin_y) = drag_origin.get();
                (
                    (origin_x + start_x + offset_x) / width,
                    (origin_y + start_y + offset_y) / height,
                )
            }
        };
        {
            let project = project.clone();
            let canvas = canvas.clone();
            let frames = frames.clone();
            let frame = frame.clone();
            let drop_target = drop_target.clone();
            let drag_origin = drag_origin.clone();
            let pointer = pointer.clone();
            drag.connect_drag_update(move |_, offset_x, offset_y| {
                let (origin_x, origin_y) = drag_origin.get();
                canvas.move_(&frame, origin_x + offset_x, origin_y + offset_y);
                let (x, y) = pointer(offset_x, offset_y);
                let target = super::commands::drop_target(&project.borrow(), index, x, y);
                let previous = drop_target.replace(target);
                if previous != target {
                    let frames = frames.borrow();
                    if let Some(frame) = previous.and_then(|p| frames.get(p)) {
                        frame.outer.remove_css_class("collage-drop-target");
                    }
                    if let Some(frame) = target.and_then(|t| frames.get(t)) {
                        frame.outer.add_css_class("collage-drop-target");
                    }
                }
            });
        }
        {
            let project = project.clone();
            let canvas = canvas.clone();
            let frames = frames.clone();
            let frame = frame.clone();
            let commands = hooks.commands.clone();
            drag.connect_drag_end(move |_, offset_x, offset_y| {
                frame.set_cursor_from_name(Some("grab"));
                frame.remove_css_class("collage-dragging");
                if let Some(target) = drop_target.take() {
                    if let Some(frame) = frames.borrow().get(target) {
                        frame.outer.remove_css_class("collage-drop-target");
                    }
                }
                let (x, y) = pointer(offset_x, offset_y);
                let target = super::commands::drop_target(&project.borrow(), index, x, y);
                match target {
                    Some(target) => send(&commands, CollageCommand::Swap(index, target)),
                    // No photo under the pointer: the tile goes back.
                    None => update_geometry(&canvas, &frames, &project.borrow()),
                }
            });
        }
        frame.add_controller(drag);
        // Right-click a tile for per-photo actions. The drag gesture above
        // only claims button 1, so the two controllers coexist.
        let menu = gtk::GestureClick::new();
        menu.set_button(3);
        {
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
                let edit_photo = flat_menu_button("document-edit-symbolic", "Edit");
                let rotate_cw = flat_menu_button("object-rotate-right-symbolic", "Rotate Right");
                let rotate_ccw = flat_menu_button("object-rotate-left-symbolic", "Rotate Left");
                let remove = flat_menu_button("edit-delete-symbolic", "Remove");
                menu_box.append(&edit_photo);
                menu_box.append(&rotate_cw);
                menu_box.append(&rotate_ccw);
                menu_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                menu_box.append(&remove);
                popover.set_child(Some(&menu_box));
                popover.set_parent(&frame_for_menu);
                let pointing = gtk::gdk::Rectangle::new(x as i32 - 8, y as i32 - 8, 16, 16);
                popover.set_pointing_to(Some(&pointing));
                popover.connect_closed(|popover| {
                    popover.unparent();
                    crate::closed_popover::free(popover);
                });
                {
                    let open_edit = open_edit.clone();
                    let popover = popover.clone();
                    edit_photo.connect_clicked(move |_| {
                        popover.popdown();
                        open_edit(photo_id);
                    });
                }
                {
                    let commands = hooks.commands.clone();
                    let popover = popover.clone();
                    rotate_cw.connect_clicked(move |_| {
                        send(&commands, CollageCommand::Rotate(index, 1));
                        popover.popdown();
                    });
                }
                {
                    let commands = hooks.commands.clone();
                    let popover = popover.clone();
                    rotate_ccw.connect_clicked(move |_| {
                        send(&commands, CollageCommand::Rotate(index, -1));
                        popover.popdown();
                    });
                }
                {
                    let commands = hooks.commands.clone();
                    let popover = popover.clone();
                    remove.connect_clicked(move |_| {
                        // Close first: the remove rebuilds this tile.
                        popover.popdown();
                        send(&commands, CollageCommand::Remove(index));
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
            clip,
            photo: photo_frame,
            picture,
            outer_radius: Cell::new(0),
            photo_radius: Cell::new(0),
            border,
            border_px,
            photo_rect,
            key,
            actual,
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
            "{}x{} layout={:?} keep={} radius={} border={:?}/{}/gap={} spacing={} items={:?}",
            width as i32,
            height as i32,
            project.layout,
            project.keep_photo_aspect,
            project.corner_radius,
            project.border,
            project.border_width,
            project.border_gap,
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
        // The gap makes the photo smaller inside its outline.
        let inset = plan.photo_inset();
        let (photo_w, photo_h) = (cw - 2 * inset, ch - 2 * inset);
        let (pw, ph) = if plan.turned_sideways() {
            (photo_h, photo_w)
        } else {
            (photo_w, photo_h)
        };
        if should_log {
            eprintln!(
                "PIC_COLLAGE_TRACE preview_content id={} fit={} photo=({},{},{}x{})",
                item.photo.id, plan.contain, cx, cy, cw, ch,
            );
        }
        preview
            .photo_rect
            .set((cx as i32, cy as i32, cw as i32, ch as i32));
        preview.clip.set_shape(photo_clip_shape(
            (cx, cy, cw, ch),
            plan.radius,
            plan.stroke,
            plan.gap,
        ));
        preview.border.queue_draw();
        preview.photo.set_size_request(pw as i32, ph as i32);
        preview.picture.set_content_fit(if plan.contain {
            gtk::ContentFit::Fill
        } else {
            gtk::ContentFit::Cover
        });
        let left = cx as f32 + cw as f32 / 2.0 - pw as f32 / 2.0;
        let top = cy as f32 + ch as f32 / 2.0 - ph as f32 / 2.0;
        // A fitted photo gets its own rounded corners, as in the export;
        // with a gap the photo clip rounds them.
        let photo_step = if plan.contain && inset == 0 {
            radius_step
        } else {
            0
        };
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
            Rc::new(|| {}),
        );
        editor.project.borrow_mut().items = (0..9)
            .map(|i| CollageItem {
                photo: CollagePhoto {
                    id: i,
                    folder_id: None,
                    path: String::new(),
                    filename: String::new(),
                    thumbnail_path: None,
                    mtime: 0,
                    size_bytes: 0,
                    library_rotation: 0,
                    edit_recipe: String::new(),
                    aspect_ratio: if i % 2 == 0 { 1.5 } else { 0.65 },
                    visual_weight: 0.5,
                    source_long_edge: 0,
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
/// Export sizes offered, long edge in pixels.
const EXPORT_SIZES: [(&str, u32); 5] = [
    ("Print (6000 px)", 6000),
    ("4K (3840 px)", 3840),
    ("2048 px", 2048),
    ("Full HD (1920 px)", 1920),
    ("HD (1280 px)", 1280),
];

/// The last export's format, quality and size, kept per library.
const EXPORT_CHOICE_SETTING_KEY: &str = "collage-export-choice";

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct ExportChoice {
    png: bool,
    jpeg_quality: u8,
    max_edge: u32,
}

impl Default for ExportChoice {
    fn default() -> Self {
        Self {
            png: false,
            jpeg_quality: 92,
            max_edge: 3840,
        }
    }
}

fn library_connection() -> Option<rusqlite::Connection> {
    let database = crate::db::active_database_path().ok()?;
    crate::db::open_existing(&database).ok()
}

fn load_export_choice() -> ExportChoice {
    library_connection()
        .and_then(|connection| {
            crate::db::setting(&connection, EXPORT_CHOICE_SETTING_KEY)
                .ok()
                .flatten()
        })
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

fn save_export_choice(choice: ExportChoice) {
    if let (Some(connection), Ok(json)) = (library_connection(), serde_json::to_string(&choice)) {
        let _ = crate::db::set_setting(&connection, EXPORT_CHOICE_SETTING_KEY, &json);
    }
}

/// The long edge the export window starts with for this collage: a paper
/// canvas's sheet size, else the last choice.
fn export_edge(project: &CollageProject) -> u32 {
    match project.aspect.print_size() {
        Some((_, edge)) => edge,
        None => load_export_choice().max_edge,
    }
}

fn choose_export_path(
    window: &gtk::Window,
    project: Rc<RefCell<CollageProject>>,
    saved_photo_id: Rc<Cell<Option<i64>>>,
    on_saved: Rc<dyn Fn()>,
    size_chosen: Rc<dyn Fn()>,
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

    // The last export's choices come back.
    let choice = load_export_choice();
    // Format: JPEG (default) or PNG.
    let jpeg_toggle = gtk::ToggleButton::with_label("JPEG");
    jpeg_toggle.set_active(true);
    let png_toggle = gtk::ToggleButton::with_label("PNG");
    png_toggle.set_group(Some(&jpeg_toggle));
    png_toggle.set_active(choice.png);
    let format_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    format_row.add_css_class("linked");
    format_row.append(&jpeg_toggle);
    format_row.append(&png_toggle);
    grid.attach(&grid_label("Format"), 0, 0, 1, 1);
    grid.attach(&format_row, 1, 0, 1, 1);

    // Quality: JPEG only, dimmed for PNG.
    let quality_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 60.0, 100.0, 1.0);
    quality_scale.set_value(choice.jpeg_quality.clamp(60, 100) as f64);
    quality_scale.set_sensitive(!choice.png);
    quality_scale.set_digits(0);
    quality_scale.set_draw_value(false);
    quality_scale.set_hexpand(true);
    let quality_value = gtk::Label::new(Some(&choice.jpeg_quality.clamp(60, 100).to_string()));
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
    // A paper canvas is offered at its sheet size, 300 DPI, and starts there.
    let paper = project.borrow().aspect.print_size();
    let sizes: Vec<(String, u32)> = paper
        .map(|(name, edge)| (format!("{name} at 300 DPI ({edge} px)"), edge))
        .into_iter()
        .chain(
            EXPORT_SIZES
                .iter()
                .map(|(label, edge)| (label.to_string(), *edge)),
        )
        .collect();
    let labels = sizes
        .iter()
        .map(|(label, _)| label.as_str())
        .collect::<Vec<_>>();
    let size = gtk::DropDown::from_strings(&labels);
    size.set_selected(if paper.is_some() {
        0
    } else {
        sizes
            .iter()
            .position(|(_, edge)| *edge == choice.max_edge)
            .unwrap_or(1) as u32
    });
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
            let choice = ExportChoice {
                png: png_toggle.is_active(),
                jpeg_quality: quality_scale.value().round().clamp(60.0, 100.0) as u8,
                max_edge: sizes
                    .get(size.selected() as usize)
                    .map_or(3840, |(_, edge)| *edge),
            };
            save_export_choice(choice);
            size_chosen();
            let options = super::render::ExportOptions {
                max_edge: choice.max_edge,
                format: if choice.png {
                    super::render::ExportFormat::Png
                } else {
                    super::render::ExportFormat::Jpeg
                },
                jpeg_quality: choice.jpeg_quality,
            };
            choose_export_destination(
                &window,
                project.clone(),
                options,
                saved_photo_id.clone(),
                on_saved.clone(),
            );
        });
    }
    dialog.present(Some(window));
}

/// `on_saved` runs once the collage is saved and in the library, so the
/// window can recount what a new History item changes.
fn choose_export_destination(
    window: &gtk::Window,
    project: Rc<RefCell<CollageProject>>,
    options: super::render::ExportOptions,
    saved_photo_id: Rc<Cell<Option<i64>>>,
    on_saved: Rc<dyn Fn()>,
) {
    let extension = match options.format {
        super::render::ExportFormat::Jpeg => "jpg",
        super::render::ExportFormat::Png => "png",
    };
    let chooser_window = window.clone();
    // The collage's own library, also when another one is open by the time
    // a place is chosen.
    let database = crate::db::active_database_path().map_err(|error| error.to_string());
    let saved_path = saved_photo_id.get().and_then(|id| {
        let connection = crate::db::open_existing(database.as_ref().ok()?).ok()?;
        crate::db::photo(&connection, id)
            .ok()
            .flatten()
            .map(|photo| std::path::PathBuf::from(photo.path))
    });
    // Every Save and Export suggests a fresh, sortable timestamped name.
    let stamp = chrono::Local::now().format("%Y-%m-%d-%H%M%S");
    let initial_name = format!("collage-{stamp}.{extension}");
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
    let retry_on_saved = on_saved.clone();
    let on_selected = Rc::new(move |path: std::path::PathBuf, confirmed_replace| {
        let project = project.borrow().clone();
        let photo_id = saved_photo_id.get();
        let total = project.items.len();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let bar = gtk::ProgressBar::new();
        bar.set_margin_top(6);
        let progress = adw::AlertDialog::builder()
            .heading("Saving collage…")
            .body(format!("Rendering photo 1 of {total}…"))
            .extra_child(&bar)
            .build();
        progress.set_can_close(false);
        progress.present(Some(&selected_window));
        let (sender, receiver) = std::sync::mpsc::channel();
        let database = database.clone();
        let shown_path = path.clone();
        let worker_done = done.clone();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<i64> {
                let connection =
                    crate::db::open_existing(&database.map_err(anyhow::Error::msg)?)?;
                let id = super::persistence::export_project(
                    &connection,
                    &project,
                    photo_id,
                    &path,
                    &options,
                    confirmed_replace,
                    &worker_done,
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
        let on_saved = on_saved.clone();
        let retry_on_saved = retry_on_saved.clone();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let finished = done.load(std::sync::atomic::Ordering::Relaxed).min(total);
            bar.set_fraction(finished as f64 / total.max(1) as f64);
            progress.set_body(&if finished < total {
                format!("Rendering photo {} of {total}…", finished + 1)
            } else {
                "Saving the image and its editable project…".to_string()
            });
            match receiver.try_recv() {
                Ok(Ok(id)) => {
                    saved_photo_id.set(Some(id));
                    on_saved();
                    progress.force_close();
                    let dialog = adw::AlertDialog::builder()
                        .heading("Collage exported")
                        .body("The collage and its editable project were saved. Change it again from Collages in the sidebar.")
                        .close_response("close")
                        .default_response("close")
                        .build();
                    dialog.add_response("show", "Show in Folder");
                    dialog.add_response("open-with", "Open With…");
                    dialog.add_response("open", "Open");
                    dialog.add_response("close", "Close");
                    dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
                    {
                        let shown_path = shown_path.clone();
                        dialog.connect_response(Some("show"), move |_, _| {
                            crate::platform::reveal_file(&gio::File::for_path(&shown_path));
                        });
                    }
                    // Open the exported file itself, so the user sees the real
                    // collage: in the default viewer, or one they pick.
                    for (response, always_ask) in [("open", false), ("open-with", true)] {
                        let shown_path = shown_path.clone();
                        let window = window.clone();
                        dialog.connect_response(Some(response), move |_, _| {
                            let launcher =
                                gtk::FileLauncher::new(Some(&gio::File::for_path(&shown_path)));
                            launcher.set_always_ask(always_ask);
                            launcher.launch(Some(&window), None::<&gio::Cancellable>, |result| {
                                if let Err(error) = result {
                                    eprintln!("Could not open the exported collage: {error}");
                                }
                            });
                        });
                    }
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
                    let retry_on_saved = retry_on_saved.clone();
                    dialog.connect_response(Some("choose-another"), move |_, _| {
                        choose_export_destination(
                            &retry_window,
                            retry_project.clone(),
                            retry_options,
                            retry_saved_photo_id.clone(),
                            retry_on_saved.clone(),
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
            draw_collage_border(
                &cr,
                w,
                h,
                PhotoBorder::Black,
                stroke,
                fraction,
                1.0,
                Background::White,
                false,
            );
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
        super::super::render::draw_photo_border(&mut tile, fraction, [0, 0, 0], stroke, 1.0, [255, 255, 255]);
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
    /// The preview of one framed red photo on a white canvas, as RGB. A
    /// filled photo sits under the tile's rounded clip; a fitted photo has
    /// its own clip and the outline is drawn unclipped around it. The photo
    /// clip stops the photo inside the outline, as `PhotoClip` does.
    fn preview_frame(
        w: i32,
        h: i32,
        fraction: f32,
        stroke: i32,
        gap: i32,
        fitted: bool,
    ) -> Vec<f32> {
        let mut surface = cairo::ImageSurface::create(cairo::Format::Rgb24, w, h).unwrap();
        {
            let cr = cairo::Context::new(&surface).unwrap();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.paint().unwrap();
            rounded_rect(&cr, w as f64, h as f64, fraction as f64);
            cr.clip();
            cr.save().unwrap();
            let shape = photo_clip_shape(
                (0, 0, w as u32, h as u32),
                fraction,
                stroke as u32,
                gap as u32,
            )
            .unwrap();
            cr.new_path();
            rounded_rect_path(
                &cr,
                shape.x as f64,
                shape.y as f64,
                shape.w as f64,
                shape.h as f64,
                shape.rx as f64,
                shape.ry as f64,
            );
            cr.clip();
            cr.set_source_rgb(1.0, 0.0, 0.0);
            cr.paint().unwrap();
            cr.restore().unwrap();
            if fitted {
                cr.reset_clip();
            }
            draw_collage_border(
                &cr,
                w,
                h,
                PhotoBorder::Black,
                stroke,
                fraction,
                1.0,
                Background::White,
                fitted,
            );
        }
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        (0..h as usize)
            .flat_map(|y| (0..w as usize).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let p = &data[y * stride + x * 4..y * stride + x * 4 + 3];
                [p[2], p[1], p[0]].map(|v| v as f32 / 255.0)
            })
            .collect()
    }

    /// The export of the same framed photo, composited on the white canvas.
    fn export_frame(w: u32, h: u32, fraction: f32, stroke: u32, gap: u32) -> Vec<f32> {
        let mut tile = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]));
        super::super::render::round_corners(&mut tile, fraction);
        super::super::render::clear_photo_gap(&mut tile, fraction, stroke, gap);
        super::super::render::draw_photo_border(&mut tile, fraction, [0, 0, 0], stroke, 1.0, [255, 255, 255]);
        tile.pixels()
            .flat_map(|p| {
                let a = p.0[3] as f32 / 255.0;
                [0, 1, 2].map(|c| p.0[c] as f32 / 255.0 * a + (1.0 - a))
            })
            .collect()
    }

    /// The preview's rounded edges are smoothed once, as in the export: no
    /// photo colour shows through the outline's rim or the gap's edges.
    #[test]
    fn the_preview_frame_is_the_exported_frame() {
        for fitted in [false, true] {
            for (w, h, fraction, stroke, gap) in [
                (120, 80, 0.0, 4, 5),
                (120, 80, 0.2, 3, 6),
                (90, 90, 0.5, 5, 4),
                (200, 70, 0.1, 2, 8),
                (90, 90, 0.5, 5, 0),
                (120, 80, 0.2, 3, 0),
            ] {
                let preview = preview_frame(w, h, fraction, stroke, gap, fitted);
                let export = export_frame(w as u32, h as u32, fraction, stroke as u32, gap as u32);
                // Red minus green is how much photo a pixel shows. Where the
                // export shows none (the outline, the gap, the canvas), the
                // preview must show none either: a doubly smoothed edge leaks
                // the photo into the outline's rim.
                // Pixels next to the photo's own edge are left out: the
                // export samples that edge 2x2, Cairo more finely.
                let photo = |rgb: &[f32], x: i32, y: i32| {
                    let i = (y * w + x) as usize * 3;
                    rgb[i] - rgb[i + 1]
                };
                let clear = |x: i32, y: i32| {
                    (-1..=1).all(|dy| {
                        (-1..=1).all(|dx| {
                            let (nx, ny) = (x + dx, y + dy);
                            nx < 0 || ny < 0 || nx >= w || ny >= h || photo(&export, nx, ny) <= 0.0
                        })
                    })
                };
                let leak = (0..h)
                    .flat_map(|y| (0..w).map(move |x| (x, y)))
                    .filter(|&(x, y)| clear(x, y))
                    .map(|(x, y)| photo(&preview, x, y))
                    .fold(0.0f32, f32::max);
                assert!(
                    leak <= 0.05,
                    "{w}x{h} radius={fraction} stroke={stroke} gap={gap} fitted={fitted}: the photo shows {leak:.2} where the export shows none"
                );
            }
        }
    }
}

#[cfg(test)]
mod command_display_tests {
    use super::*;
    use crate::collage::model::{CollageItem, CollagePhoto};

    fn spacing_scale(editor: &CollageEditor) -> gtk::Scale {
        let controls = editor
            .root
            .first_child()
            .and_then(|c| c.downcast::<gtk::Paned>().ok())
            .and_then(|p| p.start_child())
            .and_then(|c| c.first_child())
            .and_then(|c| c.downcast::<gtk::ScrolledWindow>().ok())
            .and_then(|s| s.child())
            .and_then(|c| c.downcast::<gtk::Viewport>().ok())
            .and_then(|v| v.child())
            .expect("collage controls box");
        let mut child = controls.first_child();
        loop {
            let widget = child.expect("Spacing control");
            if widget
                .clone()
                .downcast::<gtk::Label>()
                .is_ok_and(|l| l.text() == "Spacing")
            {
                return widget.next_sibling().unwrap().downcast().unwrap();
            }
            child = widget.next_sibling();
        }
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn commands_redraw_once_and_undo_restores_the_controls() {
        adw::init().expect("GTK display required");
        let window = gtk::Window::new();
        let editor = build(
            &window,
            Vec::new(),
            Rc::new(|| {}),
            Rc::new(|| {}),
            None,
            Rc::new(|_| {}),
            Rc::new(|| {}),
        );
        editor.project.borrow_mut().items = (0..7)
            .map(|i| CollageItem {
                photo: CollagePhoto {
                    id: i,
                    folder_id: None,
                    path: String::new(),
                    filename: String::new(),
                    thumbnail_path: None,
                    mtime: 0,
                    size_bytes: 0,
                    library_rotation: 0,
                    edit_recipe: String::new(),
                    aspect_ratio: if i % 2 == 0 { 1.5 } else { 0.66 },
                    visual_weight: 0.5,
                    source_long_edge: 0,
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
        refresh_preview(
            &editor.canvas,
            &editor.frames,
            &editor.project,
            &editor.hooks,
        );
        let tiles = || {
            editor
                .frames
                .borrow()
                .iter()
                .map(|f| f.outer.clone())
                .collect::<Vec<_>>()
        };
        let before = tiles();
        let spacing = spacing_scale(&editor);
        let commands = editor.hooks.commands.clone();

        // A layout change keeps the same tile widgets: same photos.
        send(&commands, CollageCommand::SetLayout(LayoutKind::Grid));
        assert_eq!(tiles(), before, "tiles rebuilt for a layout change");
        assert_eq!(editor.project.borrow().layout, LayoutKind::Grid);

        // Moving the real slider is a command; the project follows.
        spacing.set_value(0.05);
        assert!((editor.project.borrow().spacing - 0.05).abs() < 1e-6);

        // Reset: one command, and every control shows the result.
        send(&commands, CollageCommand::Reset);
        assert!((spacing.value() - 0.018).abs() < 1e-6);
        assert_eq!(editor.project.borrow().layout, LayoutKind::SmartMosaic);

        // Undo brings the settings and their controls back; Redo again.
        assert!(editor.undo());
        assert!((spacing.value() - 0.05).abs() < 1e-6);
        assert_eq!(editor.project.borrow().layout, LayoutKind::Grid);
        assert!(editor.redo());
        assert!((spacing.value() - 0.018).abs() < 1e-6);

        // Removing a photo rebuilds the tiles; Undo brings the photo back.
        send(&commands, CollageCommand::Remove(0));
        assert_eq!(editor.frames.borrow().len(), 6);
        assert!(editor.undo());
        assert_eq!(editor.frames.borrow().len(), 7);
        assert_eq!(editor.project.borrow().items[0].photo.id, 0);
    }

    /// 1:1 is the same canvas at the export's size: a slider moves it at
    /// once, and at rest it holds the export's own pixels.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn actual_size_follows_a_slider_at_once_and_rests_on_the_exports_pixels() {
        adw::init().expect("GTK display required");
        let directory = std::env::temp_dir().join(format!("pic-actual-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let photos = (1..=3i64)
            .map(|id| {
                let path = directory.join(format!("{id}.png"));
                image::RgbImage::from_fn(900, 600, |x, y| {
                    let line = if (x + y * id as u32) % 23 < 9 { 40 } else { 0 };
                    image::Rgb([(x / 4) as u8, (y / 3) as u8 + line, 60 * id as u8])
                })
                .save(&path)
                .unwrap();
                connection
                    .execute(
                        "INSERT INTO photos(id,path,width,height) VALUES (?1,?2,900,600)",
                        rusqlite::params![id, path.to_string_lossy()],
                    )
                    .unwrap();
                let photo = crate::db::photo(&connection, id).unwrap().unwrap();
                crate::photo_object::PhotoObject::from_photo(&photo)
            })
            .collect();
        let window = gtk::Window::new();
        window.set_default_size(1200, 800);
        let nothing: Rc<dyn Fn()> = Rc::new(|| {});
        let editor = build(
            &window,
            photos,
            nothing.clone(),
            nothing.clone(),
            None,
            Rc::new(|_| {}),
            nothing,
        );
        window.set_child(Some(&editor.root));
        window.present();
        let context = glib::MainContext::default();
        let wait = |what: &str, done: &dyn Fn() -> bool| {
            for _ in 0..2000 {
                while context.iteration(false) {}
                if done() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("never happened: {what}");
        };
        let commands = editor.hooks.commands.clone();
        send(&commands, CollageCommand::SetBorder(PhotoBorder::Black));
        wait("the Fit canvas", &|| editor.canvas.width() > 100);
        let fit = editor.canvas.width();

        let edge = export_edge(&editor.project.borrow());
        let scale = editor.canvas.scale_factor();
        editor.set_actual_size(true);
        wait("1:1", &|| editor.canvas.width() == edge as i32 / scale);
        let shown = || {
            let frames = editor.frames.borrow();
            assert!(frames[0].photo.is_mapped(), "the tiles are not on screen");
            (frames[0].photo.width_request(), frames[0].photo.height_request())
        };
        let before = shown();

        // No main loop turn between the slider and the look.
        send(&commands, CollageCommand::SetBorderGap(0.02));
        let after = shown();
        assert!(after.0 < before.0 && after.1 < before.1, "{before:?} {after:?}");

        // At rest every tile holds the export's photo, pixel for pixel, also
        // a turned one.
        send(&commands, CollageCommand::Rotate(1, 1));
        let difference = |export: &image::RgbaImage| {
            let paintable = gtk::WidgetPaintable::new(Some(&editor.canvas));
            let snapshot = gtk::Snapshot::new();
            let (w, h) = (editor.canvas.width() as f64, editor.canvas.height() as f64);
            paintable.snapshot(&snapshot, w, h);
            let Some(node) = snapshot.to_node() else {
                return f64::MAX;
            };
            let renderer = gtk::gsk::CairoRenderer::new();
            renderer.realize(None::<&gtk::gdk::Surface>).unwrap();
            let bounds = gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
            let texture = renderer.render_texture(&node, Some(&bounds));
            renderer.unrealize();
            let mut download = gtk::gdk::TextureDownloader::new(&texture);
            download.set_format(gtk::gdk::MemoryFormat::R8g8b8a8);
            let pixels = download.download_bytes().0;
            assert_eq!(pixels.len(), export.as_raw().len());
            let sum: u64 = (pixels.iter().zip(export.as_raw()))
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            sum as f64 / pixels.len() as f64
        };
        for gap in [0.02, 0.0] {
            send(&commands, CollageCommand::SetBorderGap(gap));
            let project = editor.project.borrow().clone();
            let (w, h) = super::super::render::canvas_size(&project, edge);
            wait("the export's photos", &|| {
                let frames = editor.frames.borrow();
                project.items.iter().zip(frames.iter()).all(|(item, frame)| {
                    let plan = super::super::tile_plan::TilePlan::of(&project, item, w, h);
                    frame.holds(&photo_key(&item.photo), plan.photo_size(1_500_000, 1_000_000))
                })
            });
            let export =
                super::super::render::compose(&project, edge, &Default::default()).unwrap();
            let far = Cell::new(f64::MAX);
            wait("a drawn frame", &|| {
                far.set(difference(&export));
                far.get() < f64::MAX
            });
            let far = far.get();
            assert!(far < 0.05, "gap {gap}: {far:.3} of 255 from the export on average");
        }

        editor.set_actual_size(false);
        wait("Fit again", &|| editor.canvas.width() == fit);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn the_preview_draws_no_shadow_or_outline_around_tiles() {
        adw::init().expect("GTK display required");
        let window = gtk::Window::new();
        window.set_default_size(1200, 800);
        let editor = build(
            &window,
            Vec::new(),
            Rc::new(|| {}),
            Rc::new(|| {}),
            None,
            Rc::new(|_| {}),
            Rc::new(|| {}),
        );
        window.set_child(Some(&editor.root));
        window.present();
        let context = glib::MainContext::default();
        for _ in 0..200 {
            while context.iteration(false) {}
            if editor.canvas.width() > 100 && editor.canvas.height() > 100 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        {
            let mut project = editor.project.borrow_mut();
            project.items = (0..5)
                .map(|i| CollageItem {
                    photo: CollagePhoto {
                        id: i,
                        folder_id: None,
                        path: String::new(),
                        filename: String::new(),
                        thumbnail_path: None,
                        mtime: 0,
                        size_bytes: 0,
                        library_rotation: 0,
                        edit_recipe: String::new(),
                        aspect_ratio: if i % 2 == 0 { 1.5 } else { 0.66 },
                        visual_weight: 0.5,
                        source_long_edge: 0,
                    },
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                    rotation: 0.0,
                    z: i as usize,
                })
                .collect();
            project.background = Background::White;
            project.border = PhotoBorder::None;
            project.spacing = 0.04;
            project.relayout();
        }
        refresh_preview(
            &editor.canvas,
            &editor.frames,
            &editor.project,
            &editor.hooks,
        );
        let (w, h) = (editor.canvas.width(), editor.canvas.height());
        // The paintable shows the canvas's last drawn frame: wait for one.
        let paintable = gtk::WidgetPaintable::new(Some(&editor.canvas));
        let mut node = None;
        for _ in 0..300 {
            while context.iteration(false) {}
            let snapshot = gtk::Snapshot::new();
            paintable.snapshot(&snapshot, w as f64, h as f64);
            node = snapshot.to_node();
            if node.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let node = node.expect("the canvas drew a frame");
        let renderer = gtk::gsk::CairoRenderer::new();
        renderer.realize(None::<&gtk::gdk::Surface>).unwrap();
        let texture = renderer.render_texture(&node, None);
        renderer.unrealize();
        let (tw, th) = (texture.width() as usize, texture.height() as usize);
        let mut pixels = vec![0u8; tw * th * 4];
        texture.download(&mut pixels, tw * 4);
        let project = editor.project.borrow();
        let inside = |x: f32, y: f32| {
            project.items.iter().any(|item| {
                x >= item.x * w as f32 - 1.0
                    && x <= (item.x + item.width) * w as f32 + 1.0
                    && y >= item.y * h as f32 - 1.0
                    && y <= (item.y + item.height) * h as f32 + 1.0
            })
        };
        // Just outside each tile edge, the canvas must be plain background.
        let mut checked = 0;
        for item in &project.items {
            let (x0, y0) = (item.x * w as f32, item.y * h as f32);
            let (x1, y1) = (x0 + item.width * w as f32, y0 + item.height * h as f32);
            let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            for (x, y) in [
                (cx, y1 + 4.0),
                (x1 + 4.0, cy),
                (cx, y0 - 4.0),
                (x0 - 4.0, cy),
            ] {
                // Skip the canvas's own 1 px edge and points inside tiles.
                if x < 3.0 || y < 3.0 || x > w as f32 - 3.0 || y > h as f32 - 3.0 || inside(x, y) {
                    continue;
                }
                // The canvas CSS border offsets content by 1 px.
                let (px, py) = (x as usize + 1, y as usize + 1);
                let i = (py * tw + px) * 4;
                let rgb = &pixels[i..i + 3];
                assert!(
                    rgb.iter().all(|c| *c >= 250),
                    "pixel at {px},{py} beside a tile is {rgb:?}, not the white background"
                );
                checked += 1;
            }
        }
        assert!(checked >= 4, "only {checked} gap pixels checked");
    }
}

#[cfg(test)]
mod sharp_preview_tests {
    use super::*;

    #[test]
    fn previews_no_longer_shown_go_once_there_are_many() {
        let key = |index: usize| (format!("/{index}.nef"), 0, String::new());
        let mut cache: std::collections::HashMap<PhotoKey, ()> =
            (0..2 + SHARP_SPARE).map(|index| (key(index), ())).collect();
        let shown = [key(0), key(1)].into_iter().collect();
        trim_sharp(&mut cache, &shown);
        assert_eq!(cache.len(), 2 + SHARP_SPARE, "kept for Undo");
        cache.insert(key(99), ());
        trim_sharp(&mut cache, &shown);
        let left: std::collections::HashSet<_> = cache.keys().cloned().collect();
        assert_eq!(left, shown);
    }
}
