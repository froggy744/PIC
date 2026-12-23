use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::Connection;

use super::adjustments::{Adjustment, Section};
use super::colour_loupe::ColourLoupe;
use super::live_gpu::{
    drag_shows_drafts, gpu_base_recipe, gpu_draws_preview, gpu_tone_supported_for_view,
    EditRendererMode, LiveGpuCanvas,
};
use super::look::Look;
use super::model::{
    CropRect, EditRecipe, EditSession, OverlayAnchor, OverlaySpec, TextAlign, TextLayerSpec,
};
use super::original_pane::{canvas_label, OriginalPane};
use super::original_view::OriginalView;
use super::photo_proxy::{PickStage, ProxyFeed};
use super::recipe_parts::Part;
use super::style_tiles::{self, StyleTiles};

const APPLY_CROP_HINT: &str = "Apply crop";

/// What stays the same when the editor moves on to another photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorView {
    tool: usize,
    panel_width: i32,
}

pub struct EditEditor {
    pub root: gtk::Box,
    /// The tool tabs, in order, and the pane beside the canvas.
    tools: [gtk::ToggleButton; 6],
    panes: gtk::Paned,
    save_changes: Rc<dyn Fn() -> bool>,
    /// Keeps the developed RAW frame while the editor is open; dropped with
    /// the editor (`crate::full_resolution`).
    _full_resolution: crate::full_resolution::FullResolutionUse,
    /// The preview worker and its full-size base frames: the thread ends
    /// and the frames are freed when the editor drops.
    preview_worker: PreviewWorker,
    raw_auto_stop: Arc<std::sync::atomic::AtomicBool>,
    preview_base_cache: Arc<Mutex<Vec<PreviewBase>>>,
    /// The small copy of the photo behind the histogram and the navigator.
    proxy: super::photo_proxy::ProxyFeed,
    /// Closure slots that close `Rc` cycles (a panel's sync closure reaches
    /// `sync_controls`, which reads the slot); emptied on drop.
    closure_slots: Vec<Rc<RefCell<Option<Rc<dyn Fn()>>>>>,
    picture: gtk::Picture,
    gpu_canvas: Option<LiveGpuCanvas>,
    original_pane: OriginalPane,
    photo_id: i64,
    back_button: gtk::Button,
    fit_action: Rc<dyn Fn()>,
    set_manual_zoom_action: Rc<dyn Fn(f64)>,
    current_fit_scale_action: Rc<dyn Fn() -> f64>,
    current_manual_zoom_scale_action: Rc<dyn Fn() -> f64>,
    one_to_one_action: Rc<dyn Fn(bool)>,
    set_library_rotation_action: Rc<dyn Fn(i32)>,
    one_to_one_sync: Rc<RefCell<Option<Box<dyn Fn(bool)>>>>,
    zoom_sync: Rc<RefCell<Option<Box<dyn Fn(f64, f64)>>>>,
    text_toggle: gtk::ToggleButton,
    draw_toggle: gtk::ToggleButton,
    escape_action: Rc<dyn Fn()>,
    undo: gtk::Button,
    redo: gtk::Button,
    export: gtk::Button,
    copy_saved: Rc<RefCell<Option<Box<dyn Fn(std::path::PathBuf)>>>>,
    first_frame_shown: Rc<Cell<bool>>,
    preview_ready: Rc<Cell<bool>>,
    placeholder_active: Rc<Cell<bool>>,
    show_placeholder_action: Rc<dyn Fn(&gtk::gdk::Paintable)>,
}

impl Drop for EditEditor {
    fn drop(&mut self) {
        self.raw_auto_stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.preview_worker.borrow_mut().take();
        self.proxy.close();
        self.preview_base_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        for slot in &self.closure_slots {
            slot.borrow_mut().take();
        }
        // Closures that outlive the editor (cycles among its signal
        // handlers) must not keep its pixels: release the displayed frame
        // and the GPU source.
        self.picture.set_paintable(None::<&gtk::gdk::Paintable>);
        self.original_pane.release();
        if let Some(gpu_canvas) = &self.gpu_canvas {
            gpu_canvas.release_source();
        }
    }
}

impl EditEditor {
    pub fn photo_id(&self) -> i64 {
        self.photo_id
    }

    /// Saves the edit when it changed since the editor opened, a pending crop
    /// and a half typed number included. The call is false when the edit is
    /// not saved (the user is told why) and the photo must stay open.
    pub fn save_changes_handle(&self) -> Rc<dyn Fn() -> bool> {
        self.save_changes.clone()
    }

    pub fn view(&self) -> EditorView {
        EditorView {
            tool: self
                .tools
                .iter()
                .position(|tool| tool.is_active())
                .unwrap_or_default(),
            panel_width: self.panes.position(),
        }
    }

    pub fn restore_view(&self, view: EditorView) {
        self.panes.set_position(view.panel_width);
        self.tools[view.tool].set_active(true);
    }

    /// Updates the icon-only Back button's tooltip for its return context.
    pub fn set_back_label(&self, label: &str, tooltip: &str) {
        self.back_button.update_property(&[gtk::accessible::Property::Label(label)]);
        self.back_button.set_tooltip_text(Some(tooltip));
    }

    pub fn fit(&self) {
        (self.fit_action)();
    }

    /// Set an absolute source-image scale. 0.0 means Fit, 1.0 is native
    /// 100%, and 2.0 is 200%. This is the shared infobar slider entry point.
    pub fn set_manual_zoom_scale(&self, native_scale: f64) {
        (self.set_manual_zoom_action)(native_scale);
    }

    pub fn current_fit_scale(&self) -> f64 {
        (self.current_fit_scale_action)()
    }

    pub fn current_manual_zoom_scale(&self) -> f64 {
        (self.current_manual_zoom_scale_action)()
    }

    pub fn set_one_to_one(&self, enabled: bool) {
        (self.one_to_one_action)(enabled);
    }

    pub fn set_library_rotation(&self, rotation: i32) {
        (self.set_library_rotation_action)(rotation);
    }

    pub fn set_one_to_one_sync_handler(&self, handler: impl Fn(bool) + 'static) {
        self.one_to_one_sync.replace(Some(Box::new(handler)));
    }

    /// Reports the new file after Save Copy (photos outside the library),
    /// just before the editor closes.
    pub fn set_copy_saved_handler(&self, handler: impl Fn(std::path::PathBuf) + 'static) {
        self.copy_saved.replace(Some(Box::new(handler)));
    }

    /// Reports absolute native-image scale together with the current Fit scale
    /// so the shared infobar slider stays synchronized with +/- and Ctrl+wheel.
    pub fn set_zoom_sync_handler(&self, handler: impl Fn(f64, f64) + 'static) {
        self.zoom_sync.replace(Some(Box::new(handler)));
    }

    /// Shared handle to the Text tab toggle, for callers that need the
    /// state after the editor has been moved into storage.
    pub fn text_toggle_handle(&self) -> gtk::ToggleButton {
        self.text_toggle.clone()
    }

    /// Switches to the Draw tab (the InfoBar Draw button opens here).
    pub fn show_draw(&self) {
        self.draw_toggle.set_active(true);
    }

    pub fn draw_is_active(&self) -> bool {
        self.draw_toggle.is_active()
    }

    /// The toolbar's Undo, Redo and Export, for the window's shortcuts.
    pub fn undo_button(&self) -> gtk::Button {
        self.undo.clone()
    }

    pub fn redo_button(&self) -> gtk::Button {
        self.redo.clone()
    }

    pub fn export_button(&self) -> gtk::Button {
        self.export.clone()
    }

    pub fn escape_action_handle(&self) -> Rc<dyn Fn()> {
        self.escape_action.clone()
    }

    /// Whether the canvas has shown the photo with its edits (or reported a
    /// preview failure) since the editor opened. The viewer waits on it
    /// before fading out over the editor.
    pub fn first_frame_shown(&self) -> bool {
        self.first_frame_shown.get()
    }

    /// Whether the first preview has been decoded and handed to the canvas
    /// (or failed). Unlike `first_frame_shown` it needs no mapped page, so
    /// the window can wait on it before showing the editor page.
    pub fn preview_ready(&self) -> bool {
        self.preview_ready.get()
    }

    /// Show `paintable` (the viewer's frame or the gallery tile, both already
    /// edited) on the canvas until the editor's own first frame replaces it,
    /// so opening never shows an empty canvas. Ignored once a preview has
    /// arrived.
    pub fn show_placeholder(&self, paintable: &gtk::gdk::Paintable) {
        (self.show_placeholder_action)(paintable);
    }

    /// Whether a stand-in from `show_placeholder` is still on the canvas.
    pub fn has_placeholder(&self) -> bool {
        self.placeholder_active.get()
    }
}

// Editor implementation fragments remain in this module so the split preserves
// the existing Rc/RefCell callback graph and private helper visibility.
include!("preview.rs");
include!("zoom.rs");
include!("crop.rs");
include!("controls.rs");
include!("curve_ui.rs");
include!("light_ui.rs");
include!("colour_ui.rs");
include!("histogram_ui.rs");
include!("canvas_pick.rs");
include!("mixer_ui.rs");
include!("grading_ui.rs");
include!("white_balance_ui.rs");
include!("undo.rs");
include!("export.rs");
include!("panel_ui.rs");
include!("overlays_ui.rs");
include!("draw_ui.rs");
include!("text_ui.rs");
include!("presets_ui.rs");

/// What a layer key asks of the active Text or Draw panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerKey {
    Delete,
    Copy,
    Cut,
    Paste,
}

fn layer_key(key: gtk::gdk::Key, modifiers: gtk::gdk::ModifierType) -> Option<LayerKey> {
    use gtk::gdk::{Key, ModifierType};
    let modifiers = modifiers & gtk::accelerator_get_default_mod_mask();
    if modifiers.is_empty() {
        return matches!(key, Key::Delete | Key::KP_Delete).then_some(LayerKey::Delete);
    }
    if modifiers != ModifierType::CONTROL_MASK {
        return None;
    }
    match key {
        Key::c | Key::C => Some(LayerKey::Copy),
        Key::x | Key::X => Some(LayerKey::Cut),
        Key::v | Key::V => Some(LayerKey::Paste),
        _ => None,
    }
}

/// Copied layers, kept per kind for the whole app session so they can be
/// pasted into another photo. Each paste lands a step down and to the right
/// of the last one.
#[derive(Default)]
struct LayerClipboard {
    text: Vec<TextLayerSpec>,
    drawings: Vec<super::model::DrawAnnotation>,
}

const LAYER_PASTE_OFFSET: f32 = 0.02;

thread_local! {
    static LAYER_CLIPBOARD: RefCell<LayerClipboard> = RefCell::new(LayerClipboard::default());
}

// Delete, Copy, Cut and Paste belong to the active panel even when a list or
// style control has focus. Leave editing keys to caption, numeric and popup
// widgets.
fn selection_keys(
    text: gtk::ToggleButton,
    draw: gtk::ToggleButton,
    text_action: impl Fn(LayerKey) + 'static,
    draw_action: Rc<dyn Fn(LayerKey)>,
) -> gtk::EventControllerKey {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |controller, key, _, modifiers| {
        let Some(action) = layer_key(key, modifiers) else {
            return glib::Propagation::Proceed;
        };
        let focus = controller
            .widget()
            .and_then(|widget| widget.root())
            .and_then(|root| gtk::prelude::RootExt::focus(&root));
        if std::iter::successors(focus, |widget| widget.parent()).any(|widget| {
            widget.is::<gtk::Editable>()
                || widget.is::<gtk::TextView>()
                || widget.is::<gtk::Popover>()
        }) {
            return glib::Propagation::Proceed;
        }
        if text.is_active() {
            text_action(action);
        } else if draw.is_active() {
            draw_action(action);
        } else {
            return glib::Propagation::Proceed;
        }
        glib::Propagation::Stop
    });
    keys
}

/// A finished CPU frame of the edit and what it was rendered for.
struct EditedFrame {
    recipe: EditRecipe,
    rotation: i32,
    native: bool,
    dimensions: (i32, i32),
    texture: gtk::gdk::MemoryTexture,
}

/// The Original button: hold it to look at the original, click it to stay
/// there and again to come back; the keyboard and assistive tools toggle it.
/// `strip` is the box holding the button. `ready` is false while the editor is
/// still opening.
fn connect_original_button(
    strip: &gtk::Box,
    button: &gtk::ToggleButton,
    syncing: Rc<Cell<bool>>,
    view: Rc<RefCell<OriginalView>>,
    session: Rc<RefCell<EditSession>>,
    ready: impl Fn() -> bool + 'static,
    sync: Rc<dyn Fn()>,
    show: Rc<dyn Fn()>,
) {
    let ready = Rc::new(ready);
    // On the strip, not the button: a press claimed there never reaches the
    // button, whose own click would toggle it back. The end comes after every
    // press, wherever the pointer went.
    let press = gtk::GestureDrag::new();
    press.set_button(1);
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    press.connect_drag_begin({
        let (view, session, show) = (view.clone(), session.clone(), show.clone());
        let ready = ready.clone();
        let button = button.downgrade();
        move |gesture, x, y| {
            let on_button = button.upgrade().is_some_and(|button| {
                gesture
                    .widget()
                    .and_then(|strip| strip.pick(x, y, gtk::PickFlags::DEFAULT))
                    .is_some_and(|hit| hit == button || hit.is_ancestor(&button))
            });
            if !on_button {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if ready() {
                view.borrow_mut()
                    .press(&session.borrow().recipe, gesture.current_event_time());
                show();
            }
        }
    });
    press.connect_end({
        let (view, show) = (view.clone(), show.clone());
        move |gesture, _| {
            let was_on = view.borrow().is_on();
            view.borrow_mut().release(gesture.current_event_time());
            if was_on && !view.borrow().is_on() {
                show();
            }
        }
    });
    strip.add_controller(press);
    button.connect_toggled(move |button| {
        if syncing.get() {
            return;
        }
        if ready() {
            view.borrow_mut()
                .set(button.is_active(), &session.borrow().recipe);
            show();
        } else {
            sync();
        }
    });
}

fn pan_drag_should_claim(can_scroll: bool, canvas_tool_active: bool) -> bool {
    can_scroll && !canvas_tool_active
}

// Apply native scroll geometry even when the GPU reuses its source texture.
fn apply_native_preview_layout(
    picture: &gtk::Picture,
    scroll: &gtk::ScrolledWindow,
    dimensions: (i32, i32),
    anchor: Option<OneToOneAnchor>,
    native_one_to_one: Rc<Cell<bool>>,
) {
    apply_canvas_one_to_one(picture, scroll, dimensions);
    let (width, height) = native_canvas_size(scroll, dimensions);
    scroll.add_tick_callback(move |scroll, frame_clock| {
        // A queued allocation must not move the image after returning to Fit.
        if !native_one_to_one.get() {
            return glib::ControlFlow::Break;
        }
        let hadj = scroll.hadjustment();
        let vadj = scroll.vadjustment();
        if hadj.upper() < width as f64 || vadj.upper() < height as f64 {
            return glib::ControlFlow::Continue;
        }
        let (target_h, target_v) = match anchor {
            Some(OneToOneAnchor::Cursor {
                normalized_x,
                normalized_y,
                pointer_x,
                pointer_y,
            }) => (
                normalized_scroll_target(normalized_x, pointer_x, hadj.page_size(), width as f64),
                normalized_scroll_target(normalized_y, pointer_y, vadj.page_size(), height as f64),
            ),
            _ => (
                one_to_one_scroll_target(0.0, 0.0, hadj.page_size(), 1.0, width as f64, false),
                one_to_one_scroll_target(0.0, 0.0, vadj.page_size(), 1.0, height as f64, false),
            ),
        };
        hadj.set_value(target_h.clamp(hadj.lower(), (hadj.upper() - hadj.page_size()).max(hadj.lower())));
        vadj.set_value(target_v.clamp(vadj.lower(), (vadj.upper() - vadj.page_size()).max(vadj.lower())));
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_EDIT_1TO1 settled frame={} target={}x{} h={:.1}/{:.1}/{:.1} v={:.1}/{:.1}/{:.1}",
                frame_clock.frame_time(), width, height,
                hadj.value(), hadj.upper(), hadj.page_size(),
                vadj.value(), vadj.upper(), vadj.page_size(),
            );
        }
        glib::ControlFlow::Break
    });
}

fn cpu_fallback_reason(recipe: &EditRecipe) -> &'static str {
    // A recipe the shader can draw falls back only for the view: GPU Auto
    // corrections are approved for native 1:1 with no library rotation.
    super::tone::gpu_unsupported_reason(recipe).unwrap_or("auto_needs_native_view")
}

pub fn build(
    parent: &gtk::Window,
    connection: Rc<RefCell<Connection>>,
    photo: crate::photo_object::PhotoObject,
    on_close: Rc<dyn Fn()>,
    on_saved: Rc<dyn Fn(crate::photo_object::PhotoObject)>,
    start_export: Rc<dyn Fn(Vec<super::export_batch::ExportJob>)>,
) -> EditEditor {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.set_hexpand(true);
    root.set_vexpand(true);
    // Lets a theme own the surface behind the toolbar's margins; without a
    // background here they show whatever page surface lies underneath.
    root.add_css_class("edit-mode-root");

    // Height and side padding come from the theme CSS (.edit-mode-toolbar),
    // so the bar stays one compact row in every theme.
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    toolbar.add_css_class("toolbar");
    toolbar.add_css_class("edit-mode-toolbar");

    let panel_tabs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    panel_tabs.set_valign(gtk::Align::Center);
    panel_tabs.add_css_class("linked");
    panel_tabs.add_css_class("edit-panel-tabs");

    let tools_toggle = gtk::ToggleButton::with_label("Tools");
    tools_toggle.set_active(true);
    tools_toggle.set_tooltip_text(Some("Light and colour adjustments"));
    let filters_toggle = gtk::ToggleButton::with_label("Filters");
    filters_toggle.set_group(Some(&tools_toggle));
    filters_toggle.set_tooltip_text(Some("Photo filters"));
    let crop_toggle = gtk::ToggleButton::with_label("Crop");
    crop_toggle.set_group(Some(&tools_toggle));
    crop_toggle.set_tooltip_text(Some("Crop and straighten"));
    let overlays_toggle = gtk::ToggleButton::with_label("Overlays");
    overlays_toggle.set_group(Some(&tools_toggle));
    overlays_toggle.set_tooltip_text(Some("Add PNG or JPEG"));
    let text_toggle = gtk::ToggleButton::with_label("Text");
    text_toggle.set_group(Some(&tools_toggle));
    text_toggle.set_tooltip_text(Some("Add or edit text"));
    let draw_toggle = gtk::ToggleButton::with_label("Draw");
    draw_toggle.set_group(Some(&tools_toggle));
    draw_toggle.set_tooltip_text(Some("Draw and annotate"));
    for button in [
        &tools_toggle,
        &filters_toggle,
        &crop_toggle,
        &overlays_toggle,
        &text_toggle,
        &draw_toggle,
    ] {
        button.add_css_class("flat");
    }
    panel_tabs.append(&tools_toggle);
    panel_tabs.append(&filters_toggle);
    panel_tabs.append(&crop_toggle);
    panel_tabs.append(&overlays_toggle);
    panel_tabs.append(&text_toggle);
    panel_tabs.append(&draw_toggle);

    toolbar.append(&panel_tabs);

    let toolbar_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    toolbar_spacer.set_hexpand(true);
    toolbar.append(&toolbar_spacer);

    // Dividers carry the gaps between the action groups.
    let toolbar_actions = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    toolbar_actions.set_valign(gtk::Align::Center);
    toolbar_actions.add_css_class("edit-toolbar-actions");
    toolbar.append(&toolbar_actions);

    // The photo actions share the tab strip's look (each theme styles
    // .edit-panel-tabs), so both ends of the bar read as one control family.
    let action_tabs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    action_tabs.set_valign(gtk::Align::Center);
    action_tabs.add_css_class("linked");
    action_tabs.add_css_class("edit-panel-tabs");
    action_tabs.add_css_class("edit-action-tabs");
    toolbar_actions.append(&action_tabs);
    let action_tab = |icon_name, tooltip| {
        let button = gtk::Button::from_icon_name(icon_name);
        button.add_css_class("flat");
        button.add_css_class("edit-action-tab");
        button.set_tooltip_text(Some(tooltip));
        action_tabs.append(&button);
        button
    };
    let undo = action_tab("edit-undo-symbolic", "Undo");
    let redo = action_tab("edit-redo-symbolic", "Redo");
    // The shortcut is in the tooltip only, not in the accessible name.
    undo.update_property(&[gtk::accessible::Property::Label("Undo")]);
    undo.set_tooltip_text(Some("Undo (Ctrl+Z)"));
    redo.update_property(&[gtk::accessible::Property::Label("Redo")]);
    redo.set_tooltip_text(Some("Redo (Ctrl+Y)"));
    let original_button = gtk::ToggleButton::new();
    original_button.set_icon_name(crate::toolbar_action::icons::ORIGINAL);
    original_button.add_css_class("flat");
    original_button.add_css_class("edit-action-tab");
    original_button.set_tooltip_text(Some("Hold or click to show original"));
    original_button.update_property(&[gtk::accessible::Property::Label("Original")]);
    action_tabs.append(&original_button);
    let beside_button = gtk::ToggleButton::new();
    beside_button.set_icon_name(crate::toolbar_action::icons::COMPARE);
    beside_button.add_css_class("flat");
    beside_button.add_css_class("edit-action-tab");
    beside_button.set_tooltip_text(Some("Original and edit side by side"));
    beside_button.update_property(&[gtk::accessible::Property::Label("Side by side")]);
    action_tabs.append(&beside_button);
    let separator = gtk::Separator::new(gtk::Orientation::Vertical);
    separator.set_valign(gtk::Align::Center);
    separator.add_css_class("edit-toolbar-divider");
    action_tabs.append(&separator);
    let reset = action_tab(
        "document-revert-symbolic",
        "Reset all edits",
    );
    let export = action_tab(
        "document-save-symbolic",
        "Export edited photo",
    );
    export.update_property(&[gtk::accessible::Property::Label("Export edited photo")]);
    export.set_tooltip_text(Some("Export edited photo (Shift+X)"));
    let copy = action_tab(
        "edit-copy-symbolic",
        "Copy edited photo",
    );

    let done = gtk::Button::new();
    let done_content = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    done_content.append(&gtk::Image::from_icon_name("object-select-symbolic"));
    // A photo outside the library has no catalogue row to keep its edits,
    // so its editor saves them as a new file instead.
    let outside_library = photo.is_outside_library();
    done_content.append(&gtk::Label::new(Some(if outside_library {
        "Save Copy"
    } else {
        "Done"
    })));
    if outside_library {
        done.set_tooltip_text(Some(
            "Save copy beside original",
        ));
    }
    done.set_child(Some(&done_content));
    done.add_css_class("suggested-action");
    done.add_css_class("edit-toolbar-done");

    // Close and Done finish the session: a third strip matching the other
    // two, with Close as a strip icon and Done as the primary button in it.
    let finish_divider = gtk::Separator::new(gtk::Orientation::Vertical);
    finish_divider.set_valign(gtk::Align::Center);
    finish_divider.add_css_class("edit-toolbar-divider");
    toolbar_actions.append(&finish_divider);
    let finish_tabs = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    finish_tabs.set_valign(gtk::Align::Center);
    finish_tabs.add_css_class("linked");
    finish_tabs.add_css_class("edit-panel-tabs");
    finish_tabs.add_css_class("edit-finish-tabs");
    let back = gtk::Button::from_icon_name("go-previous-symbolic");
    back.add_css_class("flat");
    back.add_css_class("edit-action-tab");
    back.set_tooltip_text(Some("Close editor without saving"));
    finish_tabs.append(&back);
    finish_tabs.append(&done);
    toolbar_actions.append(&finish_tabs);
    root.append(&toolbar);

    let missing_overlay_warning = gtk::Revealer::new();
    missing_overlay_warning.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    let warning_content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    warning_content.set_margin_top(8);
    warning_content.set_margin_bottom(8);
    warning_content.set_margin_start(12);
    warning_content.set_margin_end(12);
    warning_content.add_css_class("card");
    let warning_icon = gtk::Image::from_icon_name("dialog-warning-symbolic");
    warning_icon.set_pixel_size(18);
    warning_icon.add_css_class("warning");
    warning_content.append(&warning_icon);
    let warning_label = gtk::Label::new(Some(
        "An overlay image is missing or unreadable. Restore the file at its saved location to show it again.",
    ));
    warning_label.set_xalign(0.0);
    warning_label.set_wrap(true);
    warning_label.set_hexpand(true);
    warning_content.append(&warning_label);
    let show_overlays = gtk::Button::with_label("Show Overlays");
    show_overlays.add_css_class("flat");
    show_overlays.connect_clicked({
        let overlays_toggle = overlays_toggle.clone();
        move |_| overlays_toggle.set_active(true)
    });
    warning_content.append(&show_overlays);
    missing_overlay_warning.set_child(Some(&warning_content));
    missing_overlay_warning.set_reveal_child(false);
    root.append(&missing_overlay_warning);

    // The editor tools use a real split pane, matching the adjustable main
    // sidebar. Users can drag the divider to give the controls or preview more
    // room instead of being locked to one fixed editing-panel width.
    let body = gtk::Paned::new(gtk::Orientation::Horizontal);
    body.add_css_class("edit-body-paned");
    body.set_hexpand(true);
    body.set_vexpand(true);
    body.set_position(360);
    body.set_resize_start_child(false);
    // Allow the divider to reduce the visible panel width. The Stack measures
    // only its active page, and each panel's controls adapt within the viewport.
    body.set_shrink_start_child(true);
    body.set_wide_handle(true);
    root.append(&body);
    // Keep the inspector usable when the divider is dragged left; below this
    // width its controls would be hidden by clipping. Respect the available
    // window width when the preview pane is already at its minimum.
    const MIN_EDIT_PANEL_WIDTH: i32 = 305;
    let tools_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let keep_panel_usable = {
        let tools_box = tools_box.downgrade();
        move |paned: &gtk::Paned| {
            // A wide font, as in the Terminal theme, needs more.
            let needed = tools_box.upgrade().map_or(0, |tools| {
                tools.measure(gtk::Orientation::Horizontal, -1).0
            });
            let lower = paned.min_position();
            let upper = paned.max_position();
            let minimum = MIN_EDIT_PANEL_WIDTH.max(needed).clamp(lower, upper);
            if paned.position() < minimum {
                paned.set_position(minimum);
            }
        }
    };
    body.connect_position_notify(keep_panel_usable.clone());
    // Another theme or font can need more width while the divider stands
    // still: this empty strip then grows with the Tools page.
    let width_watch = gtk::DrawingArea::new();
    width_watch.set_can_target(false);
    width_watch.connect_resize({
        let body = body.downgrade();
        move |_, _, _| {
            let (body, keep_panel_usable) = (body.clone(), keep_panel_usable.clone());
            glib::idle_add_local_once(move || {
                if let Some(body) = body.upgrade() {
                    keep_panel_usable(&body);
                }
            });
        }
    });

    let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sidebar.set_hexpand(true);
    sidebar.set_halign(gtk::Align::Fill);

    let filters_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    filters_box.add_css_class("pic-editor-panel");
    filters_box.set_valign(gtk::Align::Start);
    filters_box.set_hexpand(true);
    filters_box.set_vexpand(true);
    filters_box.set_margin_top(14);
    filters_box.set_margin_bottom(16);
    filters_box.set_margin_start(16);
    filters_box.set_margin_end(16);
    let crop_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    crop_box.add_css_class("pic-editor-panel");
    crop_box.set_valign(gtk::Align::Start);
    crop_box.set_hexpand(true);
    crop_box.set_vexpand(true);
    crop_box.set_margin_top(14);
    crop_box.set_margin_bottom(16);
    crop_box.set_margin_start(16);
    crop_box.set_margin_end(16);
    let overlays_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    overlays_box.add_css_class("pic-editor-overlay-controls");
    overlays_box.add_css_class("pic-editor-panel");
    overlays_box.set_valign(gtk::Align::Start);
    overlays_box.set_hexpand(true);
    overlays_box.set_vexpand(true);
    overlays_box.set_margin_top(14);
    overlays_box.set_margin_bottom(16);
    overlays_box.set_margin_start(16);
    overlays_box.set_margin_end(16);
    let text_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    text_box.add_css_class("pic-editor-text-controls");
    text_box.add_css_class("pic-editor-panel");
    text_box.set_valign(gtk::Align::Start);
    text_box.set_hexpand(true);
    text_box.set_vexpand(true);
    text_box.set_halign(gtk::Align::Fill);
    text_box.set_margin_top(14);
    text_box.set_margin_bottom(16);
    text_box.set_margin_start(16);
    text_box.set_margin_end(16);
    let draw_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    draw_box.add_css_class("pic-editor-draw-controls");
    draw_box.add_css_class("pic-editor-panel");
    draw_box.set_valign(gtk::Align::Start);
    draw_box.set_hexpand(true);
    draw_box.set_vexpand(true);
    draw_box.set_margin_top(14);
    draw_box.set_margin_bottom(16);
    draw_box.set_margin_start(16);
    draw_box.set_margin_end(16);
    let tools_scroll = gtk::ScrolledWindow::new();
    tools_scroll.set_hexpand(true);
    tools_scroll.set_halign(gtk::Align::Fill);
    tools_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    tools_scroll.set_vexpand(true);
    let tools_tabs = ToolsTabs::new(&connection, &tools_scroll);
    let [light_page, colour_page, detail_page] = &tools_tabs.pages;
    tools_scroll.set_child(Some(&tools_tabs.stack));
    // The tabs and the resets stay in view while a tab scrolls.
    tools_box.add_css_class("pic-editor-panel");
    tools_box.append(&tools_tabs.bar);
    tools_box.append(&tools_scroll);
    tools_box.append(&tools_tabs.footer);
    tools_box.append(&width_watch);
    let filters_scroll = gtk::ScrolledWindow::new();
    filters_scroll.set_hexpand(true);
    filters_scroll.set_halign(gtk::Align::Fill);
    filters_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    filters_scroll.set_child(Some(&filters_box));
    let crop_scroll = gtk::ScrolledWindow::new();
    crop_scroll.set_hexpand(true);
    crop_scroll.set_halign(gtk::Align::Fill);
    crop_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    crop_scroll.set_child(Some(&crop_box));
    let overlays_scroll = gtk::ScrolledWindow::new();
    overlays_scroll.set_hexpand(true);
    overlays_scroll.set_halign(gtk::Align::Fill);
    overlays_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    overlays_scroll.set_child(Some(&overlays_box));
    let text_scroll = gtk::ScrolledWindow::new();
    text_scroll.set_hexpand(true);
    text_scroll.set_halign(gtk::Align::Fill);
    text_scroll.set_direction(gtk::TextDirection::Ltr);
    text_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    text_scroll.set_min_content_width(1);
    text_scroll.set_propagate_natural_width(false);
    text_scroll.set_child(Some(&text_box));
    let draw_scroll = gtk::ScrolledWindow::new();
    draw_scroll.set_hexpand(true);
    draw_scroll.set_halign(gtk::Align::Fill);
    draw_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    draw_scroll.set_child(Some(&draw_box));
    text_box.set_direction(gtk::TextDirection::Ltr);
    let text_horizontal_adjustment = text_scroll.hadjustment();
    text_horizontal_adjustment.connect_changed(|adjustment| {
        adjustment.set_value(adjustment.lower());
    });
    text_horizontal_adjustment.connect_value_changed(|adjustment| {
        let left = adjustment.lower();
        if adjustment.value() > left {
            adjustment.set_value(left);
        }
    });
    // These panels have no horizontal scrollbar. If their contents briefly
    // outmeasure the viewport during a resize, keep the viewport anchored at
    // its left edge so section headings cannot scroll out of view.
    for scroll in [
        tools_scroll.clone(),
        filters_scroll.clone(),
        crop_scroll.clone(),
        overlays_scroll.clone(),
        text_scroll.clone(),
        draw_scroll.clone(),
    ] {
        scroll.connect_notify_local(Some("width"), |scroll, _| {
            // Width notification arrives before GTK recomputes the child and
            // adjustment bounds. Reset after that layout pass or the old
            // horizontal offset can leave the left side of controls clipped.
            let scroll = scroll.clone();
            glib::idle_add_local_once(move || {
                let adjustment = scroll.hadjustment();
                adjustment.set_value(adjustment.lower());
            });
        });
    }
    let panel_stack = gtk::Stack::new();
    panel_stack.set_hexpand(true);
    panel_stack.set_vexpand(true);
    panel_stack.set_halign(gtk::Align::Fill);
    // Hidden panels such as Overlays/Text have wider natural controls; they
    // must not impose their minimum width on the visible Tools page.
    panel_stack.set_hhomogeneous(false);
    panel_stack.add_css_class("edit-panel-pages");
    panel_stack.add_named(&tools_box, Some("tools"));
    panel_stack.add_named(&filters_scroll, Some("filters"));
    panel_stack.add_named(&crop_scroll, Some("crop"));
    panel_stack.add_named(&overlays_scroll, Some("overlays"));
    panel_stack.add_named(&text_scroll, Some("text"));
    panel_stack.add_named(&draw_scroll, Some("draw"));
    panel_stack.set_visible_child(&tools_box);
    sidebar.append(&panel_stack);
    body.set_start_child(Some(&sidebar));

    let preview_area = gtk::Overlay::new();
    preview_area.set_hexpand(true);
    preview_area.set_vexpand(true);
    preview_area.set_margin_top(12);
    preview_area.set_margin_bottom(12);
    preview_area.set_margin_start(12);
    preview_area.set_margin_end(12);
    preview_area.add_css_class("edit-preview");
    // The canvas, next to the tools, and the original pane (side by side),
    // always equally large.
    let canvas_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    canvas_row.set_homogeneous(true);
    canvas_row.append(&preview_area);
    body.set_end_child(Some(&canvas_row));

    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(true);
    picture.set_hexpand(true);
    picture.set_vexpand(true);

    let canvas_layer = gtk::Overlay::new();
    canvas_layer.set_child(Some(&picture));
    let renderer_mode = EditRendererMode::from_environment();
    let gpu_canvas = renderer_mode
        .should_attempt_gpu()
        .then(|| LiveGpuCanvas::new_for_mode(renderer_mode));
    if let Some(gpu_canvas) = &gpu_canvas {
        canvas_layer.add_overlay(&gpu_canvas.widget());
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_EDIT_RENDERER renderer=gpu status=initialization_attempt mode={renderer_mode:?}");
        }
    } else if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!("PIC_EDIT_RENDERER renderer=cpu mode={renderer_mode:?}");
    }

    let picture_scroll = gtk::ScrolledWindow::new();
    picture_scroll.set_hexpand(true);
    picture_scroll.set_vexpand(true);
    picture_scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
    picture_scroll.add_css_class("edit-canvas-stage");
    picture_scroll.set_child(Some(&canvas_layer));
    preview_area.set_child(Some(&picture_scroll));
    let original_pane = OriginalPane::new(photo.path(), &picture, &picture_scroll);
    {
        // The same margins as the canvas, sharing the gap between them.
        let root = original_pane.root();
        root.set_margin_top(12);
        root.set_margin_bottom(12);
        root.set_margin_start(6);
        root.set_margin_end(12);
        canvas_row.append(root);
        let preview_area = preview_area.clone();
        root.connect_visible_notify(move |root| {
            preview_area.set_margin_end(if root.is_visible() { 6 } else { 12 });
        });
    }

    let crop_overlay = gtk::DrawingArea::new();
    crop_overlay.set_hexpand(true);
    crop_overlay.set_vexpand(true);
    crop_overlay.set_visible(false);
    crop_overlay.set_cursor_from_name(Some("crosshair"));
    preview_area.add_overlay(&crop_overlay);

    // Overlay layer sits above the photo (and above the crop overlay in
    // stacking order) but yields pointer events unless the Overlays tab is
    // active and the recipe actually has overlays. Drawing still happens so
    // overlays remain visible on Tools/Filters tabs.
    let overlay_layer = gtk::DrawingArea::new();
    overlay_layer.set_hexpand(true);
    overlay_layer.set_vexpand(true);
    overlay_layer.set_can_target(false);
    preview_area.add_overlay(&overlay_layer);
    let draw_layer = gtk::DrawingArea::new();
    draw_layer.set_hexpand(true);
    draw_layer.set_vexpand(true);
    draw_layer.set_visible(false);
    draw_layer.set_can_target(false);
    draw_layer.set_focusable(true);
    preview_area.add_overlay(&draw_layer);
    if let Some(gpu) = &gpu_canvas {
        let gpu = gpu.clone();
        overlay_layer.connect_notify_local(Some("visible"), move |widget, _| {
            gpu.set_overlay_compositing_visible(widget.is_visible());
        });
    }

    let busy = crate::photo_loading::build();
    preview_area.add_overlay(&busy);

    // Only problems are reported over the canvas; routine progress and the
    // preview size stay hidden so nothing covers the photo.
    let status = gtk::Label::new(None);
    status.set_visible(false);
    status.set_halign(gtk::Align::Start);
    status.set_valign(gtk::Align::End);
    status.set_margin_start(12);
    status.set_margin_bottom(10);
    status.add_css_class("dim-label");
    preview_area.add_overlay(&status);

    // Names the canvas while it holds the original (`OriginalView`) or stands
    // beside it.
    let original_label = canvas_label("Original");
    original_label.set_visible(false);
    preview_area.add_overlay(&original_label);
    let original_view = Rc::new(RefCell::new(OriginalView::default()));
    let photo_is_raw =
        crate::image_format::uses(&photo.path(), crate::image_format::DecoderKind::Raw);

    let mut session = EditSession::for_photo(
        &photo.edit_recipe(),
        crate::image_format::uses(&photo.path(), crate::image_format::DecoderKind::Raw),
    );
    // Sepia is already a warm monochrome treatment, so presenting B&W and
    // Sepia as simultaneously active is misleading. Preserve old recipes by
    // letting Sepia win when both legacy flags are present.
    if session.recipe.sepia {
        session.recipe.black_white = false;
    }
    let session = Rc::new(RefCell::new(session));
    let syncing = Rc::new(Cell::new(false));
    let refresh_missing_overlay_warning: Rc<dyn Fn()> = {
        let session = session.clone();
        let warning = missing_overlay_warning.clone();
        Rc::new(move || {
            let missing = session
                .borrow()
                .recipe
                .overlays
                .iter()
                .any(|overlay| !super::overlays::overlay_readable(overlay));
            warning.set_reveal_child(missing);
        })
    };
    refresh_missing_overlay_warning();
    // Index into recipe.overlays of the overlay selected for canvas/panel
    // editing; None when nothing is selected.
    let selected_overlay: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
    let selected_text = Rc::new(TextSelection::default());
    // Filled once the Overlays panel is built so sync_controls (undo/redo,
    // reset, crop commits) can refresh the list without a dependency cycle.
    let sync_overlays_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let sync_text_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    // Filled once the Draw panel is built: undo/redo and reset drop its
    // index-based drawing selection.
    let forget_drawing_selection_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> =
        Rc::new(RefCell::new(None));
    let pending_crop = Rc::new(RefCell::new(CropRect::default()));
    let crop_aspect_preset = Rc::new(Cell::new(CropAspectPreset::Free));
    let crop_portrait = Rc::new(Cell::new(false));
    let crop_aspect_ratio = Rc::new(Cell::new(None::<f64>));
    let preview_dimensions = Rc::new(Cell::new((1i32, 1i32)));
    // 0.0 means fit-to-canvas. Positive values are display zoom factors.
    let canvas_zoom = Rc::new(Cell::new(0.0f64));
    // Preview renders are throttled to this cadence while sliders move;
    // see the queue_preview closure below.
    const PREVIEW_THROTTLE_MS: u64 = 40;
    let native_one_to_one = Rc::new(Cell::new(false));
    let active_rotation = Rc::new(Cell::new(photo.rotation().rem_euclid(360)));
    // The opening stand-in (`show_placeholder`) sits above the GPU canvas and
    // fades out over it, so the canvas itself is never drawn translucent. It
    // is drawn at the canvas's exact Fit rectangle (see StandinView).
    let standin = {
        let (mut width, mut height) = (photo.width().max(1) as f64, photo.height().max(1) as f64);
        if matches!(active_rotation.get(), 90 | 270) {
            std::mem::swap(&mut width, &mut height);
        }
        let crop = session.borrow().recipe.crop.normalized();
        if !crop.is_full() {
            width *= f64::from((crop.right - crop.left).max(0.01));
            height *= f64::from((crop.bottom - crop.top).max(0.01));
        }
        StandinView::new(preview_dimensions.clone(), (width, height))
    };
    standin.set_hexpand(true);
    standin.set_vexpand(true);
    standin.set_can_target(false);
    standin.set_visible(false);
    canvas_layer.add_overlay(&standin);
    let pending_one_to_one_anchor: Rc<RefCell<Option<OneToOneAnchor>>> =
        Rc::new(RefCell::new(None));
    let one_to_one_sync: Rc<RefCell<Option<Box<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));
    let zoom_sync: Rc<RefCell<Option<Box<dyn Fn(f64, f64)>>>> = Rc::new(RefCell::new(None));
    let generation = Rc::new(Cell::new(0u64));
    // Set once the canvas shows the edited photo: the CPU preview when it is
    // the final image, else the first GPU frame (before it, the CPU picture
    // holds only the unadjusted base).
    let first_frame_shown = Rc::new(Cell::new(false));
    let preview_ready = Rc::new(Cell::new(false));
    // A stand-in from `show_placeholder` is on the canvas. It already has the
    // recipe's overlays and drawings baked in, so their layers stay hidden
    // until the editor's own frame replaces it.
    let placeholder_active = Rc::new(Cell::new(false));
    // Open fade timing for `large_photo` results (see the preview poll).
    let opened_at = std::time::Instant::now();
    let large_photo = photo.width().saturating_mul(photo.height()) > 6_000_000;
    const OPEN_FADE_HOLD: Duration =
        Duration::from_millis(crate::lightbox::EDITOR_FADE_MS as u64 + 40);
    // Remove the stand-in once the editor's own photo is on screen: faded
    // out over EDITOR_FADE_MS when `animate`, else at once.
    let end_placeholder: Rc<dyn Fn(bool)> = {
        let placeholder_active = placeholder_active.clone();
        let overlay_layer = overlay_layer.clone();
        let draw_layer = draw_layer.clone();
        let standin = standin.clone();
        let fading = Rc::new(Cell::new(false));
        Rc::new(move |animate| {
            let finish = {
                let placeholder_active = placeholder_active.clone();
                let overlay_layer = overlay_layer.clone();
                let draw_layer = draw_layer.clone();
                let standin = standin.clone();
                move || {
                    if placeholder_active.replace(false) {
                        standin.set_visible(false);
                        standin.set_paintable(gtk::gdk::Paintable::NONE);
                        standin.set_opacity(1.0);
                        overlay_layer.set_opacity(1.0);
                        draw_layer.set_opacity(1.0);
                    }
                }
            };
            if !placeholder_active.get() {
                return;
            }
            if !animate || !standin.is_mapped() || !standin.settings().is_gtk_enable_animations() {
                finish();
                return;
            }
            if fading.replace(true) {
                return;
            }
            // Redraw at the preview's own dimensions, now known, so the
            // stand-in sits exactly on the canvas while both are visible.
            standin.queue_draw();
            let fading = fading.clone();
            let active = placeholder_active.clone();
            let started = Cell::new(None::<i64>);
            standin.add_tick_callback(move |standin, clock| {
                if !active.get() {
                    fading.set(false);
                    return glib::ControlFlow::Break;
                }
                let now = clock.frame_time();
                let start = started.get().unwrap_or(now);
                started.set(Some(start));
                let progress = ((now - start) as f64
                    / (f64::from(crate::lightbox::EDITOR_FADE_MS) * 1000.0))
                    .clamp(0.0, 1.0);
                standin.set_opacity(1.0 - progress * progress * (3.0 - 2.0 * progress));
                if progress < 1.0 {
                    return glib::ControlFlow::Continue;
                }
                fading.set(false);
                finish();
                glib::ControlFlow::Break
            });
        })
    };
    let proxy = {
        let session = session.clone();
        let photo = photo.clone();
        let rotation = active_rotation.clone();
        let preview_ready = preview_ready.clone();
        super::photo_proxy::ProxyFeed::new(move || {
            let session = session.borrow();
            preview_ready
                .get()
                .then(|| super::photo_proxy::ProxyRequest {
                    path: photo.path(),
                    rotation: rotation.get(),
                    recipe: session.recipe.clone(),
                    raw: session.raw_stage(),
                    source_long_edge: photo.width().max(photo.height()).max(0) as u32,
                })
        })
    };
    let axis_h = CanvasAxis::new(&picture_scroll.hadjustment());
    let axis_v = CanvasAxis::new(&picture_scroll.vadjustment());
    {
        let navigator = crate::navigator::Navigator::new(&preview_area, &picture_scroll);
        let wanted = proxy.clone();
        navigator.connect_wanted(move || wanted.refresh());
        let crop = navigator.clone();
        crop_overlay.connect_visible_notify(move |overlay| crop.set_enabled(!overlay.is_visible()));
        let (looking, frames) = (navigator.clone(), proxy.clone());
        proxy.add_viewer(
            move || looking.wanted(),
            move || navigator.set_image(frames.frame().as_ref().map(|frame| &frame.image)),
        );
    }
    let preview_debounce: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    // Keep source-resolution edit bases across adjustments so slider changes
    // reuse the decoded pixels instead of rereading the original.
    let preview_base_cache: Arc<Mutex<Vec<PreviewBase>>> = Arc::new(Mutex::new(Vec::new()));
    // Edit rendering keeps source resolution at every zoom level.
    // Owned by the editor (`EditEditor::drop` ends it): closures only
    // borrow the sender, so no closure that outlives the editor can keep
    // the worker thread, and the full-size frames it holds, alive.
    let preview_worker: PreviewWorker = Rc::new(RefCell::new(Some(spawn_preview_worker(
        preview_base_cache.clone(),
    ))));
    let gpu_failed = Rc::new(Cell::new(false));
    let sync_gpu_view: Rc<dyn Fn()> = if let Some(gpu_canvas) = gpu_canvas.clone() {
        let gpu_canvas = gpu_canvas.clone();
        let picture = picture.clone();
        let (axis_h, axis_v) = (axis_h.clone(), axis_v.clone());
        let picture_scroll = picture_scroll.clone();
        let preview_dimensions = preview_dimensions.clone();
        let native_one_to_one = native_one_to_one.clone();
        let canvas_zoom = canvas_zoom.clone();
        Rc::new(move || {
            let hadj = picture_scroll.hadjustment();
            let vadj = picture_scroll.vadjustment();
            let width = if hadj.page_size() > 0.0 {
                hadj.page_size()
            } else {
                picture_scroll.width().max(1) as f64
            };
            let height = if vadj.page_size() > 0.0 {
                vadj.page_size()
            } else {
                picture_scroll.height().max(1) as f64
            };
            let dimensions = preview_dimensions.get();
            let fit_scale = fit_zoom_for_canvas(&picture_scroll, dimensions);
            let scale = if native_one_to_one.get() {
                1.0
            } else if canvas_zoom.get() > 0.0 {
                fit_scale * canvas_zoom.get()
            } else {
                // Match GtkPicture's ContentFit::Contain in Fit mode. The
                // manual zoom baseline includes a margin; Fit itself does not.
                (width / dimensions.0.max(1) as f64).min(height / dimensions.1.max(1) as f64)
            };
            let device_scale = widget_device_scale(gpu_canvas.widget().upcast_ref());
            let physical_scale = if native_one_to_one.get() {
                1.0
            } else if canvas_zoom.get() > 0.0 {
                fit_scale * canvas_zoom.get()
            } else {
                scale * device_scale
            };
            let scale = logical_scale_for_physical(physical_scale, device_scale);
            let pad_x = ((width - dimensions.0 as f64 * scale) * 0.5).max(0.0);
            let pad_y = ((height - dimensions.1 as f64 * scale) * 0.5).max(0.0);
            // This runs before the layout of the frame it draws.
            gpu_canvas.set_view(
                axis_h.settle(picture.width_request()),
                axis_v.settle(picture.height_request()),
                width,
                height,
                scale,
                pad_x,
                pad_y,
            );
        })
    } else {
        Rc::new(|| {})
    };
    let last_canvas_scale = Rc::new(Cell::new(widget_device_scale(picture_scroll.upcast_ref())));
    {
        let sync_gpu_view = sync_gpu_view.clone();
        let picture = picture.clone();
        let picture_scroll = picture_scroll.clone();
        let preview_dimensions = preview_dimensions.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let zoom_sync = zoom_sync.clone();
        let last_viewport = Cell::new((0, 0));
        picture_scroll.add_tick_callback(move |scroll, _| {
            // The zoom is a multiple of Fit, and Fit follows the canvas size
            // (side by side, the window, the tool panel): keep the photo's
            // magnification, not the multiple.
            let viewport = (scroll.width(), scroll.height());
            let before = last_viewport.replace(viewport);
            if before != viewport && before.0 > 0 && canvas_zoom.get() > 0.0 {
                let dimensions = preview_dimensions.get();
                let device_scale = widget_device_scale(scroll.upcast_ref());
                let old_fit = fit_zoom_for_viewport(before, device_scale, dimensions);
                let fit = fit_zoom_for_canvas(scroll, dimensions);
                canvas_zoom.set(canvas_zoom.get() * old_fit / fit);
                if let Some(handler) = zoom_sync.borrow().as_ref() {
                    handler(fit * canvas_zoom.get(), fit);
                }
            }
            let current_scale = widget_device_scale(scroll.upcast_ref());
            let previous_scale = last_canvas_scale.replace(current_scale);
            if (current_scale - previous_scale).abs() > f64::EPSILON {
                let dimensions = preview_dimensions.get();
                if native_one_to_one.get() {
                    // Preserve the image point at the viewport centre while
                    // the source-pixel canvas changes logical dimensions.
                    let hadj = scroll.hadjustment();
                    let vadj = scroll.vadjustment();
                    let pointer_x = hadj.page_size() * 0.5;
                    let pointer_y = vadj.page_size() * 0.5;
                    let old_width = picture.width().max(1) as f64;
                    let old_height = picture.height().max(1) as f64;
                    let old_pad_x = ((hadj.page_size() - old_width) * 0.5).max(0.0);
                    let old_pad_y = ((vadj.page_size() - old_height) * 0.5).max(0.0);
                    let anchor = OneToOneAnchor::Cursor {
                        normalized_x: ((hadj.value() + pointer_x - old_pad_x) / old_width)
                            .clamp(0.0, 1.0),
                        normalized_y: ((vadj.value() + pointer_y - old_pad_y) / old_height)
                            .clamp(0.0, 1.0),
                        pointer_x,
                        pointer_y,
                    };
                    apply_native_preview_layout(
                        &picture,
                        scroll,
                        dimensions,
                        Some(anchor),
                        native_one_to_one.clone(),
                    );
                } else if canvas_zoom.get() > 0.0 {
                    apply_canvas_zoom(&picture, scroll, dimensions, canvas_zoom.get());
                }
            }
            sync_gpu_view();
            glib::ControlFlow::Continue
        });
    }

    // Drag-to-pan for the editing canvas. Keep this controller on the
    // stationary ScrolledWindow so pointer coordinates do not move with the
    // image. Crop mode sits in an overlay above it and therefore keeps its own
    // drag gesture without conflict.
    let pan_origin_h = Rc::new(Cell::new(0.0f64));
    let pan_origin_v = Rc::new(Cell::new(0.0f64));
    let pan_trace_updated = Rc::new(Cell::new(false));
    let pan_start = Rc::new(Cell::new((0.0f64, 0.0f64)));
    let canvas_pick =
        CanvasPick::new(&canvas_layer, &picture_scroll, &picture, &preview_dimensions);
    preview_area.add_overlay(&canvas_pick.loupe);
    let pan_drag = gtk::GestureDrag::new();
    pan_drag.set_button(1);
    pan_drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let picture_scroll = picture_scroll.clone();
        let pan_origin_h = pan_origin_h.clone();
        let pan_origin_v = pan_origin_v.clone();
        let pan_trace_updated = pan_trace_updated.clone();
        let native_one_to_one = native_one_to_one.clone();
        let crop_overlay = crop_overlay.clone();
        let overlays_toggle = overlays_toggle.clone();
        let text_toggle = text_toggle.clone();
        let draw_toggle = draw_toggle.clone();
        let pan_start = pan_start.clone();
        let canvas_pick = canvas_pick.clone();
        pan_drag.connect_drag_begin(move |gesture, start_x, start_y| {
            pan_start.set((start_x, start_y));
            let hadj = picture_scroll.hadjustment();
            let vadj = picture_scroll.vadjustment();
            let can_scroll = hadj.upper() > hadj.page_size() || vadj.upper() > vadj.page_size();
            let canvas_tool_active = crop_overlay.is_visible()
                || overlays_toggle.is_active()
                || text_toggle.is_active();
            let canvas_tool_active = canvas_tool_active || draw_toggle.is_active();
            pan_trace_updated.set(false);
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_EDIT_PAN begin start={start_x:.1},{start_y:.1} scrollable={} native_1to1={} tool_active={} h={:.1}/{:.1}/{:.1} v={:.1}/{:.1}/{:.1}",
                    can_scroll,
                    native_one_to_one.get(),
                    canvas_tool_active,
                    hadj.value(),
                    hadj.upper(),
                    hadj.page_size(),
                    vadj.value(),
                    vadj.upper(),
                    vadj.page_size(),
                );
            }
            if !pan_drag_should_claim(can_scroll || canvas_pick.is_on(), canvas_tool_active) {
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!("PIC_EDIT_PAN decision=denied reason=tool_active_or_not_scrollable");
                }
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            pan_origin_h.set(hadj.value());
            pan_origin_v.set(vadj.value());
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!("PIC_EDIT_PAN decision=claimed");
            }
            picture_scroll.set_cursor_from_name(Some("grabbing"));
        });
    }
    {
        let picture_scroll = picture_scroll.clone();
        let pan_origin_h = pan_origin_h.clone();
        let pan_origin_v = pan_origin_v.clone();
        let pan_trace_updated = pan_trace_updated.clone();
        pan_drag.connect_drag_update(move |_, dx, dy| {
            let hadj = picture_scroll.hadjustment();
            let vadj = picture_scroll.vadjustment();
            let max_h = (hadj.upper() - hadj.page_size()).max(hadj.lower());
            let max_v = (vadj.upper() - vadj.page_size()).max(vadj.lower());
            hadj.set_value((pan_origin_h.get() - dx).clamp(hadj.lower(), max_h));
            vadj.set_value((pan_origin_v.get() - dy).clamp(vadj.lower(), max_v));
            if !pan_trace_updated.replace(true) && std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_EDIT_PAN first_update delta={dx:.1},{dy:.1} h={:.1} v={:.1}",
                    hadj.value(),
                    vadj.value(),
                );
            }
        });
    }
    {
        let picture_scroll = picture_scroll.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let canvas_pick = canvas_pick.clone();
        pan_drag.connect_drag_end(move |_, dx, dy| {
            canvas_pick.released(pan_start.get(), dx, dy);
            if std::env::var_os("PICASA_TRACE").is_some() {
                let hadj = picture_scroll.hadjustment();
                let vadj = picture_scroll.vadjustment();
                eprintln!(
                    "PIC_EDIT_PAN end delta={dx:.1},{dy:.1} h={:.1} v={:.1}",
                    hadj.value(),
                    vadj.value(),
                );
            }
            picture_scroll.set_cursor_from_name(
                if native_one_to_one.get() || canvas_zoom.get() > 1.0 {
                    Some("grab")
                } else {
                    None
                },
            );
        });
    }
    picture_scroll.add_controller(pan_drag);

    editor_section_heading(&filters_box, "QUICK FIXES");
    let auto_row = gtk::Grid::new();
    auto_row.add_css_class("quick-fix-row");
    auto_row.set_column_spacing(6);
    auto_row.set_row_spacing(6);
    auto_row.set_column_homogeneous(true);
    let auto_contrast = gtk::ToggleButton::with_label("Auto Contrast");
    let auto_color = gtk::ToggleButton::with_label("Auto Colour");
    let auto_brightness = gtk::ToggleButton::with_label("Auto Brightness");
    let auto_enhance = gtk::ToggleButton::with_label("Auto Enhance");
    auto_enhance.set_tooltip_text(Some(
        "Recover shadow detail",
    ));
    auto_enhance.set_hexpand(true);
    auto_contrast.set_hexpand(true);
    auto_color.set_hexpand(true);
    auto_brightness.set_hexpand(true);
    for button in [&auto_enhance, &auto_contrast, &auto_color, &auto_brightness] {
        editor_neutral_button(button);
    }
    auto_row.attach(&auto_enhance, 0, 0, 1, 1);
    auto_row.attach(&auto_contrast, 1, 0, 1, 1);
    auto_row.attach(&auto_color, 0, 1, 1, 1);
    auto_row.attach(&auto_brightness, 1, 1, 1, 1);
    filters_box.append(&auto_row);
    let raw_auto = gtk::Button::with_label("RAW Auto");
    raw_auto.set_tooltip_text(Some(
        "Auto-adjust unedited RAW photos",
    ));
    raw_auto.set_visible(crate::image_format::uses(
        &photo.path(),
        crate::image_format::DecoderKind::Raw,
    ));
    editor_neutral_button(&raw_auto);
    auto_row.attach(&raw_auto, 0, 2, 2, 1);
    let auto_strength_row = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let (auto_strength, _) = editor_slider_column(
        &auto_strength_row,
        "Auto strength",
        (0.0, 100.0, 1.0),
        100.0,
        |n| format!("{n:.0}%"),
    );
    auto_strength.set_digits(0);
    filters_box.append(&auto_strength_row);
    let analyzing = Rc::new(Cell::new(false));
    let raw_auto_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));

    // Consistent with preset intensity controls: 100% is the existing full
    // look, 0% leaves the creative filter unapplied. Manual tools stay intact.
    let (filter_amount, _filter_amount_value) =
        editor_slider_column(&filters_box, "Intensity", (0.0, 100.0, 1.0), 0.0, |n| {
            format!("{n:.0}%")
        });
    filter_amount.set_digits(0);
    filter_amount.set_tooltip_text(Some(
        "Filter and Quick Fix strength",
    ));

    let presets = PresetSection::new(
        &filters_box,
        connection.clone(),
        session.clone(),
        proxy.clone(),
        photo_is_raw,
    );
    let look_tiles = StyleTiles::new(proxy.clone(), &filters_box);
    let mut looks = Vec::new();
    for (section, in_section) in Look::sections() {
        editor_section_divider(&filters_box);
        editor_section_heading(&filters_box, section);
        let grid = style_tiles::grid();
        for look in in_section {
            let (button, picture) = style_tiles::tile(look.label());
            grid.insert(&button, -1);
            // Always at full strength: at Intensity 0% all would look alike.
            look_tiles.add(picture, move |edit| {
                let mut styled = edit.clone();
                look.put_on(&mut styled);
                styled
            });
            looks.push((look, button));
        }
        filters_box.append(&grid);
    }

    // Crop has its own geometry workspace again. The tab earns its space by
    // grouping aspect ratio, orientation, straighten and crop reset controls.
    let aspect_section = editor_section(&crop_box, "ASPECT RATIO");
    let aspect_presets = [
        CropAspectPreset::Free,
        CropAspectPreset::Original,
        CropAspectPreset::Square,
        CropAspectPreset::FourThree,
        CropAspectPreset::ThreeTwo,
        CropAspectPreset::SixteenNine,
        CropAspectPreset::A4,
        CropAspectPreset::UsLetter,
    ];
    let mut aspect_buttons: Vec<(CropAspectPreset, gtk::ToggleButton)> = Vec::new();
    for preset in aspect_presets {
        let button = gtk::ToggleButton::with_label(preset.label());
        if let Some((_, first)) = aspect_buttons.first() {
            button.set_group(Some(first));
        }
        button.add_css_class("crop-aspect-button");
        editor_neutral_button(&button);
        aspect_buttons.push((preset, button));
    }
    let first_aspect = aspect_buttons[0].1.clone();
    first_aspect.set_active(true);
    let aspect_grid = editor_button_group(
        3,
        &aspect_buttons
            .iter()
            .map(|(_, button)| button)
            .collect::<Vec<_>>(),
    );
    aspect_grid.add_css_class("crop-aspect-grid");
    aspect_section.append(&aspect_grid);
    editor_section_divider(&crop_box);

    let orientation_section = editor_section(&crop_box, "ORIENTATION");
    let landscape = gtk::ToggleButton::with_label("Landscape");
    landscape.set_active(true);
    let portrait = gtk::ToggleButton::with_label("Portrait");
    portrait.set_group(Some(&landscape));
    editor_neutral_button(&landscape);
    editor_neutral_button(&portrait);
    let orientation_row = editor_button_group(2, &[&landscape, &portrait]);
    orientation_row.add_css_class("crop-orientation-row");
    orientation_section.append(&orientation_row);
    editor_section_divider(&crop_box);

    let (straighten, _straighten_value) =
        editor_slider_column(&crop_box, "Straighten", (-10.0, 10.0, 0.1), 0.0, |n| {
            format!("{n:.1}°")
        });
    straighten.set_digits(1);
    straighten.add_css_class("crop-straighten-scale");

    let reset_crop = gtk::Button::with_label("Reset Crop");
    reset_crop.set_tooltip_text(Some("Restore full frame"));
    let apply_crop_button = gtk::Button::with_label("Apply Crop");
    apply_crop_button.set_tooltip_text(Some(APPLY_CROP_HINT));
    apply_crop_button.add_css_class("suggested-action");
    apply_crop_button.add_css_class("crop-apply-button");
    editor_action_row(&crop_box, &[&reset_crop, &apply_crop_button]);

    // "Use current RAW processing" (candidate 45, owner decision Q1): only on
    // a RAW photo edited with an older process; one Undo step.
    let use_current_raw = gtk::Button::with_label("Use current RAW processing");
    use_current_raw.set_tooltip_text(Some(
        "Update RAW processing without losing edits",
    ));
    editor_neutral_button(&use_current_raw);
    let use_current_raw_row = editor_button_group(1, &[&use_current_raw]);
    use_current_raw_row.add_css_class("editor-action-row");
    use_current_raw_row.set_visible(false);
    use_current_raw_row.set_margin_top(10);
    use_current_raw_row.set_margin_start(16);
    use_current_raw_row.set_margin_end(16);
    tools_box.prepend(&use_current_raw_row);

    let mut adjustments = Vec::with_capacity(super::adjustments::ALL.len());
    histogram_strip(colour_page, &proxy);
    histogram_strip(detail_page, &proxy);
    let light = LightPanel::new(light_page, detail_page, &mut adjustments);
    let colour = ColourPanel::new(colour_page, &connection, &mut adjustments);
    let mut resets = colour.resets.clone();
    resets.extend(detail_panel(detail_page, &mut adjustments));
    let controls = Rc::new(Controls {
        is_raw: photo_is_raw,
        straighten,
        adjustments,
        mixer: colour.mixer.clone(),
        grading: colour.grading.clone(),
        auto_contrast,
        auto_color,
        auto_brightness,
        auto_enhance,
        filter_amount,
        auto_strength,
        auto_strength_row,
        light,
        looks,
    });
    controls.sync(&session.borrow().recipe);

    fill_from_middle(&controls.straighten);
    let tools_wheel = PanelWheel::install(&tools_scroll);
    for (adjustment, scale) in &controls.adjustments {
        show_slider_track(adjustment, scale);
        tools_wheel.add(scale);
    }
    for scale in controls.mixer.scales.iter().filter_map(|scale| scale.upgrade()) {
        tools_wheel.add(&scale);
    }
    for scale in controls.grading.scales() {
        tools_wheel.add(&scale);
    }
    let filters_wheel = PanelWheel::install(&filters_scroll);
    filters_wheel.add(&controls.filter_amount);
    filters_wheel.add(&controls.auto_strength);
    tools_wheel.add(&controls.light.strength);

    let active_rotation_for_queue = active_rotation.clone();
    // The last finished CPU frame of the edit, so leaving the original does
    // not render it again.
    let edited_frame: Rc<RefCell<Option<EditedFrame>>> = Rc::new(RefCell::new(None));
    let original_syncing = Rc::new(Cell::new(false));
    // Make the button, the label and the layers above the photo follow
    // `original_view`. The layers keep their own visibility (Crop, tools).
    let sync_original: Rc<dyn Fn()> = {
        let original_view = original_view.clone();
        let button = original_button.downgrade();
        let label = original_label.clone();
        let original_pane = original_pane.clone();
        let layers = [overlay_layer.clone(), draw_layer.clone()];
        let placeholder_active = placeholder_active.clone();
        let syncing = original_syncing.clone();
        Rc::new(move || {
            let on = original_view.borrow().is_on();
            if let Some(button) = button.upgrade() {
                syncing.set(true);
                button.set_active(on);
                syncing.set(false);
                // Side by side already shows it.
                button.set_sensitive(!original_pane.is_shown());
            }
            label.set_text(if on { "Original" } else { "Edited" });
            label.set_visible(on || original_pane.is_shown());
            for layer in &layers {
                layer.set_sensitive(!on);
                if !placeholder_active.get() {
                    layer.set_opacity(if on { 0.0 } else { 1.0 });
                }
            }
        })
    };
    let schedule_preview: Rc<dyn Fn()> = {
        let original_view = original_view.clone();
        let edited_frame = edited_frame.clone();
        let session = session.clone();
        let picture = picture.clone();
        let status = status.clone();
        let busy = busy.clone();
        let photo = photo.clone();
        let generation = generation.clone();
        let preview_dimensions = preview_dimensions.clone();
        let picture_scroll = picture_scroll.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let pending_one_to_one_anchor = pending_one_to_one_anchor.clone();
        let crop_overlay = crop_overlay.clone();
        let overlay_layer = overlay_layer.clone();
        let draw_layer = draw_layer.clone();
        let preview_debounce = preview_debounce.clone();
        let preview_worker = preview_worker.clone();
        let gpu_canvas = gpu_canvas.clone();
        let gpu_failed = gpu_failed.clone();
        let sync_gpu_view = sync_gpu_view.clone();
        let first_frame_shown = first_frame_shown.clone();
        let preview_ready = preview_ready.clone();
        let end_placeholder = end_placeholder.clone();
        let placeholder_active = placeholder_active.clone();
        Rc::new(move || {
            // Throttle, not debounce: the old code reset the timer on every
            // slider tick, so a continuous drag skipped every intermediate
            // value and the preview jumped 0 -> 0.5 -> 1.0. If a render is
            // already scheduled, keep it — it reads the live session state
            // when it fires, so it always picks up the newest values, and the
            // preview worker coalesces any jobs that overlap.
            if preview_debounce.borrow().is_some() {
                return;
            }
            let original_view = original_view.clone();
            let edited_frame = edited_frame.clone();
            let session = session.clone();
            let picture = picture.clone();
            let status = status.clone();
            let busy = busy.clone();
            let photo = photo.clone();
            let generation = generation.clone();
            let preview_dimensions = preview_dimensions.clone();
            let picture_scroll = picture_scroll.clone();
            let canvas_zoom = canvas_zoom.clone();
            let native_one_to_one = native_one_to_one.clone();
            let pending_one_to_one_anchor = pending_one_to_one_anchor.clone();
            let crop_overlay = crop_overlay.clone();
            let overlay_layer = overlay_layer.clone();
            let draw_layer = draw_layer.clone();
            let preview_debounce_for_fire = preview_debounce.clone();
            let preview_worker = preview_worker.clone();
            let gpu_canvas = gpu_canvas.clone();
            let gpu_failed = gpu_failed.clone();
            let sync_gpu_view = sync_gpu_view.clone();
            let active_rotation = active_rotation_for_queue.clone();
            let first_frame_shown = first_frame_shown.clone();
            let preview_ready = preview_ready.clone();
            let end_placeholder = end_placeholder.clone();
            let placeholder_active = placeholder_active.clone();
            // The editor's first preview starts at once; only later requests
            // are throttled.
            let request_throttle_ms = if generation.get() == 0 {
                0
            } else {
                PREVIEW_THROTTLE_MS
            };
            let source = glib::timeout_add_local_once(
                Duration::from_millis(request_throttle_ms),
                move || {
                    preview_debounce_for_fire.borrow_mut().take();
                    let current_generation = generation.get().wrapping_add(1);
                    generation.set(current_generation);
                    let recipe = original_view.borrow_mut().shown(&session.borrow().recipe);
                    let shows_original = original_view.borrow().is_on();
                    let gpu_recipe = recipe.clone();
                    let interactive = session.borrow().action_active();
                    // Scene2 RAW: the RAW sliders choose the base. While one
                    // is dragged the base is a draft on a coarse grid (owner
                    // decision, 45.5); the native frame follows on release.
                    let raw = recipe.scene2_settings(photo_is_raw);
                    let draft_step = match (interactive, raw.is_some(), native_one_to_one.get()) {
                        (true, true, true) => 2,
                        (true, true, false) => 4,
                        _ => 1,
                    };
                    let path = photo.path();
                    let gpu_reference = path.clone();
                    let rotation = active_rotation.get();
                    let native = native_one_to_one.get();
                    let gpu_base_requested = gpu_canvas.is_some()
                        && !gpu_failed.get()
                        && gpu_draws_preview(&recipe, native, rotation, interactive);
                    let gpu_draft = gpu_base_requested
                        && !gpu_tone_supported_for_view(&recipe, native, rotation);
                    // Retain the last sharp frame while unsupported CPU effects
                    // render. Never magnify an interactive draft at any zoom.
                    let interactive_draft = false;
                    // The GPU now rotates the RAW decoded texture itself;
                    // decoder and worker must not apply a library quarter-turn.
                    let decode_rotation = if gpu_base_requested { 0 } else { rotation };
                    let render_recipe = if gpu_base_requested {
                        gpu_base_recipe(&recipe)
                    } else {
                        recipe.clone()
                    };
                    let (canvas_width, canvas_height) =
                        preview_target_dimensions(photo.width(), photo.height());
                    let (target_width, target_height) = (canvas_width, canvas_height);
                    let source_full = true;

                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!(
                            "PIC_EDIT preview_request generation={} native={} interactive={} draft={} source_full={} target={}x{} recipe_default={} uri={}",
                            current_generation,
                            native,
                            interactive,
                            interactive_draft,
                            source_full,
                            target_width,
                            target_height,
                            recipe.is_default(),
                            crate::thumbnail::viewer_trace_reference(&path),
                        );
                    }

                    if !interactive {
                        crate::photo_loading::set_active(&busy, true);
                        status.set_visible(false);
                    }

                    let (result_sender, receiver) = std::sync::mpsc::channel();
                    let job = PreviewJob {
                        generation: current_generation,
                        gpu_raw: gpu_base_requested,
                        path,
                        rotation: decode_rotation,
                        target_width,
                        target_height,
                        recipe: render_recipe,
                        raw,
                        draft_step,
                        result_sender,
                    };
                    let sent = preview_worker
                        .borrow()
                        .as_ref()
                        .is_some_and(|worker| worker.send(job).is_ok());
                    if !sent {
                        crate::photo_loading::set_active(&busy, false);
                        status.set_text("Preview worker stopped");
                        status.set_visible(true);
                        return;
                    }
                    let cpu_preview_started = std::time::Instant::now();
                    let cpu_fallback = gpu_canvas.is_some() && !gpu_base_requested;

                    let edited_frame = edited_frame.clone();
                    let photo = photo.clone();
                    let picture = picture.clone();
                    let status = status.clone();
                    let busy = busy.clone();
                    let generation = generation.clone();
                    let preview_dimensions = preview_dimensions.clone();
                    let picture_scroll = picture_scroll.clone();
                    let canvas_zoom = canvas_zoom.clone();
                    let pending_one_to_one_anchor = pending_one_to_one_anchor.clone();
                    let native_one_to_one = native_one_to_one.clone();
                    let crop_overlay = crop_overlay.clone();
                    let overlay_layer = overlay_layer.clone();
                    let draw_layer = draw_layer.clone();
                    let gpu_canvas = gpu_canvas.clone();
                    let sync_gpu_view = sync_gpu_view.clone();
                    let gpu_recipe = gpu_recipe.clone();
                    let gpu_reference = gpu_reference.clone();
                    let gpu_base_requested = gpu_base_requested;
                    let cpu_fallback = cpu_fallback;
                    let cpu_preview_started = cpu_preview_started;
                    let first_frame_shown = first_frame_shown.clone();
                    let preview_ready = preview_ready.clone();
                    let end_placeholder = end_placeholder.clone();
                    let placeholder_active = placeholder_active.clone();
                    // Poll often: a 25 ms period left a finished preview
                    // waiting up to a frame and a half before it showed.
                    glib::timeout_add_local(Duration::from_millis(5), move || {
                        // Taking in a large photo (GPU setup and a big texture
                        // upload) stalls one frame for ~45 ms. While the stand-in
                        // shows, wait until the open fade has finished so the
                        // stall falls on a still frame instead of the fade.
                        if large_photo
                            && placeholder_active.get()
                            && opened_at.elapsed() < OPEN_FADE_HOLD
                        {
                            return glib::ControlFlow::Continue;
                        }
                        match receiver.try_recv() {
                            Ok(result) => {
                                // A result from the previous zoom mode must
                                // never replace the current canvas after the
                                // user changes between Fit and 1:1.
                                if generation.get() != current_generation
                                    || native_one_to_one.get() != native
                                {
                                    return glib::ControlFlow::Break;
                                }
                                if !interactive {
                                    crate::photo_loading::set_active(&busy, false);
                                }
                                match result {
                                    Ok((
                                        result_generation,
                                        width,
                                        height,
                                        pixels,
                                        provenance,
                                        raw_stage_applied,
                                        draft,
                                    )) => {
                                        if result_generation != current_generation {
                                            return glib::ControlFlow::Break;
                                        }
                                        if std::env::var_os("PICASA_TRACE").is_some()
                                            && cpu_fallback
                                        {
                                            eprintln!(
                                                "PIC_EDIT_RENDERER cpu_fallback_wall_ms={:.3} dimensions={}x{}",
                                                cpu_preview_started.elapsed().as_secs_f64() * 1000.0,
                                                width,
                                                height,
                                            );
                                        }
                                        let mut texture = None;
                                        let mut gpu_dimensions = None;
                                        match pixels {
                                            PreviewPixels::Display(pixels) => {
                                                let bytes = glib::Bytes::from_owned(pixels);
                                                texture = Some(gtk::gdk::MemoryTexture::new(
                                                    width as i32,
                                                    height as i32,
                                                    gtk::gdk::MemoryFormat::R8g8b8a8,
                                                    &bytes,
                                                    width as usize * 4,
                                                ));
                                                if let Some(canvas) = gpu_canvas
                                                    .as_ref()
                                                    .filter(|_| gpu_base_requested)
                                                {
                                                    canvas.set_source(
                                                        &gpu_reference,
                                                        rotation,
                                                        &gpu_recipe,
                                                        width as i32,
                                                        height as i32,
                                                        bytes,
                                                    );
                                                }
                                            }
                                            PreviewPixels::Camera(frame, orientation) => {
                                                if let Some(canvas) = &gpu_canvas {
                                                    canvas.set_camera_source(
                                                        &gpu_reference,
                                                        rotation,
                                                        &gpu_recipe,
                                                        frame,
                                                        orientation,
                                                    );
                                                }
                                            }
                                        }
                                        if let Some(gpu_canvas) = &gpu_canvas {
                                            if gpu_base_requested {
                                                gpu_canvas.set_raw_stage(raw_stage_applied, draft);
                                                gpu_dimensions = gpu_canvas
                                                    .set_untransformed_geometry_for_rotation(
                                                        rotation,
                                                        &gpu_recipe,
                                                    );
                                                gpu_canvas.set_recipe(&gpu_recipe);
                                                if std::env::var_os("PICASA_TRACE").is_some() {
                                                    eprintln!(
                                                        "PIC_EDIT_RENDERER renderer=gpu source_ready={}x{}", width, height
                                                    );
                                                }
                                            } else {
                                                gpu_canvas.hide();
                                                if std::env::var_os("PICASA_TRACE").is_some() {
                                                    eprintln!(
                                                        "PIC_EDIT_RENDERER renderer=cpu_fallback reason={}",
                                                        cpu_fallback_reason(&gpu_recipe),
                                                    );
                                                }
                                            }
                                        }
                                        if !shows_original {
                                            *edited_frame.borrow_mut() = texture
                                                .clone()
                                                .filter(|_| !gpu_base_requested && !interactive)
                                                .map(|texture| EditedFrame {
                                                    recipe: gpu_recipe.clone(),
                                                    rotation,
                                                    native,
                                                    dimensions: (width as i32, height as i32),
                                                    texture,
                                                });
                                        }
                                        let old_dimensions = preview_dimensions.get();
                                        // The GL framebuffer still uses the full decoded source;
                                        // GtkPicture and the scroller use the GPU crop/rotation
                                        // output dimensions, not the raw texture dimensions.
                                        let display_dimensions =
                                            gpu_dimensions.unwrap_or((width as i32, height as i32));
                                        preview_dimensions.set(display_dimensions);
                                        sync_gpu_view();
                                        if std::env::var_os("PICASA_TRACE").is_some() {
                                            eprintln!(
                                                "PIC_EDIT preview_display generation={} adjustment_buffer={}x{} displayed={}x{} native={} source_full={} uri={}",
                                                current_generation,
                                                width,
                                                height,
                                                display_dimensions.0,
                                                display_dimensions.1,
                                                native,
                                                source_full,
                                                crate::thumbnail::viewer_trace_reference(&photo.path()),
                                            );
                                        }
                                        // Under a stand-in the unadjusted GPU base is never
                                        // seen; skip its (large) texture upload. During a
                                        // drag the last exact frame stays instead.
                                        if let Some(texture) = texture.filter(|_| {
                                            !(gpu_base_requested
                                                && (gpu_draft || placeholder_active.get()))
                                        }) {
                                            picture.set_paintable(Some(&texture));
                                            // Keep the CPU preview visible until the first
                                            // verified GPU frame has actually been presented.
                                            picture.set_opacity(1.0);
                                        }
                                        // The CPU preview is the final image; a GPU base waits
                                        // for its first presented frame instead.
                                        if !gpu_base_requested {
                                            end_placeholder(true);
                                        }
                                        if native {
                                            let anchor =
                                                pending_one_to_one_anchor.borrow_mut().take();
                                            // Reapplying native sizing and the
                                            // center fallback after EVERY tone
                                            // edit recentered a panned photo.
                                            // Only move it for initial 1:1 or
                                            // a real crop/geometry size change.
                                            if native_preview_needs_reanchor(
                                                old_dimensions,
                                                display_dimensions,
                                                anchor.is_some(),
                                            ) {
                                                apply_native_preview_layout(
                                                    &picture,
                                                    &picture_scroll,
                                                    display_dimensions,
                                                    anchor,
                                                    native_one_to_one.clone(),
                                                );
                                            }
                                        } else {
                                            apply_canvas_zoom(
                                                &picture,
                                                &picture_scroll,
                                                display_dimensions,
                                                canvas_zoom.get(),
                                            );
                                        }
                                        // Only problems are reported here; a RAW
                                        // edited from its camera JPEG is one
                                        // (candidate 44). Any other frame clears it.
                                        match provenance
                                            .notice(crate::thumbnail::NoticeSurface::Editor)
                                        {
                                            Some(notice) => {
                                                status.set_text(&notice);
                                                status.set_visible(true);
                                            }
                                            None => status.set_visible(false),
                                        }
                                        crop_overlay.queue_draw();
                                        overlay_layer.queue_draw();
                                        draw_layer.queue_draw();
                                        preview_ready.set(true);
                                        if !gpu_base_requested {
                                            first_frame_shown.set(true);
                                        }
                                    }
                                    Err(error) => {
                                        status.set_text(&format!("Preview failed: {error}"));
                                        status.set_visible(true);
                                        end_placeholder(false);
                                        preview_ready.set(true);
                                        first_frame_shown.set(true);
                                    }
                                }
                                glib::ControlFlow::Break
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => {
                                glib::ControlFlow::Continue
                            }
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                // A disconnected per-request receiver normally means
                                // the worker coalesced this stale request into a newer
                                // one. Only change UI state if it was still current.
                                if generation.get() == current_generation {
                                    crate::photo_loading::set_active(&busy, false);
                                    status.set_text("Preview worker stopped");
                                    status.set_visible(true);
                                    // No preview will come: end the opening
                                    // as a failed preview does, so the
                                    // stand-in cannot hide the layers.
                                    end_placeholder(false);
                                    preview_ready.set(true);
                                    first_frame_shown.set(true);
                                }
                                glib::ControlFlow::Break
                            }
                        }
                    });
                },
            );
            preview_debounce.replace(Some(source));
        })
    };

    // Set once the graph exists; the graph's own edits queue a preview too.
    let refresh_curve_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let queue_preview: Rc<dyn Fn()> = {
        let refresh_curve_slot = refresh_curve_slot.clone();
        let proxy_for_preview = proxy.clone();
        let schedule_preview = schedule_preview.clone();
        let session = session.clone();
        let photo = photo.clone();
        let active_rotation = active_rotation.clone();
        let gpu_canvas = gpu_canvas.clone();
        let gpu_failed = gpu_failed.clone();
        let sync_gpu_view = sync_gpu_view.clone();
        let picture = picture.clone();
        let picture_scroll = picture_scroll.clone();
        let preview_dimensions = preview_dimensions.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let pending_one_to_one_anchor = pending_one_to_one_anchor.clone();
        let preview_debounce = preview_debounce.clone();
        let generation = generation.clone();
        let busy = busy.clone();
        let draw_layer = draw_layer.clone();
        let overlay_layer = overlay_layer.clone();
        let original_view = original_view.clone();
        let sync_original = sync_original.clone();
        let original_pane = original_pane.clone();
        let edited_frame = edited_frame.clone();
        let original_drawn = Cell::new(false);
        Rc::new(move || {
            proxy_for_preview.refresh();
            let refresh_curve = refresh_curve_slot.borrow().clone();
            if let Some(refresh_curve) = refresh_curve {
                refresh_curve();
            }
            // An edit that changed since ends the original.
            let recipe = original_view.borrow_mut().shown(&session.borrow().recipe);
            let shows_original = original_view.borrow().is_on();
            let left_original = original_drawn.replace(shows_original) && !shows_original;
            sync_original();
            original_pane.update(&session.borrow().recipe, active_rotation.get());
            // A new frame of the canvas replaces a render still under way.
            let cancel_render = || {
                if let Some(source) = preview_debounce.borrow_mut().take() {
                    source.remove();
                }
                generation.set(generation.get().wrapping_add(1));
                crate::photo_loading::set_active(&busy, false);
            };
            let lay_out = |display_dimensions: (i32, i32)| {
                let old_dimensions = preview_dimensions.replace(display_dimensions);
                if native_one_to_one.get() {
                    let anchor = pending_one_to_one_anchor.borrow_mut().take();
                    if native_preview_needs_reanchor(
                        old_dimensions,
                        display_dimensions,
                        anchor.is_some(),
                    ) {
                        apply_native_preview_layout(
                            &picture,
                            &picture_scroll,
                            display_dimensions,
                            anchor,
                            native_one_to_one.clone(),
                        );
                    }
                } else if old_dimensions != display_dimensions {
                    apply_canvas_zoom(
                        &picture,
                        &picture_scroll,
                        display_dimensions,
                        canvas_zoom.get(),
                    );
                }
            };
            if let Some(gpu_canvas) = &gpu_canvas {
                // Cleaning a RAW takes too long to follow the pointer: a drag
                // keeps the frame on screen, its end queues the cleaned one.
                let mut recipe = recipe.clone();
                if session.borrow().action_active() {
                    recipe.raw_noise = gpu_canvas.raw_noise().unwrap_or(recipe.raw_noise);
                }
                if !gpu_failed.get()
                    && gpu_draws_preview(
                        &recipe,
                        native_one_to_one.get(),
                        active_rotation.get(),
                        session.borrow().action_active(),
                    )
                {
                    if gpu_canvas.has_source_for(&photo.path(), active_rotation.get(), &recipe) {
                        cancel_render();
                        if !shows_original {
                            edited_frame.borrow_mut().take();
                        }
                        lay_out(
                            gpu_canvas
                                .set_untransformed_geometry_for_rotation(
                                    active_rotation.get(),
                                    &recipe,
                                )
                                .unwrap_or(preview_dimensions.get()),
                        );
                        // A new source still waits for its first frame.
                        if gpu_canvas.has_presented_frame() {
                            picture.set_opacity(0.0);
                        }
                        gpu_canvas.set_recipe(&recipe);
                        sync_gpu_view();
                        draw_layer.queue_draw();
                        return;
                    }
                }
                // Keep the last sharp GPU frame until CPU fallback is ready.
            }
            let kept = edited_frame.borrow().as_ref().and_then(|frame| {
                (left_original
                    && frame.recipe == recipe
                    && frame.rotation == active_rotation.get()
                    && frame.native == native_one_to_one.get())
                .then(|| (frame.texture.clone(), frame.dimensions))
            });
            if let Some((texture, dimensions)) = kept {
                cancel_render();
                if let Some(gpu_canvas) = &gpu_canvas {
                    gpu_canvas.hide();
                }
                picture.set_paintable(Some(&texture));
                picture.set_opacity(1.0);
                lay_out(dimensions);
                overlay_layer.queue_draw();
                draw_layer.queue_draw();
                return;
            }
            schedule_preview();
        })
    };
    if let Some(gpu_canvas) = &gpu_canvas {
        let picture = picture.clone();
        let first_frame_shown = first_frame_shown.clone();
        let end_placeholder = end_placeholder.clone();
        gpu_canvas.set_frame_presented_handler(move || {
            picture.set_opacity(0.0);
            first_frame_shown.set(true);
            end_placeholder(true);
        });
        let gpu_failed = gpu_failed.clone();
        let schedule_preview = schedule_preview.clone();
        gpu_canvas.set_failure_handler(move || {
            gpu_failed.set(true);
            let schedule_preview = schedule_preview.clone();
            glib::idle_add_local_once(move || schedule_preview());
        });
    }

    connect_original_button(
        &action_tabs,
        &original_button,
        original_syncing,
        original_view.clone(),
        session.clone(),
        {
            let preview_ready = preview_ready.clone();
            let placeholder_active = placeholder_active.clone();
            move || preview_ready.get() && !placeholder_active.get()
        },
        sync_original.clone(),
        queue_preview.clone(),
    );
    // Side by side. Crop needs the whole canvas, so the pane steps aside
    // while its tab is open and comes back after.
    let sync_beside: Rc<dyn Fn()> = {
        let beside_button = beside_button.downgrade();
        let crop_toggle = crop_toggle.downgrade();
        let original_pane = original_pane.clone();
        let session = session.clone();
        let active_rotation = active_rotation.clone();
        let original_view = original_view.clone();
        let queue_preview = queue_preview.clone();
        Rc::new(move || {
            let (Some(beside), Some(crop)) = (beside_button.upgrade(), crop_toggle.upgrade())
            else {
                return;
            };
            beside.set_sensitive(!crop.is_active());
            original_pane.show(
                beside.is_active() && !crop.is_active(),
                &session.borrow().recipe,
                active_rotation.get(),
            );
            // The canvas beside the original is the edit.
            if original_pane.is_shown() && original_view.borrow().is_on() {
                original_view
                    .borrow_mut()
                    .set(false, &session.borrow().recipe);
                queue_preview();
            }
            sync_original();
        })
    };
    beside_button.connect_toggled({
        let sync_beside = sync_beside.clone();
        move |_| sync_beside()
    });
    // Another tool works on the edit: show it.
    for tab in [
        &tools_toggle,
        &filters_toggle,
        &crop_toggle,
        &overlays_toggle,
        &text_toggle,
        &draw_toggle,
    ] {
        let original_view = original_view.clone();
        let session = session.clone();
        let queue_preview = queue_preview.clone();
        tab.connect_toggled(move |tab| {
            if tab.is_active() && original_view.borrow().is_on() {
                original_view
                    .borrow_mut()
                    .set(false, &session.borrow().recipe);
                queue_preview();
            }
        });
    }

    let update_history_buttons: Rc<dyn Fn()> = {
        let update_history = history_button_updater(session.clone(), undo.clone(), redo.clone());
        // Every edit, Undo and Redo passes here: the RAW processing offer
        // follows the recipe.
        let session = session.clone();
        let row = use_current_raw_row.clone();
        let auto_button = raw_auto.downgrade();
        let stop = raw_auto_stop.clone();
        let analyzing = analyzing.clone();
        let is_raw =
            crate::image_format::uses(&photo.path(), crate::image_format::DecoderKind::Raw);
        let (follow_tabs, follow_auto) = (tools_tabs.follower(), controls.light.follower());
        let follow_colour = colour.follower();
        let resets: Vec<_> = resets.iter().map(SectionReset::follower).collect();
        let presets = presets.clone();
        Rc::new(move || {
            update_history();
            presets.follow();
            look_tiles.draw();
            {
                let session = session.borrow();
                resets.iter().for_each(|follow| follow(&session.recipe));
                follow_tabs(&session.recipe);
                follow_colour(&session.recipe);
                follow_auto(&session.recipe);
            }
            if let Some(button) = auto_button.upgrade() {
                let unedited = session.borrow().recipe.is_default();
                if analyzing.get() && !unedited {
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                button.set_sensitive(!analyzing.get() && unedited);
            }
            row.set_visible(
                session
                    .borrow()
                    .recipe
                    .offers_current_raw_processing(is_raw),
            );
        })
    };
    update_history_buttons();

    {
        let rotation = active_rotation.clone();
        let source_size = (photo.width().max(1) as u32, photo.height().max(1) as u32);
        connect_scale(
            &controls.straighten,
            session.clone(),
            syncing.clone(),
            queue_preview.clone(),
            update_history_buttons.clone(),
            0.0,
            move |recipe, value| {
                let mut size = source_size;
                if matches!(rotation.get().rem_euclid(360), 90 | 270) {
                    size = (size.1, size.0);
                }
                super::render::remap_drawings_for_straighten(
                    &mut recipe.drawings,
                    size,
                    recipe.crop,
                    recipe.straighten,
                    value,
                );
                recipe.straighten = value;
            },
        );
    }
    for (adjustment, scale) in &controls.adjustments {
        connect_scale(
            scale,
            session.clone(),
            syncing.clone(),
            queue_preview.clone(),
            update_history_buttons.clone(),
            0.0,
            adjustment.set,
        );
    }
    controls.mixer.connect(
        &session,
        &syncing,
        &queue_preview,
        &update_history_buttons,
        &canvas_pick,
        &proxy,
    );
    controls
        .grading
        .connect(&session, &syncing, &queue_preview, &update_history_buttons);

    connect_scale(
        &controls.filter_amount,
        session.clone(),
        syncing.clone(),
        queue_preview.clone(),
        update_history_buttons.clone(),
        100.0,
        |recipe, percentage| recipe.filter_amount = (percentage / 100.0).clamp(0.0, 1.0),
    );
    // The strength is in Filters and in Tools: each moves the other.
    let strengths = [&controls.auto_strength, &controls.light.strength];
    for (scale, other) in [(strengths[0], strengths[1]), (strengths[1], strengths[0])] {
        connect_scale(
            scale,
            session.clone(),
            syncing.clone(),
            queue_preview.clone(),
            update_history_buttons.clone(),
            100.0,
            |recipe, percentage| {
                if let Some(area) = recipe.area_tone.as_mut() {
                    area.strength = (percentage / 100.0).clamp(0.0, 1.0);
                }
            },
        );
        let (other, syncing) = (other.downgrade(), syncing.clone());
        scale.connect_value_changed(move |scale| {
            if let Some(other) = other.upgrade().filter(|_| !syncing.get()) {
                syncing.set(true);
                other.set_value(scale.value());
                syncing.set(false);
            }
        });
    }

    connect_toggle(
        &controls.auto_contrast,
        &controls.filter_amount,
        session.clone(),
        syncing.clone(),
        queue_preview.clone(),
        update_history_buttons.clone(),
        |r, v| r.auto_contrast = v,
    );
    connect_toggle(
        &controls.auto_color,
        &controls.filter_amount,
        session.clone(),
        syncing.clone(),
        queue_preview.clone(),
        update_history_buttons.clone(),
        |r, v| r.auto_color = v,
    );
    connect_toggle(
        &controls.auto_brightness,
        &controls.filter_amount,
        session.clone(),
        syncing.clone(),
        queue_preview.clone(),
        update_history_buttons.clone(),
        |r, v| r.auto_brightness = v,
    );
    connect_toggle(
        &controls.auto_enhance,
        &controls.filter_amount,
        session.clone(),
        syncing.clone(),
        queue_preview.clone(),
        update_history_buttons.clone(),
        |r, v| {
            r.auto_enhance = v;
            r.legacy_auto_enhance = false;
        },
    );
    for (look, button) in &controls.looks {
        let look = *look;
        let session = session.clone();
        let syncing = syncing.clone();
        let queue_preview = queue_preview.clone();
        let update_history_buttons = update_history_buttons.clone();
        let controls = Rc::downgrade(&controls);
        button.connect_toggled(move |button| {
            let Some(controls) = controls.upgrade().filter(|_| !syncing.get()) else {
                return;
            };
            // A click on the look the photo has takes it off.
            let chosen = if button.is_active() {
                look
            } else {
                Look::Original
            };
            session.borrow_mut().mutate(|recipe| chosen.put_on(recipe));
            // Only these controls: a drawing stays selected.
            syncing.set(true);
            controls.sync(&session.borrow().recipe);
            syncing.set(false);
            update_history_buttons();
            queue_preview();
        });
    }

    {
        let panel_stack = panel_stack.clone();
        tools_toggle.connect_toggled(move |button| {
            if button.is_active() {
                panel_stack.set_visible_child_name("tools");
            }
        });
    }
    {
        let panel_stack = panel_stack.clone();
        filters_toggle.connect_toggled(move |button| {
            if button.is_active() {
                panel_stack.set_visible_child_name("filters");
            }
        });
    }
    {
        let panel_stack = panel_stack.clone();
        crop_toggle.connect_toggled(move |button| {
            if button.is_active() {
                panel_stack.set_visible_child_name("crop");
            }
        });
    }
    {
        let panel_stack = panel_stack.clone();
        overlays_toggle.connect_toggled(move |button| {
            if button.is_active() {
                panel_stack.set_visible_child_name("overlays");
            }
        });
    }
    {
        let panel_stack = panel_stack.clone();
        text_toggle.connect_toggled(move |button| {
            if button.is_active() {
                panel_stack.set_visible_child_name("text");
            }
        });
    }
    {
        // Draw keeps the panel width like every other tab.
        let panel_stack = panel_stack.clone();
        draw_toggle.connect_toggled(move |button| {
            if button.is_active() {
                panel_stack.set_visible_child_name("draw");
            }
        });
    }

    let sync_controls: Rc<dyn Fn()> = {
        let controls = controls.clone();
        let session = session.clone();
        let syncing = syncing.clone();
        let draw_layer = draw_layer.clone();
        let sync_overlays_slot = sync_overlays_slot.clone();
        let sync_text_slot = sync_text_slot.clone();
        let forget_drawing_selection_slot = forget_drawing_selection_slot.clone();
        let refresh_missing_overlay_warning = refresh_missing_overlay_warning.clone();
        Rc::new(move || {
            syncing.set(true);
            controls.sync(&session.borrow().recipe);
            syncing.set(false);
            if let Some(sync_overlays) = sync_overlays_slot.borrow().as_ref() {
                sync_overlays();
            }
            if let Some(sync_text) = sync_text_slot.borrow().as_ref() {
                sync_text();
            }
            if let Some(forget) = forget_drawing_selection_slot.borrow().as_ref() {
                forget();
            }
            refresh_missing_overlay_warning();
            draw_layer.queue_draw();
        })
    };

    {
        let sync_controls = sync_controls.clone();
        let queue_preview = queue_preview.clone();
        let update_history_buttons = update_history_buttons.clone();
        presets.edited.replace(Some(Rc::new(move || {
            sync_controls();
            update_history_buttons();
            queue_preview();
        })));
    }
    {
        let session = session.clone();
        let sync_controls = sync_controls.clone();
        let queue_preview = queue_preview.clone();
        let update_history_buttons = update_history_buttons.clone();
        use_current_raw.connect_clicked(move |_| {
            session.borrow_mut().use_current_raw_processing();
            sync_controls();
            update_history_buttons();
            queue_preview();
        });
    }

    {
        let session = session.clone();
        let sync = sync_controls.clone();
        let refresh = update_history_buttons.clone();
        let preview = queue_preview.clone();
        let photo = photo.clone();
        let status = status.clone();
        let stop = raw_auto_stop.clone();
        raw_auto.connect_clicked(move |button| {
            use std::sync::atomic::Ordering;
            if analyzing.get()
                || !session.borrow().recipe.is_default()
                || session.borrow().action_active()
            {
                return;
            }
            stop.store(false, Ordering::Relaxed);
            analyzing.set(true);
            button.set_label("Analysing RAW…");
            button.set_sensitive(false);
            let button = button.downgrade();
            let session = session.clone();
            let sync = sync.clone();
            let refresh = refresh.clone();
            let preview = preview.clone();
            let photo = photo.clone();
            let status = status.clone();
            let analyzing = analyzing.clone();
            let stop = stop.clone();
            let path = photo.path();
            let saved = photo.edit_recipe();
            let source_version = |p: &crate::photo_object::PhotoObject| {
                (p.id(), p.added_at(), p.mtime(), p.size_bytes())
            };
            let version = source_version(&photo);
            glib::spawn_future_local(async move {
                use crate::develop::raw_auto::{analyze, Outcome};
                let result = analyze(path.clone(), stop.clone()).await;
                let Some(button) = button.upgrade() else {
                    return;
                };
                analyzing.set(false);
                button.set_label("RAW Auto");
                refresh();
                // A redraw or zoom can advance the preview generation without
                // changing the edit. Only an edit or closed session cancels us.
                if stop.load(Ordering::Relaxed)
                    || photo.path() != path
                    || source_version(&photo) != version
                    || photo.edit_recipe() != saved
                    || !session.borrow().recipe.is_default()
                    || session.borrow().action_active()
                {
                    return;
                }
                let message = match result {
                    Ok(Outcome::Ready(recipe)) => {
                        session.borrow_mut().replace(*recipe);
                        sync();
                        refresh();
                        preview();
                        return;
                    }
                    Ok(Outcome::Skip(reason)) => reason.to_string(),
                    Err(error) => format!("RAW Auto failed: {error}"),
                };
                status.set_text(&message);
                status.set_visible(true);
            });
        });
    }

    let refresh_curve = curve_panel(
        &controls.light.curve_head,
        &controls.light.curve_body,
        CurvePanelHooks {
            session: session.clone(),
            proxy: proxy.clone(),
            changed: {
                let update_history_buttons = update_history_buttons.clone();
                let queue_preview = queue_preview.clone();
                Rc::new(move || {
                    update_history_buttons();
                    queue_preview();
                })
            },
            settled: {
                let session = session.clone();
                let update_history_buttons = update_history_buttons.clone();
                let queue_preview = queue_preview.clone();
                Rc::new(move || {
                    update_history_buttons();
                    if drag_shows_drafts(&session.borrow()) {
                        queue_preview();
                    }
                })
            },
        },
    );
    refresh_curve_slot.replace(Some(refresh_curve));

    {
        let session = session.clone();
        let sync_controls = sync_controls.clone();
        let queue_preview = queue_preview.clone();
        let update_history_buttons = update_history_buttons.clone();
        connect_white_balance(&colour.white_balance, &canvas_pick, &proxy, move |warmth, tint| {
            session.borrow_mut().mutate(|recipe| {
                recipe.temperature = warmth;
                recipe.tint = tint;
            });
            sync_controls();
            update_history_buttons();
            queue_preview();
        });
    }

    {
        let sync_controls = sync_controls.clone();
        let queue_preview = queue_preview.clone();
        let update_history_buttons = update_history_buttons.clone();
        let edited: Rc<dyn Fn()> = Rc::new(move || {
            sync_controls();
            update_history_buttons();
            queue_preview();
        });
        for reset in &resets {
            reset.connect(&session, &edited);
        }
        // One Undo step for the open tab.
        let (session, current) = (session.clone(), tools_tabs.current.clone());
        tools_tabs.reset_tab.connect_clicked(move |_| {
            session.borrow_mut().mutate(|recipe| current.get().clear(recipe));
            edited();
        });
    }

    // Reset adjustments: one undo step that returns every Tools slider and
    // the curves to neutral, leaving filters, crop and layers untouched.
    {
        let session = session.clone();
        let sync_controls = sync_controls.clone();
        let queue_preview = queue_preview.clone();
        let update_history_buttons = update_history_buttons.clone();
        tools_tabs.reset_all.connect_clicked(move |_| {
            session.borrow_mut().mutate(|r| {
                r.clear(&[Part::Light, Part::Tools, Part::AreaTone]);
            });
            sync_controls();
            update_history_buttons();
            queue_preview();
        });
    }

    connect_history_actions(
        &undo,
        &redo,
        session.clone(),
        sync_controls.clone(),
        queue_preview.clone(),
        update_history_buttons.clone(),
    );
    {
        let session = session.clone();
        let sync_controls = sync_controls.clone();
        let queue_preview = queue_preview.clone();
        let update_history_buttons = update_history_buttons.clone();
        let crop_overlay = crop_overlay.clone();
        let pending_crop = pending_crop.clone();
        let crop_aspect_preset = crop_aspect_preset.clone();
        let crop_portrait = crop_portrait.clone();
        let crop_aspect_ratio = crop_aspect_ratio.clone();
        let first_aspect = first_aspect.clone();
        let landscape = landscape.clone();
        let tools_toggle = tools_toggle.clone();
        let picture = picture.clone();
        let picture_scroll = picture_scroll.clone();
        let preview_dimensions = preview_dimensions.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let one_to_one_sync = one_to_one_sync.clone();
        let selected_overlay = selected_overlay.clone();
        let selected_text = selected_text.clone();
        reset.connect_clicked(move |_| {
            session.borrow_mut().reset();
            selected_overlay.set(None);
            selected_text.set(None);
            sync_controls();
            update_history_buttons();
            pending_crop.replace(CropRect::default());
            crop_aspect_preset.set(CropAspectPreset::Free);
            crop_portrait.set(false);
            crop_aspect_ratio.set(None);
            first_aspect.set_active(true);
            landscape.set_active(true);
            crop_overlay.set_visible(false);
            tools_toggle.set_active(true);

            // Reset is a full editor reset: edits plus canvas presentation.
            // Return to Fit and clear any native 1:1 / panned viewport state.
            let was_one_to_one = native_one_to_one.replace(false);
            if was_one_to_one {
                if let Some(handler) = one_to_one_sync.borrow().as_ref() {
                    handler(false);
                }
            }
            canvas_zoom.set(0.0);
            apply_canvas_zoom(&picture, &picture_scroll, preview_dimensions.get(), 0.0);
            let hadj = picture_scroll.hadjustment();
            let vadj = picture_scroll.vadjustment();
            hadj.set_value(hadj.lower());
            vadj.set_value(vadj.lower());

            queue_preview();
        });
    }

    let fit_action: Rc<dyn Fn()> = {
        let picture = picture.clone();
        let picture_scroll = picture_scroll.clone();
        let draw_layer = draw_layer.clone();
        let preview_dimensions = preview_dimensions.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let one_to_one_sync = one_to_one_sync.clone();
        let zoom_sync = zoom_sync.clone();
        Rc::new(move || {
            let was_one_to_one = native_one_to_one.replace(false);
            if was_one_to_one {
                if let Some(handler) = one_to_one_sync.borrow().as_ref() {
                    handler(false);
                }
            }
            let dimensions = preview_dimensions.get();
            canvas_zoom.set(0.0);
            apply_canvas_zoom(&picture, &picture_scroll, dimensions, 0.0);
            draw_layer.queue_draw();
            if let Some(handler) = zoom_sync.borrow().as_ref() {
                handler(0.0, fit_zoom_for_canvas(&picture_scroll, dimensions));
            }
        })
    };
    // Canvas zoom is stored as a multiplier relative to Fit, not as an
    // absolute source-pixel scale. 0.0 means exactly Fit. +/- move in
    // proportional steps from what is on screen, 1:1 included.
    let zoom_out_action: Rc<dyn Fn()> = {
        let picture = picture.clone();
        let picture_scroll = picture_scroll.clone();
        let draw_layer = draw_layer.clone();
        let preview_dimensions = preview_dimensions.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let one_to_one_sync = one_to_one_sync.clone();
        let zoom_sync = zoom_sync.clone();
        Rc::new(move || {
            let was_one_to_one = native_one_to_one.replace(false);
            if was_one_to_one {
                if let Some(handler) = one_to_one_sync.borrow().as_ref() {
                    handler(false);
                }
            }
            let dimensions = preview_dimensions.get();
            let fit = fit_zoom_for_canvas(&picture_scroll, dimensions);
            let current = current_zoom(was_one_to_one, canvas_zoom.get(), fit);
            let next_multiplier = stepped_zoom(current, false, fit);
            canvas_zoom.set(next_multiplier);
            apply_canvas_zoom(&picture, &picture_scroll, dimensions, next_multiplier);
            draw_layer.queue_draw();
            if let Some(handler) = zoom_sync.borrow().as_ref() {
                handler(fit * next_multiplier, fit);
            }
        })
    };
    let zoom_in_action: Rc<dyn Fn()> = {
        let picture = picture.clone();
        let picture_scroll = picture_scroll.clone();
        let draw_layer = draw_layer.clone();
        let preview_dimensions = preview_dimensions.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let one_to_one_sync = one_to_one_sync.clone();
        let zoom_sync = zoom_sync.clone();
        Rc::new(move || {
            let was_one_to_one = native_one_to_one.replace(false);
            if was_one_to_one {
                if let Some(handler) = one_to_one_sync.borrow().as_ref() {
                    handler(false);
                }
            }
            let dimensions = preview_dimensions.get();
            let fit = fit_zoom_for_canvas(&picture_scroll, dimensions);
            let current = current_zoom(was_one_to_one, canvas_zoom.get(), fit);
            let next_multiplier = stepped_zoom(current, true, fit);
            canvas_zoom.set(next_multiplier);
            apply_canvas_zoom(&picture, &picture_scroll, dimensions, next_multiplier);
            draw_layer.queue_draw();
            if let Some(handler) = zoom_sync.borrow().as_ref() {
                handler(fit * next_multiplier, fit);
            }
        })
    };
    let set_manual_zoom_action: Rc<dyn Fn(f64)> = {
        let picture = picture.clone();
        let picture_scroll = picture_scroll.clone();
        let draw_layer = draw_layer.clone();
        let preview_dimensions = preview_dimensions.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let one_to_one_sync = one_to_one_sync.clone();
        let zoom_sync = zoom_sync.clone();
        Rc::new(move |native_scale| {
            let was_one_to_one = native_one_to_one.replace(false);
            if was_one_to_one {
                if let Some(handler) = one_to_one_sync.borrow().as_ref() {
                    handler(false);
                }
            }

            let dimensions = preview_dimensions.get();
            let fit = fit_zoom_for_canvas(&picture_scroll, dimensions);
            if native_scale <= 0.0 || native_scale <= fit * 1.001 {
                canvas_zoom.set(0.0);
                apply_canvas_zoom(&picture, &picture_scroll, dimensions, 0.0);
                draw_layer.queue_draw();
                if let Some(handler) = zoom_sync.borrow().as_ref() {
                    handler(0.0, fit);
                }
                return;
            }

            let native_scale = native_scale.clamp(fit, 2.0);
            let multiplier = (native_scale / fit.max(f64::EPSILON)).clamp(0.25, 8.0);
            canvas_zoom.set(multiplier);
            apply_canvas_zoom(&picture, &picture_scroll, dimensions, multiplier);
            draw_layer.queue_draw();
            if let Some(handler) = zoom_sync.borrow().as_ref() {
                handler(native_scale, fit);
            }
        })
    };
    let current_fit_scale_action: Rc<dyn Fn() -> f64> = {
        let picture_scroll = picture_scroll.clone();
        let preview_dimensions = preview_dimensions.clone();
        Rc::new(move || fit_zoom_for_canvas(&picture_scroll, preview_dimensions.get()))
    };
    let current_manual_zoom_scale_action: Rc<dyn Fn() -> f64> = {
        let picture_scroll = picture_scroll.clone();
        let preview_dimensions = preview_dimensions.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        Rc::new(move || {
            if native_one_to_one.get() {
                1.0
            } else if canvas_zoom.get() <= 0.0 {
                0.0
            } else {
                fit_zoom_for_canvas(&picture_scroll, preview_dimensions.get()) * canvas_zoom.get()
            }
        })
    };

    // Track the pointer in viewport-local coordinates so Ctrl+wheel can keep
    // the image point under the cursor fixed while the picture is resized.
    let canvas_pointer = Rc::new(Cell::new((f64::NAN, f64::NAN)));
    let canvas_motion = gtk::EventControllerMotion::new();
    {
        let canvas_pointer = canvas_pointer.clone();
        canvas_motion.connect_motion(move |_, x, y| canvas_pointer.set((x, y)));
    }
    {
        let canvas_pointer = canvas_pointer.clone();
        canvas_motion.connect_leave(move |_| canvas_pointer.set((f64::NAN, f64::NAN)));
    }
    // On the whole canvas, not the photo alone: the Draw, Text and Overlays
    // layers lie on top of the photo and take its pointer events.
    preview_area.add_controller(canvas_motion);
    // The original pane is as large as the canvas and shows the same place,
    // so a point on it means the same there.
    let pane_motion = gtk::EventControllerMotion::new();
    pane_motion.connect_motion({
        let canvas_pointer = canvas_pointer.clone();
        move |_, x, y| canvas_pointer.set((x, y))
    });
    pane_motion.connect_leave({
        let canvas_pointer = canvas_pointer.clone();
        move |_| canvas_pointer.set((f64::NAN, f64::NAN))
    });
    original_pane.root().add_controller(pane_motion);

    // Ctrl + mouse wheel uses the same incremental zoom actions as the toolbar,
    // then restores the scroll position around the pointer after GTK has laid
    // out the resized GtkPicture. Ordinary wheel input remains native scrolling.
    for canvas in [&preview_area, original_pane.root()] {
        let canvas_zoom_scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
        );
        canvas_zoom_scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (axis_h, axis_v) = (axis_h.clone(), axis_v.clone());
        let zoom_in_action = zoom_in_action.clone();
        let zoom_out_action = zoom_out_action.clone();
        let picture_scroll = picture_scroll.clone();
        let preview_dimensions = preview_dimensions.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let canvas_pointer = canvas_pointer.clone();
        let picture = picture.clone();
        let crop_overlay = crop_overlay.clone();
        canvas_zoom_scroll.connect_scroll(move |controller, _, dy| {
            if !controller
                .current_event_state()
                .contains(gtk::gdk::ModifierType::CONTROL_MASK)
                || dy == 0.0
                || crop_overlay.is_visible()
            {
                return glib::Propagation::Proceed;
            }

            let (pointer_x, pointer_y) = canvas_pointer.get();
            let pointer_valid = pointer_x.is_finite() && pointer_y.is_finite();
            let dimensions = preview_dimensions.get();
            let old_native = native_one_to_one.get();
            let old_multiplier = if canvas_zoom.get() <= 0.0 {
                1.0
            } else {
                canvas_zoom.get()
            };
            let (old_width, old_height) = if old_native {
                let (width, height) = native_canvas_size(&picture_scroll, dimensions);
                (width as f64, height as f64)
            } else {
                canvas_size_for_zoom(&picture_scroll, dimensions, old_multiplier)
            };
            // An earlier wheel step may still wait for its layout.
            let old_h_value = axis_h.settle(picture.width_request());
            let old_v_value = axis_v.settle(picture.height_request());
            let viewport_width = picture_scroll.width().max(1) as f64;
            let viewport_height = picture_scroll.height().max(1) as f64;

            if dy < 0.0 {
                zoom_in_action();
            } else {
                zoom_out_action();
            }

            if pointer_valid {
                let new_multiplier = if canvas_zoom.get() <= 0.0 {
                    1.0
                } else {
                    canvas_zoom.get()
                };
                let (new_width, new_height) =
                    canvas_size_for_zoom(&picture_scroll, dimensions, new_multiplier);
                let target_h = anchored_scroll_target(
                    old_h_value,
                    pointer_x,
                    viewport_width,
                    old_width,
                    new_width,
                );
                let target_v = anchored_scroll_target(
                    old_v_value,
                    pointer_y,
                    viewport_height,
                    old_height,
                    new_height,
                );
                axis_h.pending.set(Some((new_width, target_h)));
                axis_v.pending.set(Some((new_height, target_v)));
            }

            glib::Propagation::Stop
        });
        canvas.add_controller(canvas_zoom_scroll);
    }

    let one_to_one_action: Rc<dyn Fn(bool)> = {
        let native_one_to_one = native_one_to_one.clone();
        let pending_one_to_one_anchor = pending_one_to_one_anchor.clone();
        let canvas_zoom = canvas_zoom.clone();
        let canvas_pointer = canvas_pointer.clone();
        let preview_dimensions = preview_dimensions.clone();
        let picture_scroll = picture_scroll.clone();
        let queue_preview = queue_preview.clone();
        let fit_action = fit_action.clone();
        let zoom_sync = zoom_sync.clone();
        Rc::new(move |enabled| {
            if std::env::var_os("PICASA_TRACE").is_some() {
                let hadj = picture_scroll.hadjustment();
                let vadj = picture_scroll.vadjustment();
                let (pointer_x, pointer_y) = canvas_pointer.get();
                eprintln!(
                    "PIC_EDIT_1TO1 request enabled={} previous={} dims={:?} canvas_zoom={:.4} viewport={}x{} pointer={:.1},{:.1} h={:.1}/{:.1}/{:.1} v={:.1}/{:.1}/{:.1}",
                    enabled,
                    native_one_to_one.get(),
                    preview_dimensions.get(),
                    canvas_zoom.get(),
                    picture_scroll.width(),
                    picture_scroll.height(),
                    pointer_x,
                    pointer_y,
                    hadj.value(),
                    hadj.upper(),
                    hadj.page_size(),
                    vadj.value(),
                    vadj.upper(),
                    vadj.page_size(),
                );
            }
            if enabled {
                let dimensions = preview_dimensions.get();
                let multiplier = if canvas_zoom.get() <= 0.0 {
                    1.0
                } else {
                    canvas_zoom.get()
                };
                let (old_width, old_height) = if native_one_to_one.get() {
                    let (width, height) = native_canvas_size(&picture_scroll, dimensions);
                    (width as f64, height as f64)
                } else {
                    canvas_size_for_zoom(&picture_scroll, dimensions, multiplier)
                };
                let viewport_width = picture_scroll.width().max(1) as f64;
                let viewport_height = picture_scroll.height().max(1) as f64;
                let (pointer_x, pointer_y) = canvas_pointer.get();
                let (photo_x, photo_y, photo_width, photo_height) = if canvas_zoom.get() <= 0.0 {
                    fit_photo_rect(
                        viewport_width,
                        viewport_height,
                        dimensions.0.max(1) as f64,
                        dimensions.1.max(1) as f64,
                    )
                } else {
                    (
                        ((viewport_width - old_width) * 0.5).max(0.0),
                        ((viewport_height - old_height) * 0.5).max(0.0),
                        old_width,
                        old_height,
                    )
                };
                let normalized = normalized_image_point(
                    pointer_x,
                    pointer_y,
                    photo_x,
                    photo_y,
                    photo_width,
                    photo_height,
                    if canvas_zoom.get() <= 0.0 {
                        0.0
                    } else {
                        picture_scroll.hadjustment().value()
                    },
                    if canvas_zoom.get() <= 0.0 {
                        0.0
                    } else {
                        picture_scroll.vadjustment().value()
                    },
                );

                let anchor = if let Some((normalized_x, normalized_y)) = normalized {
                    OneToOneAnchor::Cursor {
                        normalized_x,
                        normalized_y,
                        pointer_x,
                        pointer_y,
                    }
                } else {
                    OneToOneAnchor::Center
                };
                pending_one_to_one_anchor.replace(Some(anchor));
                let cursor_anchor = matches!(anchor, OneToOneAnchor::Cursor { .. });

                native_one_to_one.set(true);
                // Native 1:1 has its own sizing path. Do not encode it as a
                // normal Fit-relative zoom multiplier.
                canvas_zoom.set(0.0);
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PIC_EDIT_1TO1 state enabled=true anchor_cursor={} dims={:?}",
                        cursor_anchor, dimensions,
                    );
                }
                queue_preview();
                if let Some(handler) = zoom_sync.borrow().as_ref() {
                    handler(
                        1.0,
                        fit_zoom_for_canvas(&picture_scroll, preview_dimensions.get()),
                    );
                }
            } else {
                pending_one_to_one_anchor.borrow_mut().take();
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!("PIC_EDIT_1TO1 state enabled=false action=fit");
                }
                fit_action();
            }
        })
    };

    let set_library_rotation_action: Rc<dyn Fn(i32)> = {
        let active_rotation = active_rotation.clone();
        let session = session.clone();
        let original_view = original_view.clone();
        let update_history_buttons = update_history_buttons.clone();
        let native_one_to_one = native_one_to_one.clone();
        let pending_one_to_one_anchor = pending_one_to_one_anchor.clone();
        let canvas_zoom = canvas_zoom.clone();
        let one_to_one_sync = one_to_one_sync.clone();
        let picture = picture.clone();
        let picture_scroll = picture_scroll.clone();
        let preview_dimensions = preview_dimensions.clone();
        let queue_preview = queue_preview.clone();
        Rc::new(move |rotation| {
            let rotation = rotation.rem_euclid(360);
            let delta = (rotation - active_rotation.get()).rem_euclid(360);
            // Before the updates below: the style tiles follow it.
            active_rotation.set(rotation);
            if delta != 0 {
                // The saved recipe was turned with the rotation
                // (`db::rotate_photo`); turn every editor state the same way.
                session
                    .borrow_mut()
                    .reframe(|recipe| super::rotation::rotate_recipe(recipe, delta));
                // The same edit in a new frame: the original stays on.
                let shows_original = original_view.borrow().is_on();
                original_view
                    .borrow_mut()
                    .set(shows_original, &session.borrow().recipe);
                update_history_buttons();
            }
            pending_one_to_one_anchor.borrow_mut().take();
            let was_one_to_one = native_one_to_one.replace(false);
            if was_one_to_one {
                if let Some(handler) = one_to_one_sync.borrow().as_ref() {
                    handler(false);
                }
            }
            canvas_zoom.set(0.0);
            apply_canvas_zoom(&picture, &picture_scroll, preview_dimensions.get(), 0.0);
            queue_preview();
        })
    };

    let cancel_crop: Rc<dyn Fn()> = {
        let crop_overlay = crop_overlay.clone();
        let pending_crop = pending_crop.clone();
        let tools_toggle = tools_toggle.clone();
        Rc::new(move || {
            pending_crop.replace(CropRect::default());
            crop_overlay.set_visible(false);
            tools_toggle.set_active(true);
        })
    };

    // Leaving without saving. Library photos keep their saved recipe, so
    // they close at once; unsaved edits of a photo outside the library
    // exist nowhere else, so ask before dropping them.
    let request_close: Rc<dyn Fn()> = {
        let session = session.clone();
        let photo = photo.clone();
        let on_close = on_close.clone();
        let parent = parent.clone();
        Rc::new(move || {
            let unsaved = photo.is_outside_library()
                && session.borrow().recipe.encode() != photo.edit_recipe()
                && super::export_batch::recipe_is_edited(
                    &session.borrow().recipe.encode(),
                    &photo.path(),
                );
            if !unsaved {
                on_close();
                return;
            }
            let dialog = adw::AlertDialog::builder()
                .heading("Discard edits?")
                .body("This photo is not in the library, so unsaved edits are lost. Use Save Copy or Copy to keep them.")
                .close_response("cancel")
                .default_response("cancel")
                .build();
            dialog.add_response("cancel", "Keep Editing");
            dialog.add_response("discard", "Discard");
            dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
            let on_close = on_close.clone();
            dialog.connect_response(None, move |_, response| {
                if response == "discard" {
                    on_close();
                }
            });
            dialog.present(Some(&parent));
        })
    };

    let escape_action: Rc<dyn Fn()> = {
        let crop_overlay = crop_overlay.clone();
        let cancel_crop = cancel_crop.clone();
        let request_close = request_close.clone();
        let canvas_pick = canvas_pick.clone();
        Rc::new(move || {
            if canvas_pick.stop() {
                // Escape leaves the picker first.
            } else if crop_overlay.is_visible() {
                cancel_crop();
            } else {
                request_close();
            }
        })
    };

    let apply_crop: Rc<dyn Fn()> = {
        let session = session.clone();
        let preview_dimensions = preview_dimensions.clone();
        let crop_overlay = crop_overlay.clone();
        let overlay_layer = overlay_layer.clone();
        let apply_crop_button = apply_crop_button.clone();
        let pending_crop = pending_crop.clone();
        let queue_preview = queue_preview.clone();
        let update_history_buttons = update_history_buttons.clone();
        Rc::new(move || {
            if !crop_overlay.is_visible() {
                return;
            }

            let child = *pending_crop.borrow();
            let changed = !child.is_full();
            if changed {
                let (width, height) = preview_dimensions.get();
                session.borrow_mut().mutate(|recipe| {
                    super::model::remap_drawings_for_crop(
                        &mut recipe.drawings,
                        child,
                        (width.max(1) as u32, height.max(1) as u32),
                    );
                    recipe.crop = recipe.crop.compose(child);
                });
            }

            pending_crop.replace(CropRect::default());
            crop_overlay.set_visible(false);
            overlay_layer.set_visible(true);
            overlay_layer.set_can_target(false);
            overlay_layer.set_cursor_from_name(None);
            overlay_layer.queue_draw();
            apply_crop_button.set_label("Crop Again");
            apply_crop_button.set_tooltip_text(Some("Crop again"));

            if changed {
                update_history_buttons();
                queue_preview();
            }
        })
    };

    // Entering the Crop tab activates the on-canvas crop overlay. Leaving the
    // tab commits the pending crop. Apply Crop hides the selector in this tab.
    {
        let crop_overlay = crop_overlay.clone();
        let overlay_layer = overlay_layer.clone();
        let pending_crop = pending_crop.clone();
        let canvas_zoom = canvas_zoom.clone();
        let native_one_to_one = native_one_to_one.clone();
        let one_to_one_sync = one_to_one_sync.clone();
        let picture = picture.clone();
        let picture_scroll = picture_scroll.clone();
        let preview_dimensions = preview_dimensions.clone();
        let apply_crop = apply_crop.clone();
        let apply_crop_button = apply_crop_button.clone();
        crop_toggle.connect_toggled(move |button| {
            if button.is_active() {
                canvas_zoom.set(0.0);
                let was_one_to_one = native_one_to_one.replace(false);
                if was_one_to_one {
                    if let Some(handler) = one_to_one_sync.borrow().as_ref() {
                        handler(false);
                    }
                }
                apply_canvas_zoom(&picture, &picture_scroll, preview_dimensions.get(), 0.0);
                pending_crop.replace(CropRect::default());
                // The crop rubber-band owns the canvas while Crop is active;
                // overlay bitmaps would only obscure the dimming mask.
                overlay_layer.set_visible(false);
                crop_overlay.set_visible(true);
                crop_overlay.queue_draw();
                apply_crop_button.set_label("Apply Crop");
                apply_crop_button
                    .set_tooltip_text(Some(APPLY_CROP_HINT));
            } else {
                apply_crop();
                overlay_layer.set_visible(true);
                overlay_layer.queue_draw();
            }
        });
    }

    // After the handler above: leaving the tab has applied the crop.
    crop_toggle.connect_toggled(move |_| sync_beside());

    // Aspect presets immediately reshape the crop rectangle and constrain new
    // drag selections to the chosen ratio.
    for (preset, button) in &aspect_buttons {
        let preset = *preset;
        let pending_crop = pending_crop.clone();
        let preview_dimensions = preview_dimensions.clone();
        let crop_aspect_preset = crop_aspect_preset.clone();
        let crop_portrait = crop_portrait.clone();
        let crop_aspect_ratio = crop_aspect_ratio.clone();
        let crop_overlay = crop_overlay.clone();
        button.connect_toggled(move |button| {
            if !button.is_active() {
                return;
            }
            crop_aspect_preset.set(preset);
            let dimensions = preview_dimensions.get();
            let ratio = preset.ratio(dimensions.0, dimensions.1, crop_portrait.get());
            crop_aspect_ratio.set(ratio);
            pending_crop.replace(
                ratio
                    .map(|ratio| centered_crop_for_aspect(dimensions.0, dimensions.1, ratio))
                    .unwrap_or_default(),
            );
            crop_overlay.queue_draw();
        });
    }

    let refresh_crop_orientation: Rc<dyn Fn(bool)> = {
        let pending_crop = pending_crop.clone();
        let preview_dimensions = preview_dimensions.clone();
        let crop_aspect_preset = crop_aspect_preset.clone();
        let crop_portrait = crop_portrait.clone();
        let crop_aspect_ratio = crop_aspect_ratio.clone();
        let crop_overlay = crop_overlay.clone();
        Rc::new(move |portrait_mode| {
            crop_portrait.set(portrait_mode);
            let dimensions = preview_dimensions.get();
            let ratio = crop_aspect_preset
                .get()
                .ratio(dimensions.0, dimensions.1, portrait_mode);
            crop_aspect_ratio.set(ratio);
            pending_crop.replace(
                ratio
                    .map(|ratio| centered_crop_for_aspect(dimensions.0, dimensions.1, ratio))
                    .unwrap_or_default(),
            );
            crop_overlay.queue_draw();
        })
    };
    {
        let refresh_crop_orientation = refresh_crop_orientation.clone();
        landscape.connect_toggled(move |button| {
            if button.is_active() {
                refresh_crop_orientation(false);
            }
        });
    }
    {
        let refresh_crop_orientation = refresh_crop_orientation.clone();
        portrait.connect_toggled(move |button| {
            if button.is_active() {
                refresh_crop_orientation(true);
            }
        });
    }

    {
        let session = session.clone();
        let pending_crop = pending_crop.clone();
        let crop_overlay = crop_overlay.clone();
        let crop_aspect_preset = crop_aspect_preset.clone();
        let crop_portrait = crop_portrait.clone();
        let crop_aspect_ratio = crop_aspect_ratio.clone();
        let first_aspect = first_aspect.clone();
        let landscape = landscape.clone();
        let queue_preview = queue_preview.clone();
        let update_history_buttons = update_history_buttons.clone();
        let preview_dimensions = preview_dimensions.clone();
        reset_crop.connect_clicked(move |_| {
            let prior_crop = session.borrow().recipe.crop;
            let had_crop = !prior_crop.is_full();
            if had_crop {
                let (width, height) = preview_dimensions.get();
                session.borrow_mut().mutate(|recipe| {
                    super::model::remap_drawings_for_uncrop(
                        &mut recipe.drawings,
                        prior_crop,
                        (width.max(1) as u32, height.max(1) as u32),
                    );
                    recipe.crop = CropRect::default();
                });
            }
            pending_crop.replace(CropRect::default());
            crop_aspect_preset.set(CropAspectPreset::Free);
            crop_portrait.set(false);
            crop_aspect_ratio.set(None);
            first_aspect.set_active(true);
            landscape.set_active(true);
            crop_overlay.queue_draw();
            if had_crop {
                update_history_buttons();
                queue_preview();
            }
        });
    }

    {
        let apply_crop = apply_crop.clone();
        let crop_overlay = crop_overlay.clone();
        let overlay_layer = overlay_layer.clone();
        let pending_crop = pending_crop.clone();
        apply_crop_button.connect_clicked(move |button| {
            if crop_overlay.is_visible() {
                apply_crop();
            } else {
                pending_crop.replace(CropRect::default());
                overlay_layer.set_visible(false);
                crop_overlay.set_visible(true);
                crop_overlay.queue_draw();
                button.set_label("Apply Crop");
                button.set_tooltip_text(Some(APPLY_CROP_HINT));
            }
        });
    }

    {
        let apply_crop = apply_crop.clone();
        let crop_overlay = crop_overlay.clone();
        let escape_action = escape_action.clone();
        let draw_toggle = draw_toggle.clone();
        let key = gtk::EventControllerKey::new();
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        key.connect_key_pressed(move |_, key, _, _| match key {
            gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter if crop_overlay.is_visible() => {
                apply_crop();
                glib::Propagation::Stop
            }
            gtk::gdk::Key::Escape => {
                if draw_toggle.is_active() {
                    return glib::Propagation::Proceed;
                }
                escape_action();
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        root.add_controller(key);
    }

    configure_crop_overlay(
        &crop_overlay,
        pending_crop.clone(),
        preview_dimensions.clone(),
        crop_aspect_ratio.clone(),
    );

    // Overlay canvas layer + Overlays panel. Built after the zoom actions so
    // Ctrl+wheel on the layer can reuse the toolbar zoom closures, and after
    // sync_controls so undo/redo can refresh the panel through the slot.
    let redraw_overlay_canvas: Rc<dyn Fn()> = {
        let overlay_layer = overlay_layer.clone();
        let gpu_canvas = gpu_canvas.clone();
        let session = session.clone();
        let original_view = original_view.clone();
        let queue_preview = queue_preview.clone();
        Rc::new(move || {
            let was_original = original_view.borrow().is_on();
            let shown = original_view.borrow_mut().shown(&session.borrow().recipe);
            if was_original && !original_view.borrow().is_on() {
                // A layer changed: the whole edit comes back with it.
                queue_preview();
            }
            if let Some(gpu) = &gpu_canvas {
                // Layer movement/opacity changes update only overlay textures
                // and uniforms; the decoded photo remains in GPU memory.
                gpu.set_overlay_layers(&shown);
            }
            overlay_layer.queue_draw();
        })
    };
    let update_canvas_input: Rc<dyn Fn()> = {
        let overlay_layer = overlay_layer.clone();
        let overlays_toggle = overlays_toggle.clone();
        let text_toggle = text_toggle.clone();
        let crop_overlay = crop_overlay.clone();
        let draw_toggle_for_input = draw_toggle.clone();
        let session = session.clone();
        Rc::new(move || {
            let in_crop = crop_overlay.is_visible();
            overlay_layer.set_visible(!in_crop);
            let recipe = session.borrow();
            // Text and Overlays take clicks whenever any layer exists, so any
            // text, overlay or drawing can be clicked from either tab.
            let has_layers = !recipe.recipe.overlays.is_empty()
                || !recipe.recipe.text_layers.is_empty()
                || !recipe.recipe.drawings.is_empty();
            let enable = !draw_toggle_for_input.is_active()
                && (overlays_toggle.is_active() || text_toggle.is_active())
                && has_layers
                && !in_crop;
            drop(recipe);
            overlay_layer.set_can_target(enable);
            if enable {
                overlay_layer.set_cursor_from_name(Some("default"));
            } else {
                overlay_layer.set_cursor_from_name(None);
            }
            overlay_layer.queue_draw();
        })
    };
    {
        let update_canvas_input = update_canvas_input.clone();
        overlays_toggle.connect_toggled(move |button| {
            if button.is_active() {
                update_canvas_input();
            }
        });
    }
    {
        let update_canvas_input = update_canvas_input.clone();
        text_toggle.connect_toggled(move |button| {
            if button.is_active() {
                update_canvas_input();
            }
        });
    }
    {
        let update_canvas_input = update_canvas_input.clone();
        tools_toggle.connect_toggled(move |button| {
            if button.is_active() {
                update_canvas_input();
            }
        });
    }
    {
        let update_canvas_input = update_canvas_input.clone();
        filters_toggle.connect_toggled(move |button| {
            if button.is_active() {
                update_canvas_input();
            }
        });
    }

    let sync_overlays_panel = build_overlays_panel(
        &overlays_box,
        session.clone(),
        connection.clone(),
        parent.clone(),
        selected_overlay.clone(),
        syncing.clone(),
        preview_dimensions.clone(),
        update_history_buttons.clone(),
        redraw_overlay_canvas.clone(),
        update_canvas_input.clone(),
        overlays_toggle.clone(),
        refresh_missing_overlay_warning.clone(),
    );
    sync_overlays_slot.replace(Some(sync_overlays_panel.clone()));

    let sync_text_panel = build_text_panel(
        &text_box,
        connection.clone(),
        photo.clone(),
        session.clone(),
        selected_text.clone(),
        syncing.clone(),
        update_history_buttons.clone(),
        redraw_overlay_canvas.clone(),
        update_canvas_input.clone(),
        text_toggle.clone(),
        preview_dimensions.clone(),
    );
    sync_text_slot.replace(Some(sync_text_panel.clone()));

    // From Draw's Select tool: pick the topmost text, then image overlay,
    // under a photo-normalised point and open its tab, like the overlay
    // canvas does from Text and Overlays.
    let select_other_layer: Rc<dyn Fn((f32, f32)) -> bool> = {
        let session = session.clone();
        let preview_dimensions = preview_dimensions.clone();
        let selected_text = selected_text.clone();
        let selected_overlay = selected_overlay.clone();
        let text_toggle = text_toggle.clone();
        let overlays_toggle = overlays_toggle.clone();
        let sync_text_panel = sync_text_panel.clone();
        let sync_overlays_panel = sync_overlays_panel.clone();
        let update_canvas_input = update_canvas_input.clone();
        let redraw_overlay_canvas = redraw_overlay_canvas.clone();
        Rc::new(move |(x, y)| {
            let (photo_w, photo_h) = preview_dimensions.get();
            let (photo_w, photo_h) = (photo_w.max(1) as f32, photo_h.max(1) as f32);
            let contains = |rect: super::model::NormRect| {
                x >= rect.left
                    && x <= rect.left + rect.width
                    && y >= rect.top
                    && y <= rect.top + rect.height
            };
            let (text_hit, overlay_hit) = {
                let recipe = session.borrow();
                let text_hit = recipe
                    .recipe
                    .text_layers
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, text)| text.visible)
                    .find(|(_, text)| text_norm_rect(text, photo_w, photo_h).is_some_and(contains))
                    .map(|(index, _)| index);
                let overlay_hit = recipe
                    .recipe
                    .overlays
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, overlay)| overlay.visible)
                    .find(|(_, overlay)| {
                        overlay_norm_rect(overlay, photo_w, photo_h).is_some_and(contains)
                    })
                    .map(|(index, _)| index);
                (text_hit, overlay_hit)
            };
            if let Some(index) = text_hit {
                selected_text.set(Some(index));
                text_toggle.set_active(true);
                sync_text_panel();
            } else if let Some(index) = overlay_hit {
                selected_overlay.set(Some(index));
                overlays_toggle.set_active(true);
                sync_overlays_panel();
            } else {
                return false;
            }
            update_canvas_input();
            redraw_overlay_canvas();
            true
        })
    };

    let (update_draw_canvas, select_drawing, forget_drawing_selection, layer_keys_draw) =
        build_draw_panel(
            &draw_box,
            &draw_layer,
            session.clone(),
            preview_dimensions.clone(),
            canvas_zoom.clone(),
            native_one_to_one.clone(),
            picture_scroll.clone(),
            draw_toggle.clone(),
            update_history_buttons.clone(),
            queue_preview.clone(),
            select_other_layer,
        );
    forget_drawing_selection_slot.replace(Some(forget_drawing_selection));
    {
        let session = session.clone();
        let selected = selected_text.clone();
        let sync = sync_text_panel.clone();
        let update_history = update_history_buttons.clone();
        let redraw_overlay_canvas = redraw_overlay_canvas.clone();
        root.add_controller(selection_keys(
            text_toggle.clone(),
            draw_toggle.clone(),
            move |action| {
                let changed = match action {
                    LayerKey::Delete => selected.delete_selected(&mut session.borrow_mut()),
                    LayerKey::Copy => {
                        selected.copy(&session.borrow().recipe.text_layers);
                        false
                    }
                    LayerKey::Cut => {
                        selected.copy(&session.borrow().recipe.text_layers);
                        selected.delete_selected(&mut session.borrow_mut())
                    }
                    LayerKey::Paste => selected.paste(&mut session.borrow_mut()),
                };
                if changed {
                    update_history();
                    sync();
                    redraw_overlay_canvas();
                }
            },
            layer_keys_draw,
        ));
    }
    {
        let update_draw_canvas = update_draw_canvas.clone();
        let update_canvas_input = update_canvas_input.clone();
        draw_toggle.connect_toggled(move |_| {
            update_draw_canvas();
            update_canvas_input();
        });
    }
    update_draw_canvas();

    configure_overlay_canvas(
        &overlay_layer,
        gpu_canvas.clone(),
        session.clone(),
        selected_overlay.clone(),
        selected_text.clone(),
        preview_dimensions.clone(),
        canvas_zoom.clone(),
        native_one_to_one.clone(),
        picture_scroll.clone(),
        overlays_toggle.clone(),
        text_toggle.clone(),
        update_history_buttons.clone(),
        sync_overlays_panel.clone(),
        sync_text_panel.clone(),
        update_canvas_input.clone(),
        select_drawing,
    );
    update_canvas_input();
    redraw_overlay_canvas();

    {
        let request_close = request_close.clone();
        back.connect_clicked(move |_| request_close());
    }
    connect_export_action(
        &export,
        photo.clone(),
        session.clone(),
        active_rotation.clone(),
        apply_crop.clone(),
        start_export.clone(),
    );

    connect_copy_action(
        &copy,
        photo.clone(),
        session.clone(),
        active_rotation.clone(),
        apply_crop.clone(),
        parent.clone(),
    );
    let copy_saved: Rc<RefCell<Option<Box<dyn Fn(std::path::PathBuf)>>>> =
        Rc::new(RefCell::new(None));
    let save_changes: Rc<dyn Fn() -> bool>;
    if outside_library {
        // Its edits have no row to go to; only Save Copy keeps them.
        save_changes = Rc::new(|| false);
        connect_save_copy_action(
            &done,
            photo.clone(),
            session.clone(),
            active_rotation.clone(),
            apply_crop.clone(),
            parent.clone(),
            on_close.clone(),
            copy_saved.clone(),
        );
    } else {
        let connection = connection.clone();
        let session = session.clone();
        let photo = photo.clone();
        let on_saved = on_saved.clone();
        let on_close = on_close.clone();
        let parent = parent.clone();
        let apply_crop = apply_crop.clone();
        // As opened, not as stored: opening may already have rewritten it.
        let opened = session.borrow().recipe.encode();
        // False when the edit could not be saved.
        let save = Rc::new(move |only_changes: bool| {
            apply_crop();
            // Overlay copies follow originals edited while the editor was open.
            let mut recipe = session.borrow().recipe.clone();
            super::overlay_store::CopyPass::default().refresh(&mut recipe);
            let encoded = recipe.encode();
            if only_changes && encoded == opened {
                return true;
            }
            if let Err(error) =
                crate::db::set_edit_recipe(&connection.borrow(), photo.id(), &encoded)
            {
                let dialog = libadwaita::AlertDialog::builder()
                    .heading("Could not save edits")
                    .body(error.to_string())
                    .close_response("close")
                    .build();
                dialog.add_response("close", "Close");
                dialog.present(Some(&parent));
                return false;
            }
            photo.set_edit_recipe(encoded);
            on_saved(photo.clone());
            true
        });
        save_changes = {
            let save = save.clone();
            let root = root.downgrade();
            Rc::new(move || {
                // A number still being typed counts once its field loses
                // the focus, as a click on Done makes it do.
                if let Some(window) = root.upgrade().and_then(|root| root.root()) {
                    window.set_focus(None::<&gtk::Widget>);
                }
                save(true)
            })
        };
        done.connect_clicked(move |_| {
            if save(false) {
                on_close();
            }
        });
    }

    queue_preview();

    let show_placeholder_action: Rc<dyn Fn(&gtk::gdk::Paintable)> = {
        let standin = standin.clone();
        let overlay_layer = overlay_layer.clone();
        let draw_layer = draw_layer.clone();
        let placeholder_active = placeholder_active.clone();
        let preview_ready = preview_ready.clone();
        let first_frame_shown = first_frame_shown.clone();
        Rc::new(move |paintable| {
            if preview_ready.get() || first_frame_shown.get() {
                return;
            }
            standin.set_paintable(Some(paintable));
            standin.set_opacity(1.0);
            standin.set_visible(true);
            overlay_layer.set_opacity(0.0);
            draw_layer.set_opacity(0.0);
            placeholder_active.set(true);
        })
    };

    // Like the viewer, decode a screen-size edited copy in parallel with the
    // full-resolution source. It lands within the open fade and replaces a
    // soft stand-in (or becomes the stand-in), so the full source then swaps
    // in at the same on-screen size instead of sharpening visibly.
    {
        let path = photo.path();
        let rotation = active_rotation.get();
        let recipe = session.borrow().recipe.clone();
        let scale = parent.scale_factor().max(1);
        let bound_width = (parent.width().max(1024) * scale) as u32;
        let bound_height = (parent.height().max(768) * scale) as u32;
        let (sender, receiver) = std::sync::mpsc::channel();
        let started = std::time::Instant::now();
        // Decided after the opener has handed over its stand-in: the viewer's
        // frame is already screen-sharp, so only a small gallery thumbnail
        // (or none) gets the extra decode, which would otherwise compete with
        // the full-resolution one.
        let standin_for_check = standin.clone();
        glib::idle_add_local_once(move || {
            let current = standin_for_check
                .paintable()
                .map_or(0, |paintable| paintable.intrinsic_width());
            if current >= 1000 {
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!("PIC_EDIT standin_sharp skipped standin_width={current}");
                }
                return;
            }
            std::thread::spawn(move || {
                let image = super::render::render_for_viewer(
                    &path,
                    rotation,
                    &recipe,
                    bound_width,
                    bound_height,
                )
                .map(|image| (image.width(), image.height(), image.into_raw()));
                let _ = sender.send(image);
            });
        });
        let standin = standin.clone();
        let placeholder_active = placeholder_active.clone();
        let preview_ready = preview_ready.clone();
        let first_frame_shown = first_frame_shown.clone();
        let show_placeholder_action = show_placeholder_action.clone();
        glib::timeout_add_local(Duration::from_millis(5), move || {
            let (width, height, pixels) = match receiver.try_recv() {
                Ok(Ok(image)) => image,
                Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                _ => return glib::ControlFlow::Break,
            };
            let texture: gtk::gdk::Paintable = gtk::gdk::MemoryTexture::new(
                width as i32,
                height as i32,
                gtk::gdk::MemoryFormat::R8g8b8a8,
                &glib::Bytes::from_owned(pixels),
                width as usize * 4,
            )
            .upcast();
            let applied = if placeholder_active.get() {
                // Keep a stand-in that is already at least as sharp
                // (the viewer's own frame).
                let current = standin.paintable().map_or(0, |p| p.intrinsic_width());
                let sharper = current < width as i32;
                if sharper {
                    standin.set_paintable(Some(&texture));
                }
                sharper
            } else if !preview_ready.get() && !first_frame_shown.get() {
                show_placeholder_action(&texture);
                true
            } else {
                false
            };
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_EDIT standin_sharp elapsed_ms={:.1} size={}x{} applied={}",
                    started.elapsed().as_secs_f64() * 1000.0,
                    width,
                    height,
                    applied
                );
            }
            glib::ControlFlow::Break
        });
    }

    EditEditor {
        raw_auto_stop,
        root,
        tools: [
            tools_toggle,
            filters_toggle,
            crop_toggle,
            overlays_toggle,
            text_toggle.clone(),
            draw_toggle.clone(),
        ],
        panes: body,
        save_changes,
        _full_resolution: crate::full_resolution::FullResolutionUse::acquire(),
        preview_worker,
        preview_base_cache,
        closure_slots: vec![
            sync_overlays_slot,
            sync_text_slot,
            forget_drawing_selection_slot,
            refresh_curve_slot,
            presets.edited.clone(),
        ],
        proxy,
        picture: picture.clone(),
        gpu_canvas: gpu_canvas.clone(),
        original_pane,
        photo_id: photo.id(),
        back_button: back,
        fit_action,
        set_manual_zoom_action,
        current_fit_scale_action,
        current_manual_zoom_scale_action,
        one_to_one_action,
        set_library_rotation_action,
        one_to_one_sync,
        zoom_sync,
        text_toggle,
        draw_toggle,
        escape_action,
        undo,
        redo,
        export,
        copy_saved,
        first_frame_shown,
        preview_ready,
        placeholder_active,
        show_placeholder_action,
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;

    #[test]
    fn canvas_drag_claims_only_when_scrollable_and_no_canvas_tool_is_active() {
        assert!(pan_drag_should_claim(true, false));
        assert!(!pan_drag_should_claim(false, true));
        assert!(!pan_drag_should_claim(false, false));
        assert!(!pan_drag_should_claim(true, true));
    }

    #[test]
    fn cpu_fallback_names_the_setting_the_gpu_cannot_draw() {
        let mut recipe = EditRecipe::default();
        recipe.auto_enhance = true;
        assert_eq!(cpu_fallback_reason(&recipe), "auto_enhance");
        recipe.auto_enhance = false;
        recipe.clarity = 0.1;
        assert_eq!(
            cpu_fallback_reason(&recipe),
            "auto_needs_native_view",
            "clarity is drawn by the shader"
        );
    }

    /// With a real pointer: the white balance picker makes a clicked grey card
    /// neutral, and only a clicked slider takes the wheel, until the pointer
    /// leaves it.
    #[test]
    #[ignore = "moves the pointer: needs xdotool, a private Xvfb display and PIC_PRIVATE_DISPLAY=1"]
    fn a_real_mouse_picks_white_balance_and_wheels_a_clicked_slider() {
        assert!(std::env::var("PIC_PRIVATE_DISPLAY").is_ok_and(|value| value == "1"));
        adw::init().unwrap();
        crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
        let pump = |milliseconds: u64| {
            let until = std::time::Instant::now() + Duration::from_millis(milliseconds);
            while std::time::Instant::now() < until {
                settle_gtk();
                std::thread::sleep(Duration::from_millis(4));
            }
        };
        let file = std::env::temp_dir().join(format!("pic-card-{}.png", std::process::id()));
        // A grey card in warm light, beside blue, over pale mint and black.
        image::RgbImage::from_fn(600, 400, |x, y| {
            image::Rgb(match (x < 300, y < 300) {
                (true, true) => [150, 132, 112],
                (false, true) => [70, 90, 160],
                (true, false) => [225, 255, 246],
                (false, false) => [16, 15, 15],
            })
        })
        .save(&file)
        .unwrap();
        let photo: crate::photo_object::PhotoObject = glib::Object::new();
        photo.set_path(file.to_string_lossy().into_owned());
        photo.set_width(600_i64);
        photo.set_height(400_i64);
        let window = gtk::Window::new();
        window.set_decorated(false);
        window.set_default_size(1500, 620);
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let editor = build(
            &window,
            Rc::new(RefCell::new(connection)),
            photo,
            Rc::new(|| {}),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
        );
        window.set_child(Some(&editor.root));
        window.present();
        click_tools(&editor, "tools-tabs", "Colour");
        pump(2000);
        assert!(editor.preview_ready());

        let mouse = |arguments: &[&str]| {
            let status = std::process::Command::new("xdotool")
                .args(arguments)
                .status()
                .unwrap();
            assert!(status.success());
            pump(700);
        };
        // To a part of a widget, from its left and top edge.
        let point_at = |widget: &gtk::Widget, x: f32, y: f32| {
            let bounds = widget.compute_bounds(&window).unwrap();
            let scale = window.scale_factor() as f32;
            let x = ((bounds.x() + bounds.width() * x) * scale).round().to_string();
            let y = ((bounds.y() + bounds.height() * y) * scale).round().to_string();
            mouse(&["mousemove", &x, &y]);
        };
        let widgets = descendants(&editor.root);
        let pick = widgets
            .iter()
            .find(|widget| widget.has_css_class("editor-pick-button"))
            .unwrap();
        let slider = |name: &str| {
            widgets
                .iter()
                .filter(|widget| widget.has_css_class("edit-adjustment-row"))
                .find_map(|row| {
                    let parts = descendants(row);
                    parts
                        .iter()
                        .filter_map(|part| part.downcast_ref::<gtk::Label>())
                        .find(|label| label.text() == name)?;
                    parts.iter().find_map(|part| part.clone().downcast::<gtk::Scale>().ok())
                })
                .unwrap()
        };
        let (warmth, tint) = (slider("Warmth"), slider("Tint"));
        let loupe = widgets
            .iter()
            .find_map(|widget| widget.downcast_ref::<ColourLoupe>())
            .unwrap();
        let panel = warmth
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .unwrap()
            .vadjustment();
        let photo: gtk::Widget = editor.picture.clone().upcast();

        point_at(pick, 0.5, 0.5);
        mouse(&["click", "1"]);
        point_at(&photo, 0.25, 0.5);
        assert_eq!(loupe.shown().as_deref(), Some("R 59  G 52  B 44"));
        mouse(&["click", "1"]);
        eprintln!("card: Warmth {} Tint {} {:?}", warmth.value(), tint.value(), loupe.shown());
        assert!(warmth.value() < -0.2, "cooler");
        let shown = loupe.shown().unwrap();
        let levels: Vec<i32> = shown
            .split_whitespace()
            .filter_map(|part| part.parse().ok())
            .collect();
        let spread = levels.iter().max().unwrap() - levels.iter().min().unwrap();
        assert!(levels.len() == 3 && spread <= 1, "neutral: {shown}");
        mouse(&["key", "Escape"]);
        assert_eq!(loupe.shown(), None);

        // The mixer after a pale colour and then black, which gets a tint.
        warmth.set_value(0.0);
        tint.set_value(0.0);
        pump(700);
        let mixer_pick = widgets
            .iter()
            .find(|widget| widget.has_css_class("mixer-pick"))
            .and_then(|widget| widget.downcast_ref::<gtk::ToggleButton>())
            .unwrap();
        let title = widgets
            .iter()
            .find(|widget| widget.has_css_class("mixer-title"))
            .and_then(|widget| widget.downcast_ref::<gtk::Label>())
            .unwrap();
        let hue = widgets
            .iter()
            .find(|widget| widget.has_css_class("mixer-hue"))
            .unwrap();
        panel.set_value(1000.0); // The end.
        mixer_pick.set_active(true);
        point_at(&photo, 0.25, 0.9);
        mouse(&["click", "1"]);
        assert_eq!(title.text(), "Aquas");
        assert!(hue.is_sensitive());
        pump(1200);
        point_at(&photo, 0.75, 0.9);
        assert_eq!(loupe.shown().as_deref(), Some("Blacks"));
        mouse(&["click", "1"]);
        assert_eq!(title.text(), "Blacks");
        assert!(!hue.is_mapped());
        // Its Colour slider, dragged from blue: Amount starts by itself, in
        // the same Undo step.
        let [tint, amount] = ["mixer-tint", "mixer-amount"].map(|class| {
            widgets
                .iter()
                .find(|widget| widget.has_css_class(class))
                .and_then(|widget| widget.downcast_ref::<gtk::Scale>())
                .unwrap()
        });
        point_at(tint.upcast_ref(), 0.5, 0.4);
        mouse(&["mousedown", "1"]);
        point_at(tint.upcast_ref(), 0.56, 0.4);
        mouse(&["mouseup", "1"]);
        eprintln!("black: colour {} amount {}", tint.value(), amount.value());
        assert!(tint.value() > 0.0 && (amount.value() - 0.4).abs() < 0.001);
        amount.set_value(1.0);
        pump(1500);
        editor.undo_button().emit_clicked();
        editor.undo_button().emit_clicked();
        assert_eq!((tint.value(), amount.value()), (0.0, 0.0));
        mixer_pick.set_active(false);

        // A right-click on the photo stops either picker and keeps the edit.
        let value = warmth.value();
        for pick in widgets
            .iter()
            .filter_map(|widget| widget.downcast_ref::<gtk::ToggleButton>())
            .filter(|widget| widget.has_css_class("editor-pick-button"))
        {
            pick.set_active(true);
            point_at(&photo, 0.3, 0.5);
            assert!(loupe.shown().is_some());
            mouse(&["click", "3"]);
            assert!(!pick.is_active());
            assert_eq!(loupe.shown(), None);
        }
        assert_eq!(warmth.value(), value);

        // The wheel over a slider that was not clicked scrolls the panel.
        panel.set_value(0.0);
        pump(200);
        let (value, top) = (warmth.value(), panel.value());
        point_at(warmth.upcast_ref(), 0.5, 0.4);
        mouse(&["click", "5"]);
        assert_eq!(warmth.value(), value);
        assert_ne!(panel.value(), top, "the panel scrolls");
        panel.set_value(0.0);
        pump(200);

        // Clicked, it takes the wheel and the panel stays.
        point_at(warmth.upcast_ref(), 0.5, 0.4);
        mouse(&["click", "1"]);
        let (value, top) = (warmth.value(), panel.value());
        for _ in 0..3 {
            mouse(&["click", "4"]);
        }
        eprintln!("wheel: Warmth {value} to {}", warmth.value());
        assert!((warmth.value() - value - 0.15).abs() < 0.001);
        assert_eq!(panel.value(), top);

        // Off the slider and back: the panel scrolls again.
        point_at(&photo, 0.5, 0.5);
        point_at(warmth.upcast_ref(), 0.5, 0.4);
        let value = warmth.value();
        mouse(&["click", "5"]);
        assert_eq!(warmth.value(), value);
        assert_ne!(panel.value(), top, "the panel scrolls");
        std::fs::remove_file(file).unwrap();
    }

    /// A fader with a real pointer and keyboard, in a panel that scrolls.
    #[test]
    #[ignore = "moves the pointer: needs xdotool, a private Xvfb display and PIC_PRIVATE_DISPLAY=1"]
    fn a_real_mouse_and_keys_move_a_fader_and_scrolling_does_not() {
        assert!(std::env::var("PIC_PRIVATE_DISPLAY").is_ok_and(|value| value == "1"));
        adw::init().unwrap();
        crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
        let photo: crate::photo_object::PhotoObject = glib::Object::new();
        photo.set_path("missing.nef");
        let window = gtk::Window::new();
        window.set_decorated(false);
        window.set_default_size(1500, 420);
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let editor = build(
            &window,
            Rc::new(RefCell::new(connection)),
            photo,
            Rc::new(|| {}),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
        );
        window.set_child(Some(&editor.root));
        window.present();
        let pump = |milliseconds: u64| {
            let until = std::time::Instant::now() + Duration::from_millis(milliseconds);
            while std::time::Instant::now() < until {
                settle_gtk();
            }
        };
        pump(1000);
        let input = |arguments: &[&str]| {
            let status = std::process::Command::new("xdotool")
                .args(arguments)
                .status()
                .unwrap();
            assert!(status.success());
            pump(600);
        };
        let faders: Vec<gtk::Scale> = descendants(&editor.root)
            .into_iter()
            .filter(|widget| widget.has_css_class("light-fader"))
            .filter_map(|widget| widget.downcast().ok())
            .collect();
        let exposure = &faders[2];
        let scroll = exposure
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .unwrap();
        let panel = scroll.vadjustment();
        assert!(panel.upper() > panel.page_size(), "it can scroll");
        // The faders are under the curve: bring them into this short window.
        let bounds = exposure.compute_bounds(&scroll).unwrap();
        let shown = f64::from(bounds.y()) - 20.0;
        panel.set_value(shown);
        pump(200);
        assert_eq!(panel.value(), shown, "room to scroll on");
        let point_at = |part: f32| {
            let bounds = exposure.compute_bounds(&window).unwrap();
            let x = (bounds.x() + bounds.width() / 2.0).round().to_string();
            let y = (bounds.y() + bounds.height() * part).round().to_string();
            input(&["mousemove", &x, &y]);
        };

        point_at(0.3);
        input(&["click", "5"]);
        assert!(panel.value() > shown, "the wheel scrolls the panel");
        assert!(faders.iter().all(|fader| fader.value() == 0.0));
        panel.set_value(shown);
        pump(200);

        point_at(0.25);
        input(&["click", "1"]);
        assert!(exposure.value() > 0.5, "up is more: {}", exposure.value());
        input(&["click", "3"]);
        assert_eq!(exposure.value(), 0.0, "a right-click resets");
        editor.undo_button().emit_clicked();
        assert!(exposure.value() > 0.5, "one Undo step");
        editor.undo_button().emit_clicked();
        assert_eq!(exposure.value(), 0.0);

        exposure.grab_focus();
        input(&["key", "Up"]);
        assert!((exposure.value() - 0.05).abs() < 0.001, "{}", exposure.value());
        input(&["key", "Down"]);
        input(&["key", "Down"]);
        assert!((exposure.value() + 0.05).abs() < 0.001, "{}", exposure.value());
        assert!(faders.iter().filter(|fader| fader.value() != 0.0).count() == 1);
    }

    /// The Original button with a real pointer: hold and release, click and
    /// click again. The picture and the layers follow, the saved edit, Undo
    /// and the library do not. Run with `PIC_EDIT_RENDERER` cpu and gpu.
    #[test]
    #[ignore = "moves the pointer: needs xdotool, a private Xvfb display and PIC_PRIVATE_DISPLAY=1"]
    fn original_button_holds_and_clicks_without_touching_the_edit() {
        assert!(std::env::var("PIC_PRIVATE_DISPLAY").is_ok_and(|value| value == "1"));
        gtk::init().unwrap();
        let pump = |milliseconds: u64| {
            let until = std::time::Instant::now() + Duration::from_millis(milliseconds);
            while std::time::Instant::now() < until {
                settle_gtk();
                std::thread::sleep(Duration::from_millis(4));
            }
        };
        let file = std::env::temp_dir().join(format!("pic-original-{}.png", std::process::id()));
        image::RgbImage::from_fn(600, 400, |x, _| image::Rgb([200, (x / 4) as u8, 40]))
            .save(&file)
            .unwrap();
        let recipe = EditRecipe {
            black_white: true,
            text_layers: vec![TextLayerSpec::new_default()],
            ..EditRecipe::default()
        };
        let photo: crate::photo_object::PhotoObject = glib::Object::new();
        photo.set_path(file.to_string_lossy().into_owned());
        photo.set_width(600_i64);
        photo.set_height(400_i64);
        photo.set_edit_recipe(recipe.encode());
        let window = gtk::Window::new();
        window.set_decorated(false);
        window.set_default_size(1500, 900);
        let editor = build(
            &window,
            Rc::new(RefCell::new(Connection::open_in_memory().unwrap())),
            photo.clone(),
            Rc::new(|| {}),
            Rc::new(|_| panic!("viewing saves nothing")),
            Rc::new(|_| {}),
        );
        window.set_child(Some(&editor.root));
        window.present();
        pump(2500);
        assert!(editor.preview_ready());

        let widgets = descendants(&editor.root);
        let button = widgets
            .iter()
            .filter_map(|widget| widget.clone().downcast::<gtk::ToggleButton>().ok())
            .find(|button| {
                button.icon_name().as_deref() == Some(crate::toolbar_action::icons::ORIGINAL)
            })
            .unwrap();
        let label = widgets
            .iter()
            .filter(|widget| widget.has_css_class("edit-original-label"))
            .find(|widget| !widget.is_ancestor(editor.original_pane.root()))
            .unwrap()
            .clone();
        let undo = widgets
            .iter()
            .filter_map(|widget| widget.clone().downcast::<gtk::Button>().ok())
            .find(|button| button.icon_name().as_deref() == Some("edit-undo-symbolic"))
            .unwrap();
        let on_gpu = || {
            editor
                .gpu_canvas
                .as_ref()
                .is_some_and(|gpu| gpu.widget().is_visible() && gpu.has_presented_frame())
        };
        eprintln!("original button: gpu={}", on_gpu());
        // The CPU picture's centre: grey is the edit, colour the original.
        let grey = || {
            let texture = editor.picture.paintable().unwrap();
            let texture = texture.downcast::<gtk::gdk::Texture>().unwrap();
            let stride = texture.width() as usize * 4;
            let mut pixels = vec![0; stride * texture.height() as usize];
            texture.download(&mut pixels, stride);
            let at = stride * (texture.height() as usize / 2) + stride / 8 * 4;
            pixels[at] == pixels[at + 2]
        };
        let check = |original: bool, when: &str| {
            assert_eq!(label.is_visible(), original, "label {when}");
            assert_eq!(button.is_active(), original, "button {when}");
            if !on_gpu() {
                assert_eq!(grey(), !original, "picture {when}");
            }
            assert!(!undo.is_sensitive(), "no undo step {when}");
            assert_eq!(photo.edit_recipe(), recipe.encode(), "saved edit {when}");
        };
        let at = button
            .compute_point(
                &window,
                &gtk::graphene::Point::new(button.width() as f32 / 2.0, 15.0),
            )
            .unwrap();
        let pointer = |arguments: &str| {
            let status = std::process::Command::new("xdotool")
                .args(arguments.split_whitespace())
                .status()
                .unwrap();
            assert!(status.success());
        };
        check(false, "at first");
        pointer(&format!("mousemove {} {}", at.x() as i32, at.y() as i32));
        pump(200);
        pointer("mousedown 1");
        pump(900);
        check(true, "while held");
        pointer("mousemove 700 500");
        pump(100);
        pointer("mouseup 1");
        pump(100);
        check(false, "after a hold released elsewhere");
        pointer(&format!("mousemove {} {}", at.x() as i32, at.y() as i32));
        pump(200);
        pointer("mousedown 1 mouseup 1");
        pump(900);
        check(true, "after a click");
        pointer("mousedown 1 mouseup 1");
        pump(100);
        check(false, "after the second click");
        // The keyboard's way, then another tool.
        button.emit_clicked();
        pump(900);
        check(true, "after activation");
        editor.text_toggle_handle().set_active(true);
        pump(100);
        check(false, "in another tool");
        // The strip's other buttons still get their clicks.
        let reset = widgets
            .iter()
            .filter_map(|widget| widget.clone().downcast::<gtk::Button>().ok())
            .find(|button| button.icon_name().as_deref() == Some("document-revert-symbolic"))
            .unwrap();
        let clicked = Rc::new(Cell::new(false));
        reset.connect_clicked({
            let clicked = clicked.clone();
            move |_| clicked.set(true)
        });
        let at = reset
            .compute_point(
                &window,
                &gtk::graphene::Point::new(reset.width() as f32 / 2.0, 15.0),
            )
            .unwrap();
        pointer(&format!("mousemove {} {}", at.x() as i32, at.y() as i32));
        pump(200);
        pointer("mousedown 1 mouseup 1");
        pump(200);
        assert!(clicked.get(), "Reset beside Original is clickable");
        window.close();
        let _ = std::fs::remove_file(file);
    }

    /// Side by side: the original right of the live edit, in the same place at
    /// Fit, at a zoom, at 1:1 and after a pan. Run with `PIC_EDIT_RENDERER` cpu
    /// and gpu.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn side_by_side_keeps_both_pictures_in_the_same_place() {
        gtk::init().unwrap();
        let pump = |milliseconds: u64| {
            let until = std::time::Instant::now() + Duration::from_millis(milliseconds);
            while std::time::Instant::now() < until {
                settle_gtk();
                std::thread::sleep(Duration::from_millis(4));
            }
        };
        let file = std::env::temp_dir().join(format!("pic-beside-{}.png", std::process::id()));
        image::RgbImage::from_fn(3000, 2000, |x, _| image::Rgb([200, (x / 16) as u8, 40]))
            .save(&file)
            .unwrap();
        let recipe = EditRecipe {
            black_white: true,
            crop: CropRect {
                left: 0.1,
                top: 0.0,
                right: 0.9,
                bottom: 1.0,
            },
            ..EditRecipe::default()
        };
        let photo: crate::photo_object::PhotoObject = glib::Object::new();
        photo.set_path(file.to_string_lossy().into_owned());
        photo.set_width(3000_i64);
        photo.set_height(2000_i64);
        photo.set_edit_recipe(recipe.encode());
        let window = gtk::Window::new();
        window.set_default_size(1500, 900);
        let editor = build(
            &window,
            Rc::new(RefCell::new(Connection::open_in_memory().unwrap())),
            photo.clone(),
            Rc::new(|| {}),
            Rc::new(|_| panic!("viewing saves nothing")),
            Rc::new(|_| {}),
        );
        window.set_child(Some(&editor.root));
        window.present();
        pump(2500);
        assert!(editor.preview_ready());
        let widgets = descendants(&editor.root);
        let toggle = |matches: &dyn Fn(&gtk::ToggleButton) -> bool| {
            widgets
                .iter()
                .filter_map(|widget| widget.clone().downcast::<gtk::ToggleButton>().ok())
                .find(|button| matches(button))
                .unwrap()
        };
        let beside = toggle(&|button| {
            button.icon_name().as_deref() == Some(crate::toolbar_action::icons::COMPARE)
        });
        let crop = toggle(&|button| button.label().as_deref() == Some("Crop"));
        let scroll = editor
            .picture
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .unwrap();
        let pane = editor.original_pane.clone();
        // The original's width, which lies in its half where the edit does.
        let same_place = |when: &str| {
            // An odd width leaves one pixel over.
            let halves = (pane.root().width(), scroll.width());
            assert!((halves.0 - halves.1).abs() <= 1, "halves {halves:?} {when}");
            let bounds = editor.picture.compute_bounds(&scroll).unwrap();
            let original = pane.shown_rect().unwrap();
            let (a, b) = (bounds.center(), original.center());
            assert!(
                (a.x() - b.x()).abs() < 1.0 && (a.y() - b.y()).abs() < 1.0,
                "{when}"
            );
            original.width()
        };

        let full_width = scroll.width();
        // Opened from the original, the canvas is still the edit.
        let original = toggle(&|button| {
            button.icon_name().as_deref() == Some(crate::toolbar_action::icons::ORIGINAL)
        });
        original.set_active(true);
        pump(500);
        assert!(original.is_active());
        beside.set_active(true);
        pump(1500);
        assert!(!original.is_active() && !original.is_sensitive());
        assert!(scroll.width() <= full_width / 2);
        let from_edit = pane.root().compute_bounds(&scroll).unwrap();
        assert!(from_edit.x() >= scroll.width() as f32, "the edit is by the tools");
        assert!(same_place("at Fit") <= scroll.width() as f32);
        let small = pane.texture().unwrap();
        assert!(small.width() < 2400, "screen size first: {}", small.width());
        let mut pixels = vec![0; (small.width() * small.height() * 4) as usize];
        small.download(&mut pixels, small.width() as usize * 4);
        assert_ne!(pixels[0], pixels[2], "in colour");
        let aspect = f64::from(small.width()) / f64::from(small.height());
        assert!((aspect - 1.2).abs() < 0.01, "cropped like the edit");

        editor.set_manual_zoom_scale(0.4);
        pump(300);
        let zoomed = same_place("zoomed");
        assert!((zoomed - 2400.0 * 0.4).abs() < 3.0, "{zoomed}");

        editor.set_one_to_one(true);
        for _ in 0..40 {
            pump(500);
            if pane.texture().unwrap().width() == 2400 {
                break;
            }
        }
        assert!((same_place("at 1:1") - 2400.0).abs() < 1.0);
        assert_eq!(pane.texture().unwrap().width(), 2400, "full size at 1:1");
        scroll.hadjustment().set_value(700.0);
        pump(200);
        same_place("after a pan");
        assert_eq!(pane.shown_rect().unwrap().x(), -700.0);

        editor.set_manual_zoom_scale(0.4);
        pump(300);
        crop.set_active(true);
        pump(300);
        assert!(!pane.root().is_visible() && !beside.is_sensitive(), "Crop");
        editor.text_toggle_handle().set_active(true);
        pump(1500);
        assert!(pane.root().is_visible() && beside.is_sensitive());
        // The canvas keeps its magnification when the pane goes.
        editor.set_manual_zoom_scale(0.4);
        pump(300);
        beside.set_active(false);
        pump(300);
        assert_eq!(scroll.width(), full_width);
        assert!((editor.current_manual_zoom_scale() - 0.4).abs() < 0.001);
        assert!(pane.texture().is_none(), "its picture is released");
        assert!(original.is_sensitive());
        assert_eq!(photo.edit_recipe(), recipe.encode());
        window.close();
        let _ = std::fs::remove_file(file);
    }

    fn descendants(root: &impl IsA<gtk::Widget>) -> Vec<gtk::Widget> {
        let mut widgets = Vec::new();
        let mut child = root.as_ref().first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            widgets.extend(descendants(&widget));
            widgets.push(widget);
        }
        widgets
    }

    fn settle_gtk() {
        let context = glib::MainContext::default();
        for _ in 0..8 {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The names of the headings and sliders of the open Tools tab.
    fn tools_row_name(widget: &gtk::Widget) -> Option<String> {
        if widget.has_css_class("light-fader") {
            let before =
                std::iter::successors(widget.prev_sibling(), |widget| widget.prev_sibling());
            let key = FADERS[before.count()];
            return Some(by_key(key).unwrap().label.to_string());
        }
        let named = widget
            .downcast_ref::<gtk::Scale>()?
            .parent()
            .filter(|row| row.has_css_class("edit-adjustment-row"))?;
        descendants(&named)
            .iter()
            .find_map(|part| part.downcast_ref::<gtk::Label>())
            .map(|label| label.text().to_string())
    }

    /// Mapped widgets that `pick` names, read from the top left down.
    fn seen_in(root: &gtk::Box, pick: impl Fn(&gtk::Widget) -> Option<String>) -> Vec<String> {
        let mut seen: Vec<_> = descendants(root)
            .into_iter()
            .filter(|widget| widget.is_mapped())
            .filter_map(|widget| {
                let name = pick(&widget)?;
                let at = widget.compute_point(root, &gtk::graphene::Point::new(0.0, 0.0))?;
                Some((at.y().round(), at.x(), name))
            })
            .collect();
        seen.sort_by(|a, b| a.partial_cmp(b).unwrap());
        seen.into_iter().map(|row| row.2).collect()
    }

    /// Click the button of the Tools page that shows `text`.
    fn click_tools(editor: &EditEditor, class: &str, text: &str) {
        descendants(&editor.root)
            .into_iter()
            .filter(|widget| widget.parent().is_some_and(|parent| parent.has_css_class(class)))
            .filter_map(|widget| widget.downcast::<gtk::ToggleButton>().ok())
            .find(|button| {
                descendants(button).iter().any(|part| {
                    part.downcast_ref::<gtk::Label>()
                        .is_some_and(|label| label.text() == text)
                })
            })
            .unwrap_or_else(|| panic!("no button {text}"))
            .emit_clicked();
        for _ in 0..4 {
            settle_gtk();
        }
    }

    /// The curve and the faders touch, are equally wide, and each fader is in
    /// the middle of its column, whose lines both draw (`fader_lines`).
    fn columns_line_up(editor: &EditEditor) {
        let widgets = descendants(&editor.root);
        let bounds = |widget: &gtk::Widget| widget.compute_bounds(&editor.panes).unwrap();
        let find = |class: &str| {
            let found = widgets
                .iter()
                .find(|widget| widget.has_css_class(class) && widget.is_mapped());
            bounds(found.unwrap())
        };
        let (curve, faders) = (find("editor-curve-graph"), find("fader-graph"));
        assert_eq!((curve.x(), curve.width()), (faders.x(), faders.width()));
        assert!((faders.y() - curve.y() - curve.height()).abs() <= 1.0);
        assert!(curve.height() >= 180.0 && faders.height() >= 150.0);
        let column = faders.width() / 5.0;
        let scales = widgets
            .iter()
            .filter(|widget| widget.has_css_class("light-fader"));
        for (at, scale) in scales.enumerate() {
            let scale = bounds(scale);
            let middle = scale.x() + scale.width() / 2.0 - faders.x();
            assert!((middle - column * (at as f32 + 0.5)).abs() <= 1.5, "fader {at}");
        }
    }

    #[test]
    #[ignore = "requires a display"]
    fn every_tools_tab_fits_a_narrow_panel() {
        adw::init().unwrap();
        crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let window = gtk::Window::new();
        window.set_default_size(1300, 1000);
        let open_editor = || {
            let photo: crate::photo_object::PhotoObject = glib::Object::new();
            // A RAW with RAW Auto: it has the most controls.
            photo.set_path("missing.nef");
            photo.set_edit_recipe("v=1|rawproc=2|area=1,0.6,0.4,1.2,1.3,0.03,0.12".to_string());
            let editor = build(
                &window,
                connection.clone(),
                photo,
                Rc::new(|| {}),
                Rc::new(|_| {}),
                Rc::new(|_| {}),
            );
            window.set_child(Some(&editor.root));
            window.present();
            editor
        };
        let settle_at = |editor: &EditEditor, width: i32| {
            editor.panes.set_position(width);
            for _ in 0..10 {
                settle_gtk();
            }
        };
        let editor = open_editor();
        let views = [
            ("Light", None),
            ("Colour", Some("Adjust")),
            ("Colour", Some("Grading")),
            ("Detail", None),
        ];
        // Then once more after a change to the theme with the widest font.
        for (at, (tab, view)) in views.into_iter().chain(views).enumerate() {
            if at == views.len() {
                click_tools(&editor, "tools-tabs", "Light");
                settle_at(&editor, 100);
                let before = editor.panes.position();
                let css = std::fs::read_to_string("themes/Terminal/theme.css").unwrap();
                let theme = gtk::CssProvider::new();
                theme.load_from_string(&css);
                gtk::style_context_add_provider_for_display(
                    &gtk::gdk::Display::default().unwrap(),
                    &theme,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
                );
                for _ in 0..10 {
                    settle_gtk();
                }
                assert!(editor.panes.position() > before, "no room for the font");
            }
            click_tools(&editor, "tools-tabs", tab);
            if let Some(view) = view {
                click_tools(&editor, "editor-segments", view);
            }
            // 100: the divider stops at the narrowest panel.
            for width in [100, 330, 340, 370] {
                settle_at(&editor, width);
                let panel_width = editor.panes.position() as f32;
                if tab == "Light" {
                    columns_line_up(&editor);
                }
                for widget in descendants(&editor.panes.start_child().unwrap())
                    .into_iter()
                    .filter(|widget| widget.is_mapped() && widget.height() > 0)
                    .filter(|widget| {
                        widget.is::<gtk::Label>()
                            || widget.is::<gtk::Scale>()
                            || widget.is::<gtk::Button>()
                            || widget.is::<gtk::DrawingArea>()
                    })
                {
                    let bounds = widget.compute_bounds(&editor.panes).unwrap();
                    // The hover fill of "Reset reds" reaches 4 px past its text.
                    let over = if widget.has_css_class("editor-link-button")
                        || widget
                            .parent()
                            .is_some_and(|parent| parent.has_css_class("editor-link-button"))
                    {
                        4.0
                    } else {
                        0.0
                    };
                    assert!(
                        bounds.x() >= 15.0
                            && bounds.x() + bounds.width() <= panel_width - 15.0 + over,
                        "{tab} {view:?}: {:?} does not fit {panel_width}: {bounds:?}",
                        widget.css_classes()
                    );
                }
            }
        }
    }

    #[test]
    #[ignore = "requires a display"]
    fn text_metadata_picker_creates_and_inserts_into_editable_layers() {
        adw::init().unwrap();
        let window = gtk::Window::new();
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
        window.set_child(Some(&panel));
        let session = Rc::new(RefCell::new(EditSession::new(EditRecipe::default())));
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(crate::db::SCHEMA).unwrap();
        let photo = crate::photo_object::PhotoObject::from_photo(&crate::db::Photo {
            path: "a.jpg".into(),
            taken_at: Some("2026-12-12 06-24-17".into()),
            ..Default::default()
        });
        let _sync = build_text_panel(
            &panel,
            Rc::new(RefCell::new(db)),
            photo,
            session.clone(),
            Rc::new(TextSelection::default()),
            Rc::new(Cell::new(false)),
            Rc::new(|| {}),
            Rc::new(|| {}),
            Rc::new(|| {}),
            gtk::ToggleButton::new(),
            Rc::new(Cell::new((800, 600))),
        );
        window.present();
        settle_gtk();
        let menu = descendants(&panel)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::MenuButton>().ok())
            .find(|button| button.label().as_deref() == Some("Metadata"))
            .unwrap();
        let add = menu
            .next_sibling()
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        assert_eq!(add.label().as_deref(), Some("+ Add text"));
        let pick = |value: &str| {
            menu.popup();
            settle_gtk();
            let row = descendants(&menu.popover().unwrap())
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
                .find(|button| button.tooltip_text().as_deref() == Some(value))
                .unwrap();
            row.emit_clicked();
            settle_gtk();
        };
        pick("06:24:17");
        assert_eq!(session.borrow().recipe.text_layers[0].text, "06:24:17");
        add.emit_clicked();
        pick("12 Dec 2026");
        assert_eq!(session.borrow().recipe.text_layers[1].text, "12 Dec 2026");
        let buffer = descendants(&panel)
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk::TextView>().ok())
            .unwrap()
            .buffer();
        buffer.set_text("At  today");
        buffer.place_cursor(&buffer.iter_at_offset(3));
        pick("06:24:17");
        assert_eq!(
            session.borrow().recipe.text_layers[1].text,
            "At 06:24:17 today"
        );
        window.close();
    }

    #[test]
    #[ignore = "requires a display"]
    fn text_colour_swatch_shows_the_active_colour() {
        adw::init().unwrap();
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let session = Rc::new(RefCell::new(EditSession::new(EditRecipe::default())));
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(crate::db::SCHEMA).unwrap();
        let _sync = build_text_panel(
            &panel,
            Rc::new(RefCell::new(db)),
            crate::photo_object::PhotoObject::from_photo(&crate::db::Photo::default()),
            session,
            Rc::new(TextSelection::default()),
            Rc::new(Cell::new(false)),
            Rc::new(|| {}),
            Rc::new(|| {}),
            Rc::new(|| {}),
            gtk::ToggleButton::new(),
            Rc::new(Cell::new((800, 600))),
        );
        let widgets = descendants(&panel);
        let swatches = widgets
            .iter()
            .filter(|w| w.has_css_class("text-colour-swatch"))
            .cloned()
            .collect::<Vec<_>>();
        let marked = || {
            swatches
                .iter()
                .filter(|w| w.has_css_class("swatch-selected"))
                .cloned()
                .collect::<Vec<_>>()
        };
        let red = swatches.iter().find(|w| w.has_css_class("text-swatch-red")).unwrap();
        red.downcast_ref::<gtk::Button>().unwrap().emit_clicked();
        assert_eq!(marked(), vec![red.clone()], "the clicked colour carries the ring");
        let blue = swatches.iter().find(|w| w.has_css_class("text-swatch-blue")).unwrap();
        blue.downcast_ref::<gtk::Button>().unwrap().emit_clicked();
        assert_eq!(marked(), vec![blue.clone()], "the ring moves with the colour");
    }

    #[test]
    #[ignore = "requires a display"]
    fn text_multiselect_formats_only_selected_layers_in_one_undo_step() {
        adw::init().unwrap();
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let mut recipe = EditRecipe::default();
        for (i, font) in ["Serif", "Sans", "Monospace"].iter().enumerate() {
            recipe.text_layers.push(TextLayerSpec {
                text: format!("caption {i}"),
                font_family: font.to_string(),
                x: 0.2 + i as f32 * 0.3,
                ..TextLayerSpec::new_default()
            });
        }
        let session = Rc::new(RefCell::new(EditSession::new(recipe.clone())));
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(crate::db::SCHEMA).unwrap();
        let selected = Rc::new(TextSelection::default());
        let sync = build_text_panel(
            &panel,
            Rc::new(RefCell::new(db)),
            crate::photo_object::PhotoObject::from_photo(&crate::db::Photo::default()),
            session.clone(),
            selected.clone(),
            Rc::new(Cell::new(false)),
            Rc::new(|| {}),
            Rc::new(|| {}),
            Rc::new(|| {}),
            gtk::ToggleButton::new(),
            Rc::new(Cell::new((800, 600))),
        );
        let widgets = descendants(&panel);
        let list = widgets
            .iter()
            .find(|w| w.has_css_class("overlay-list"))
            .unwrap()
            .downcast_ref::<gtk::ListBox>()
            .unwrap();
        let font = widgets
            .iter()
            .find(|w| w.has_css_class("text-font-picker"))
            .unwrap()
            .downcast_ref::<gtk::DropDown>()
            .unwrap();
        let bold = widgets
            .iter()
            .find(|w| w.tooltip_text().as_deref() == Some("Bold"))
            .unwrap()
            .downcast_ref::<gtk::ToggleButton>()
            .unwrap();
        list.select_row(list.row_at_index(2).as_ref());
        assert_eq!(list.selected_rows().len(), 2);
        assert_eq!(*selected.indices.borrow(), [0, 2]);
        assert_eq!(
            font.selected_item()
                .unwrap()
                .downcast::<gtk::StringObject>()
                .unwrap()
                .string(),
            "Mixed fonts"
        );
        font.set_selected(0);
        {
            let session = session.borrow();
            let layers = &session.recipe.text_layers;
            assert_eq!(layers[0].font_family, layers[2].font_family);
            assert_eq!(layers[1], recipe.text_layers[1]);
            assert_eq!(layers[0].text, "caption 0");
            assert_eq!(layers[2].text, "caption 2");
        }
        assert!(session.borrow_mut().undo());
        assert_eq!(session.borrow().recipe, recipe);
        sync();
        assert_eq!(list.selected_rows().len(), 2);
        bold.set_active(true);
        assert_eq!(
            session
                .borrow()
                .recipe
                .text_layers
                .iter()
                .map(|t| t.bold)
                .collect::<Vec<_>>(),
            [true, false, true]
        );
        selected.select_box(
            &recipe.text_layers,
            (800, 600),
            (0.6, 0.6),
            (0.1, 0.4),
            false,
        );
        sync();
        assert_eq!(*selected.indices.borrow(), [0, 1]);
        selected.pick(2, true);
        sync();
        assert_eq!(list.selected_rows().len(), 3);
        list.unselect_row(&list.row_at_index(0).unwrap());
        assert_eq!(*selected.indices.borrow(), [1, 2]);
        let size = widgets
            .iter()
            .find(|w| w.tooltip_text().is_some_and(|t| t.starts_with("Font size")))
            .unwrap()
            .downcast_ref::<gtk::Scale>()
            .unwrap();
        size.set_value(10.0);
        let session = session.borrow();
        assert_eq!(
            session.recipe.text_layers[0].size,
            recipe.text_layers[0].size
        );
        assert_eq!(session.recipe.text_layers[1].size, 0.1);
        assert_eq!(session.recipe.text_layers[2].size, 0.1);
    }

    #[test]
    #[ignore = "requires a display"]
    fn delete_targets_active_panel_and_preserves_editable_focus() {
        gtk::init().unwrap();
        let window = gtk::Window::new();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let text = gtk::ToggleButton::new();
        let draw = gtk::ToggleButton::new();
        let caption = gtk::TextView::new();
        let spin = gtk::SpinButton::with_range(0., 10., 1.);
        root.append(&text);
        root.append(&draw);
        root.append(&caption);
        root.append(&spin);
        window.set_child(Some(&root));
        let mut recipe = EditRecipe::default();
        recipe.text_layers = (0..3).map(|_| TextLayerSpec::new_default()).collect();
        let session = Rc::new(RefCell::new(EditSession::new(recipe.clone())));
        let selected = TextSelection::default();
        selected.reconcile(&recipe.text_layers);
        selected.pick(2, true);
        let selected = Rc::new(selected);
        let draws = Rc::new(RefCell::new(Vec::new()));
        let keys = selection_keys(
            text.clone(),
            draw.clone(),
            {
                let session = session.clone();
                let selected = selected.clone();
                move |action| match action {
                    LayerKey::Delete => {
                        selected.delete_selected(&mut session.borrow_mut());
                    }
                    LayerKey::Copy => selected.copy(&session.borrow().recipe.text_layers),
                    LayerKey::Paste => {
                        selected.paste(&mut session.borrow_mut());
                    }
                    LayerKey::Cut => unreachable!("not pressed here"),
                }
            },
            {
                let draws = draws.clone();
                Rc::new(move |action| draws.borrow_mut().push(action))
            },
        );
        root.add_controller(keys.clone());
        window.present();
        settle_gtk();
        let press_with = |key: gtk::gdk::Key, modifiers: gtk::gdk::ModifierType| {
            keys.emit_by_name::<bool>("key-pressed", &[&key, &0u32, &modifiers])
        };
        let press = |key: gtk::gdk::Key| press_with(key, gtk::gdk::ModifierType::empty());
        let ctrl = |key: gtk::gdk::Key| press_with(key, gtk::gdk::ModifierType::CONTROL_MASK);
        text.set_active(true);
        assert!(caption.grab_focus());
        assert!(!press(gtk::gdk::Key::Delete));
        assert!(spin.grab_focus());
        assert!(!press(gtk::gdk::Key::Delete));
        assert_eq!(session.borrow().recipe, recipe);
        assert!(text.grab_focus());
        assert!(press(gtk::gdk::Key::Delete));
        assert!(press(gtk::gdk::Key::Delete));
        assert_eq!(
            session.borrow().recipe.text_layers,
            recipe.text_layers[1..2]
        );
        assert!(session.borrow_mut().undo());
        assert_eq!(session.borrow().recipe, recipe);
        // Ctrl+C in a caption copies its text, not the layer.
        assert!(caption.grab_focus());
        assert!(!ctrl(gtk::gdk::Key::c));
        assert!(text.grab_focus());
        selected.reconcile(&session.borrow().recipe.text_layers);
        selected.set(Some(1));
        assert!(ctrl(gtk::gdk::Key::c));
        assert!(ctrl(gtk::gdk::Key::v));
        {
            let layers = &session.borrow().recipe.text_layers;
            assert_eq!(layers.len(), 4);
            assert_ne!(layers[3].id, layers[1].id);
            assert!((layers[3].x - layers[1].x - LAYER_PASTE_OFFSET).abs() < 1e-6);
            assert_eq!(selected.get(), Some(3));
        }
        assert!(session.borrow_mut().undo());
        assert_eq!(session.borrow().recipe, recipe);
        LAYER_CLIPBOARD.with(|clipboard| *clipboard.borrow_mut() = LayerClipboard::default());
        text.set_active(false);
        assert!(!press(gtk::gdk::Key::Delete));
        draw.set_active(true);
        assert!(press(gtk::gdk::Key::KP_Delete));
        assert!(ctrl(gtk::gdk::Key::v));
        assert!(!press_with(
            gtk::gdk::Key::v,
            gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::SHIFT_MASK
        ));
        assert_eq!(*draws.borrow(), [LayerKey::Delete, LayerKey::Paste]);
        window.close();
    }

    fn first_row_count(flow: &gtk::FlowBox) -> usize {
        let Some(first) = flow.first_child() else {
            return 0;
        };
        let row_y = first.compute_bounds(flow).unwrap().y();
        let mut count = 0;
        let mut child = Some(first);
        while let Some(widget) = child {
            child = widget.next_sibling();
            if widget.compute_bounds(flow).unwrap().y() == row_y {
                count += 1;
            }
        }
        count
    }

    #[test]
    #[ignore = "requires a GTK display; run under xvfb-run"]
    fn film_filter_labels_fit_compact_tiles() {
        gtk::init().unwrap();
        for look in Look::sections()
            .into_iter()
            .find(|(name, _)| *name == "FILM & VINTAGE")
            .unwrap()
            .1
        {
            let (button, _) = style_tiles::tile(look.label());
            let content = button.child().unwrap().downcast::<gtk::Box>().unwrap();
            let label = content
                .last_child()
                .unwrap()
                .downcast::<gtk::Label>()
                .unwrap();
            let (_, natural, _, _) = label.measure(gtk::Orientation::Horizontal, -1);
            assert!(
                natural <= style_tiles::PREVIEW_EDGE,
                "{} needs {natural}px",
                look.label()
            );
        }
    }

    #[test]
    fn crop_aspect_presets_produce_expected_centered_rectangles() {
        let four_three = centered_crop_for_aspect(1600, 900, 4.0 / 3.0);
        assert!((four_three.left - 0.125).abs() < 0.001);
        assert!((four_three.right - 0.875).abs() < 0.001);
        assert_eq!(four_three.top, 0.0);
        assert_eq!(four_three.bottom, 1.0);

        let portrait = centered_crop_for_aspect(1600, 900, 3.0 / 4.0);
        // A 3:4 (portrait) crop out of a 16:9 landscape must trim the wide
        // dimension: keep the full height and cut the sides to 900 * 3/4 px.
        assert_eq!(portrait.top, 0.0);
        assert_eq!(portrait.bottom, 1.0);
        assert!((portrait.left - 0.2890625).abs() < 0.001);
        assert!((portrait.right - 0.7109375).abs() < 0.001);
    }

    #[test]
    fn crop_aspect_orientation_swaps_non_square_ratios() {
        assert_eq!(
            CropAspectPreset::FourThree.ratio(1600, 900, false),
            Some(4.0 / 3.0)
        );
        assert_eq!(
            CropAspectPreset::FourThree.ratio(1600, 900, true),
            Some(3.0 / 4.0)
        );
        assert_eq!(CropAspectPreset::Square.ratio(1600, 900, true), Some(1.0));
        assert_eq!(CropAspectPreset::Free.ratio(1600, 900, false), None);
        assert_eq!(
            CropAspectPreset::A4.ratio(1600, 900, false),
            Some(297.0 / 210.0)
        );
        assert_eq!(
            CropAspectPreset::A4.ratio(1600, 900, true),
            Some(210.0 / 297.0)
        );
        assert_eq!(
            CropAspectPreset::UsLetter.ratio(1600, 900, false),
            Some(11.0 / 8.5)
        );
        assert_eq!(
            CropAspectPreset::UsLetter.ratio(1600, 900, true),
            Some(8.5 / 11.0)
        );
    }

    #[test]
    fn crop_selection_moves_without_resizing_and_stops_at_edges() {
        let rect = CropRect {
            left: 0.2,
            top: 0.3,
            right: 0.6,
            bottom: 0.7,
        };
        assert!(crop_selection_contains(rect, (0.4, 0.5)));
        assert!(!crop_selection_contains(rect, (0.1, 0.5)));
        assert!(!crop_selection_contains(CropRect::default(), (0.5, 0.5)));

        let moved = move_crop_selection(rect, 0.1, -0.1);
        assert!((moved.left - 0.3).abs() < 1e-6 && (moved.top - 0.2).abs() < 1e-6);
        assert!((moved.right - moved.left - 0.4).abs() < 1e-6);
        assert!((moved.bottom - moved.top - 0.4).abs() < 1e-6);

        let pinned = move_crop_selection(rect, 5.0, -5.0);
        assert!((pinned.right - 1.0).abs() < 1e-6 && pinned.top.abs() < 1e-6);
        assert!((pinned.right - pinned.left - 0.4).abs() < 1e-6);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn editor_toolbar_has_tool_tabs_and_sidebar_keeps_crop_workspace() {
        if !gtk::is_initialized() {
            gtk::init().unwrap();
        }
        // Apply the same structural edit-panel CSS the real window installs,
        // so tile geometry matches production instead of stock theme padding.
        let edit_css = gtk::CssProvider::new();
        edit_css.load_from_string(crate::window::EDIT_PANEL_CSS);
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().unwrap(),
            &edit_css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let parent = gtk::Window::new();
        let photo: crate::photo_object::PhotoObject = glib::Object::new();
        photo.set_path(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/screenshots/rc/photo wall sidebar hidden.jpg"
            )
            .to_string(),
        );
        let editor = build(
            &parent,
            Rc::new(RefCell::new(Connection::open_in_memory().unwrap())),
            photo,
            Rc::new(|| {}),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
        );
        parent.set_default_size(1500, 900);
        parent.set_child(Some(&editor.root));
        parent.present();
        settle_gtk();

        let toolbar = editor.root.first_child().unwrap();
        let toolbar_widgets = descendants(&toolbar);
        // The missing-overlay warning Revealer sits between toolbar and body.
        let body = std::iter::successors(toolbar.next_sibling(), |widget| widget.next_sibling())
            .find_map(|widget| widget.downcast::<gtk::Paned>().ok())
            .unwrap();
        let sidebar = body.start_child().unwrap();
        let sidebar_widgets = descendants(&sidebar);
        let buttons = toolbar_widgets
            .iter()
            .filter_map(|widget| widget.clone().downcast::<gtk::ToggleButton>().ok())
            .collect::<Vec<_>>();
        let stack = sidebar_widgets
            .iter()
            .find(|widget| widget.has_css_class("edit-panel-pages"))
            .unwrap()
            .clone()
            .downcast::<gtk::Stack>()
            .unwrap();

        // The filter grid must reflow responsively: three columns at default
        // pane width, one when the pane is dragged narrow, up to five on wide
        // panes, with preview thumbnails that have a real visible height.
        let flow = sidebar_widgets
            .iter()
            .filter_map(|widget| widget.clone().downcast::<gtk::FlowBox>().ok())
            .find(|flow| flow.has_css_class("filter-grid") && flow.child_at_index(1).is_some())
            .unwrap();
        assert_eq!(flow.min_children_per_line(), 1);
        assert_eq!(flow.max_children_per_line(), 5);
        assert!(flow.is_homogeneous());

        toolbar_widgets
            .iter()
            .filter(|widget| {
                widget
                    .parent()
                    .is_some_and(|parent| parent.has_css_class("edit-panel-tabs"))
            })
            .find_map(|widget| {
                let button = widget.clone().downcast::<gtk::ToggleButton>().ok()?;
                (button.label().as_deref() == Some("Filters")).then_some(button)
            })
            .unwrap()
            .emit_clicked();
        settle_gtk();
        // Window mapping and the first allocation passes are asynchronous and
        // can be slow on headless displays without a window manager; wait for
        // the grid to actually be laid out before asserting on its geometry.
        for _ in 0..100 {
            if flow.width() > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            settle_gtk();
        }

        let columns_at = |position: i32| {
            body.set_position(position);
            // set_position only stores the value; the start child is re-allocated
            // on the next frame-clock layout pass, which requires a live display
            // (this is why the test is #[ignored] and run on a real session).
            body.queue_resize();
            for _ in 0..100 {
                settle_gtk();
                // The stack pages carry 14px side margins (matching the tab
                // row), so the grid is 28px narrower than the paned position.
                if (flow.width() - (position - 28)).abs() <= 8 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            first_row_count(&flow)
        };
        assert_eq!(
            columns_at(360),
            3,
            "default pane width shows three compact columns (flowbox alloc was {:?})",
            flow.width()
        );
        assert!(
            columns_at(540) >= 3,
            "wider pane must expose a third column"
        );
        assert!(
            columns_at(720) >= 4,
            "wider pane must expose a fourth column"
        );
        assert_eq!(columns_at(1200), 5, "widest pane caps at five columns");

        let first_child = flow.first_child().unwrap();
        let tile_button = first_child.first_child().unwrap();
        let tile_content = tile_button.first_child().unwrap();
        let tile_picture = tile_content
            .first_child()
            .unwrap()
            .downcast::<gtk::Picture>()
            .unwrap();
        let (tile_min_width, tile_min_height) = tile_picture.size_request();
        assert_eq!(tile_min_width, style_tiles::PREVIEW_EDGE);
        assert!(
            tile_min_height >= 80,
            "preview needs a visible minimum height at the narrow tile width"
        );
        // The size request covers the border box; `height()` is the content
        // box, 4px smaller with the preview's 2px CSS border.
        let tile_bounds = tile_picture
            .compute_bounds(&tile_picture)
            .expect("an allocated tile has bounds");
        assert!(
            tile_bounds.height() >= tile_min_height as f32,
            "tile picture border box is {}px tall, minimum {tile_min_height}",
            tile_bounds.height(),
        );

        let top_level_tab_labels = buttons
            .iter()
            .filter(|button| {
                button
                    .parent()
                    .is_some_and(|parent| parent.has_css_class("edit-panel-tabs"))
            })
            .filter_map(|button| button.label().map(|label| label.to_string()))
            .collect::<Vec<_>>();
        assert_eq!(
            top_level_tab_labels,
            vec![
                "Tools".to_string(),
                "Filters".to_string(),
                "Crop".to_string(),
                "Overlays".to_string(),
                "Text".to_string(),
                "Draw".to_string()
            ]
        );

        let overlays_tab = buttons
            .iter()
            .find(|button| button.label().as_deref() == Some("Overlays"))
            .unwrap();
        overlays_tab.emit_clicked();
        settle_gtk();
        assert_eq!(
            stack.visible_child_name().as_deref(),
            Some("overlays"),
            "Overlays tab must show its panel page"
        );

        let text_tab = buttons
            .iter()
            .find(|button| button.label().as_deref() == Some("Text"))
            .unwrap();
        text_tab.emit_clicked();
        settle_gtk();
        assert_eq!(
            stack.visible_child_name().as_deref(),
            Some("text"),
            "Text tab must show its panel page"
        );

        let crop_tab = buttons
            .iter()
            .find(|button| button.label().as_deref() == Some("Crop"))
            .unwrap();
        crop_tab.emit_clicked();
        assert_eq!(stack.visible_child_name().as_deref(), Some("crop"));

        for label in [
            "Free",
            "Original",
            "1:1",
            "4:3",
            "3:2",
            "16:9",
            "Landscape",
            "Portrait",
        ] {
            // The crop presets live on the sidebar's Crop page, not the toolbar.
            assert!(
                descendants(&sidebar).iter().any(|widget| {
                    widget
                        .clone()
                        .downcast::<gtk::ToggleButton>()
                        .is_ok_and(|button| button.label().as_deref() == Some(label))
                }),
                "missing crop control {label}"
            );
        }
        assert!(sidebar_widgets
            .iter()
            .any(|widget| widget.has_css_class("crop-straighten-scale")));
        assert!(sidebar_widgets.iter().any(|widget| {
            widget
                .clone()
                .downcast::<gtk::Button>()
                .ok()
                .and_then(|button| button.label())
                .as_deref()
                == Some("Reset Crop")
        }));
        let apply_crop_button = sidebar_widgets.iter().find_map(|widget| {
            let button = widget.clone().downcast::<gtk::Button>().ok()?;
            (button.label().as_deref() == Some("Apply Crop")).then_some(button)
        });
        assert!(
            apply_crop_button.is_some(),
            "crop tab needs an Apply Crop button"
        );
        assert!(apply_crop_button.unwrap().has_css_class("suggested-action"));
        settle_gtk();
    }

    /// With `PIC_PRESETS_SHOT` set, saves a picture of the section there.
    #[test]
    #[ignore = "requires a display"]
    fn a_preset_is_saved_marked_applied_and_undone_in_one_step() {
        adw::init().unwrap();
        crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
        let path = std::env::temp_dir().join(format!("pic-presets-{}.png", std::process::id()));
        image::RgbaImage::from_fn(300, 200, |x, y| {
            image::Rgba([(x * 255 / 300) as u8, (y * 255 / 200) as u8, 120, 255])
        })
        .save(&path)
        .unwrap();
        let reference = std::env::var("PIC_TEST_EDIT_REFERENCE")
            .unwrap_or_else(|_| path.to_string_lossy().into_owned());
        let window = adw::Window::new();
        window.set_default_size(1300, 1000);
        let photo: crate::photo_object::PhotoObject = glib::Object::new();
        photo.set_path(reference);
        photo.set_width(300);
        photo.set_height(200);
        photo.set_edit_recipe("v=1|contrast=0.3|exposure=0.5|crop=0.1,0.1,0.9,0.9".to_string());
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let faded = EditRecipe::decode("v=1|filter=kodachrome|bw=0|sat=-0.6");
        let style = crate::edit::presets::style_of(&faded, false);
        crate::db::add_edit_preset(&connection, "Faded film", &style, false).unwrap();
        let lightroom = br#"<rdf:RDF><rdf:Description crs:Contrast2012="-70"/></rdf:RDF>"#;
        let files = [("From Lightroom.xmp".to_owned(), Some(lightroom.to_vec()))];
        crate::edit::presets::import_lightroom(&connection, &files).unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let editor = build(
            window.upcast_ref::<gtk::Window>(),
            connection.clone(),
            photo,
            Rc::new(|| {}),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
        );
        window.set_content(Some(&editor.root));
        window.present();
        editor.tools[1].set_active(true);
        let wait_for = |what: &str, ready: &dyn Fn() -> bool| {
            for _ in 0..400 {
                settle_gtk();
                if ready() {
                    return;
                }
            }
            panic!("{what}");
        };
        let button = |text: &str| {
            descendants(&editor.root)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
                .find(|button| button.label().as_deref() == Some(text))
                .unwrap_or_else(|| panic!("no button {text}"))
        };
        let tile = |name: &str| {
            descendants(&editor.root)
                .into_iter()
                .filter(|widget| widget.has_css_class("filter-tile"))
                .find(|widget| widget.tooltip_text().as_deref() == Some(name))
                .and_downcast::<gtk::ToggleButton>()
        };
        settle_gtk();
        assert!(!tile("Faded film").unwrap().is_active());

        button("Save as preset…").emit_clicked();
        settle_gtk();
        let dialog = window
            .visible_dialog()
            .and_downcast::<adw::AlertDialog>()
            .expect("asks for a name");
        let entry = descendants(&dialog)
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk::Entry>().ok())
            .unwrap();
        assert!(!dialog.is_response_enabled("confirm"), "no name yet");
        entry.set_text("faded FILM");
        assert!(!dialog.is_response_enabled("confirm"), "the name is in use");
        entry.set_text("Studio portrait");
        assert!(dialog.is_response_enabled("confirm"));
        descendants(&dialog)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
            .find(|button| button.label().as_deref() == Some("Save"))
            .unwrap()
            .emit_clicked();
        settle_gtk();
        let saved = crate::db::edit_presets(&connection.borrow()).unwrap();
        assert_eq!(saved.len(), 3);
        assert!(!saved[2].with_light && !saved[2].recipe.contains("exposure=0.5"));
        assert!(tile("Studio portrait").unwrap().is_active(), "marked");

        let drawn = |name: &str| {
            descendants(&tile(name).unwrap())
                .into_iter()
                .find_map(|widget| widget.downcast::<gtk::Picture>().ok())
                .is_some_and(|picture| picture.paintable().is_some())
        };
        wait_for("every tile shows the photo", &|| {
            ["Studio portrait", "Faded film", "From Lightroom", "Original", "Solarize"]
                .into_iter()
                .all(drawn)
        });
        let grid = |name: &str| tile(name).unwrap().ancestor(gtk::FlowBox::static_type());
        assert_eq!(grid("Studio portrait"), grid("Faded film"));
        assert_ne!(grid("From Lightroom"), grid("Faded film"), "its own section");
        settle_gtk();
        let widths = ["Studio portrait", "Wow"].map(|name| tile(name).unwrap().width());
        assert_eq!(widths[0], widths[1], "as large as a built-in filter");

        let contrast = || {
            descendants(&editor.root)
                .into_iter()
                .filter(|widget| widget.has_css_class("edit-adjustment-row"))
                .find(|row| {
                    descendants(row).iter().any(|part| {
                        part.downcast_ref::<gtk::Label>()
                            .is_some_and(|label| label.text() == "Contrast")
                    })
                })
                .and_then(|row| {
                    descendants(&row)
                        .into_iter()
                        .find_map(|part| part.downcast::<gtk::Scale>().ok())
                })
                .unwrap()
                .value() as f32
        };
        assert_eq!(contrast(), 0.3);
        tile("Faded film").unwrap().emit_clicked();
        settle_gtk();
        assert_eq!(contrast(), 0.0, "the sliders follow");
        assert!(tile("Faded film").unwrap().is_active());
        assert!(!tile("Studio portrait").unwrap().is_active());
        if let Ok(shot) = std::env::var("PIC_PRESETS_SHOT") {
            for _ in 0..40 {
                settle_gtk();
            }
            let snapshot = gtk::Snapshot::new();
            let (width, height) = (window.width(), window.height());
            gtk::WidgetPaintable::new(Some(&window)).snapshot(
                &snapshot,
                f64::from(width),
                f64::from(height),
            );
            let renderer = window.renderer().unwrap();
            renderer
                .render_texture(snapshot.to_node().unwrap(), None)
                .save_to_png(shot)
                .unwrap();
        }
        // The look of the preset is the one marked, also after Undo.
        let marked = || {
            ["Original", "Kodachrome", "B&W", "Sepia"]
                .into_iter()
                .filter(|name| tile(name).unwrap().is_active())
                .collect::<Vec<_>>()
        };
        assert_eq!(marked(), ["Kodachrome"]);
        tile("B&W").unwrap().emit_clicked();
        settle_gtk();
        assert_eq!(marked(), ["B&W"]);
        assert!(!tile("Faded film").unwrap().is_active());
        tile("B&W").unwrap().emit_clicked();
        settle_gtk();
        assert_eq!(marked(), ["Original"], "a second click takes it off");
        for expected in ["B&W", "Kodachrome"] {
            editor.undo_button().emit_clicked();
            settle_gtk();
            assert_eq!(marked(), [expected]);
        }
        assert!(tile("Faded film").unwrap().is_active());

        editor.undo_button().emit_clicked();
        settle_gtk();
        assert_eq!(contrast(), 0.3, "one Undo step");
        assert!(tile("Studio portrait").unwrap().is_active());
        assert!(!editor.undo_button().is_sensitive());
        std::fs::remove_file(path).unwrap();
    }

    /// Wide and narrow, for a RAW photo, in a library with settings of the
    /// panel before it had tabs. The open tab and view are remembered.
    #[test]
    #[ignore = "requires a display"]
    fn tab_follows_the_order_of_each_tools_tab() {
        adw::init().unwrap();
        crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        for (key, value) in [
            ("editor-curve-place", "bottom"),
            ("editor-histogram", "false"),
            ("editor-light-view", "curve"),
            ("editor-section-presence", "closed"),
            ("editor-section-curve", "closed"),
            ("editor-section-colour", "closed"),
            ("editor-section-mixer", "closed"),
            ("editor-tools-tab", "a tab of a later version"),
        ] {
            crate::db::set_setting(&connection, key, value).unwrap();
        }
        let connection = Rc::new(RefCell::new(connection));
        let window = gtk::Window::new();
        window.set_default_size(1300, 1000);
        let faders = [
            "Blacks", "Shadows", "Exposure", "Highlights", "Whites", "Contrast", "Fill Light",
        ];
        let adjust = [
            "Warmth", "Tint", "Vibrance", "Saturation", "Hue", "Saturation", "Luminance",
        ];
        let grading = ["Strength", "Balance"];
        let detail = [
            "Texture", "Clarity", "Dehaze", "Sharpen", "Noise", "Colour Noise", "RAW Noise",
            "Vignette", "Grain",
        ];
        // A tab's title is over the middle of its line, with a count or not.
        let titles_are_centred = |panel: &gtk::Box| {
            for tab in descendants(panel)
                .iter()
                .filter(|widget| widget.has_css_class("tools-tab"))
            {
                let title = descendants(tab)
                    .into_iter()
                    .find(|part| part.is::<gtk::Label>())
                    .unwrap();
                let at = title.compute_bounds(tab).unwrap();
                let off = at.x() + at.width() / 2.0 - tab.width() as f32 / 2.0;
                assert!(off.abs() <= 1.5, "a title is {off} px off");
            }
        };
        for (step, expected) in [&faders[..], &adjust, &grading, &detail]
            .into_iter()
            .enumerate()
        {
            let photo: crate::photo_object::PhotoObject = glib::Object::new();
            photo.set_path("missing.nef");
            photo.set_edit_recipe("v=1|rawproc=2|exposure=1|temp=0.1".to_string());
            let editor = build(
                &window,
                connection.clone(),
                photo,
                Rc::new(|| {}),
                Rc::new(|_| {}),
                Rc::new(|_| {}),
            );
            window.set_child(Some(&editor.root));
            window.present();
            let panel = descendants(&editor.root)
                .into_iter()
                .find(|widget| widget.has_css_class("pic-editor-panel") && widget.is_mapped())
                .and_downcast::<gtk::Box>()
                .unwrap();
            for width in [360, 100] {
                editor.panes.set_position(width);
                for _ in 0..10 {
                    settle_gtk();
                }
                titles_are_centred(&panel);
                let seen = seen_in(&panel, tools_row_name);
                assert_eq!(seen, expected, "seen, step {step}, width {width}");
                gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
                let mut tabbed = Vec::new();
                for _ in 0..200 {
                    if !panel.child_focus(gtk::DirectionType::TabForward) {
                        break;
                    }
                    let focus = gtk::prelude::GtkWindowExt::focus(&window).unwrap();
                    tabbed.extend(tools_row_name(&focus));
                }
                assert_eq!(tabbed, expected, "Tab, step {step}, width {width}");
            }
            // The next editor opens where this one is left.
            match step {
                0 => click_tools(&editor, "tools-tabs", "Colour"),
                1 => click_tools(&editor, "editor-segments", "Grading"),
                2 => click_tools(&editor, "tools-tabs", "Detail"),
                _ => {}
            }
        }
    }

    #[test]
    #[ignore = "requires a display"]
    fn tools_sections_show_the_saved_edit_and_reset_clears_it() {
        adw::init().unwrap();
        crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
        let window = gtk::Window::new();
        window.set_default_size(1300, 1400);
        let photo: crate::photo_object::PhotoObject = glib::Object::new();
        photo.set_edit_recipe(
            "v=1|exposure=1|contrast=0.02|highlights=0.04|shadows=0.06|whites=0.08|blacks=0.1\
             |fill=0.12|sat=0.14|vibrance=0.16|temp=0.18|tint=0.2|sharpen=0.22|smooth=0.24\
             |clarity=0.26|grain=0.28|vignette=0.3|colournoise=0.32|texture=0.34|dehaze=0.36\
             |mixer=0.1,-0.2,0.3;0,0,0;0,0,0;0,0,0;0,0,0;0,0.4,0;0,0,0;0,0,0\
             |grade=tri;0.42;0.44;270,1;30,0.67;150,0.78"
                .to_string(),
        );
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let editor = build(
            &window,
            Rc::new(RefCell::new(connection)),
            photo,
            Rc::new(|| {}),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
        );
        window.set_child(Some(&editor.root));
        window.present();
        for _ in 0..10 {
            settle_gtk();
        }
        // Headings and slider rows, read from the top of the panel down.
        let shown = || {
            seen_in(&editor.root, |widget| {
                let name = tools_row_name(widget)?;
                Some(match widget.downcast_ref::<gtk::Scale>() {
                    Some(scale) => format!("{name} {:.2}", scale.value()),
                    None => name,
                })
            })
        };
        let light = [
            "Blacks 0.10",
            "Shadows 0.06",
            "Exposure 1.00",
            "Highlights 0.04",
            "Whites 0.08",
            "Contrast 0.02",
            "Fill Light 0.12",
        ];
        let colour = [
            "Warmth 0.18",
            "Tint 0.20",
            "Vibrance 0.16",
            "Saturation 0.14",
            "Hue 0.10",
            "Saturation -0.20",
            "Luminance 0.30",
        ];
        let grading = ["Strength 0.42", "Balance 0.44"];
        let detail = [
            "Texture 0.34",
            "Clarity 0.26",
            "Dehaze 0.36",
            "Sharpen 0.22",
            "Noise 0.24",
            "Colour Noise 0.32",
            "Vignette 0.30",
            "Grain 0.28",
        ];
        let button = |text: &str| {
            descendants(&editor.root)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
                .find(|button| button.label().as_deref() == Some(text))
                .unwrap_or_else(|| panic!("no button {text}"))
        };
        let counts = || {
            descendants(&editor.root)
                .into_iter()
                .filter(|widget| widget.has_css_class("tools-tab-count"))
                .map(|widget| widget.downcast::<gtk::Label>().unwrap().text().to_string())
                .collect::<Vec<_>>()
        };
        // The Colour screens with a dot: they hold changes.
        let marked = || {
            descendants(&editor.root)
                .into_iter()
                .filter(|widget| widget.has_css_class("has-changes"))
                .filter_map(|widget| widget.downcast::<gtk::ToggleButton>().ok())
                .map(|button| button.label().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        // A two-sided slider is filled from its middle to its handle.
        let filled_to = |percent: &str| {
            descendants(&editor.root)
                .iter()
                .any(|widget| widget.has_css_class(&format!("fill-to-{percent}")))
        };
        assert!(filled_to("75"), "Exposure +1 of 2");
        // Colour: four sliders, two colours of the mixer, the grading.
        assert_eq!(counts(), ["7", "7", "8"]);
        for (at, (tab, rows)) in [
            ("Light", &light[..]),
            ("Colour", &colour[..]),
            ("Detail", &detail[..]),
        ]
        .into_iter()
        .enumerate()
        {
            click_tools(&editor, "tools-tabs", tab);
            assert_eq!(shown(), rows, "{tab}");
            if tab == "Colour" {
                assert_eq!(marked(), ["Adjust", "Grading"]);
                click_tools(&editor, "editor-segments", "Grading");
                assert_eq!(shown(), grading);
                click_tools(&editor, "editor-segments", "Adjust");
            }
            let reset = button(&format!("Reset {}", tab.to_lowercase()));
            reset.emit_clicked();
            settle_gtk();
            let zero = shown();
            assert!(
                zero.iter().all(|row| !row.contains('.') || row.ends_with(" 0.00")),
                "{zero:?}"
            );
            let mut left = ["7", "7", "8"];
            left[at] = "";
            assert_eq!(counts(), left, "only {tab}");
            assert!(!reset.is_sensitive());
            assert_eq!(marked().is_empty(), tab == "Colour", "both screens reset");
            editor.undo_button().emit_clicked();
            settle_gtk();
            assert_eq!(shown(), rows, "{tab}: one Undo step");
            assert!(reset.is_sensitive());
        }

        // Each section's arrow resets its own rows, in one Undo step.
        let arrow = |name: &str| {
            descendants(&editor.root)
                .into_iter()
                .filter(|widget| widget.has_css_class("editor-section-reset"))
                .find(|widget| widget.tooltip_text().as_deref() == Some(name))
                .and_downcast::<gtk::Button>()
                .unwrap_or_else(|| panic!("no arrow {name}"))
        };
        for (tab, name, rows) in [
            ("Colour", "Reset white balance", 0..2),
            ("Colour", "Reset strength of colour", 2..4),
            ("Colour", "Reset colour mixer", 4..7),
            ("Colour", "Reset colour grading", 0..2),
            ("Detail", "Reset presence", 0..3),
            ("Detail", "Reset sharpen and noise", 3..6),
            ("Detail", "Reset effects", 6..8),
        ] {
            click_tools(&editor, "tools-tabs", tab);
            let grading = name == "Reset colour grading";
            let screen = if grading { "Grading" } else { "Adjust" };
            click_tools(&editor, "editor-segments", screen);
            let before = shown();
            let arrow = arrow(name);
            assert!(arrow.is_visible(), "{name}");
            arrow.emit_clicked();
            settle_gtk();
            for (at, row) in shown().iter().enumerate() {
                if rows.contains(&at) {
                    assert!(row.ends_with(" 0.00"), "{name}: {row}");
                } else {
                    assert_eq!(*row, before[at], "{name}");
                }
            }
            assert!(!arrow.is_visible(), "{name}: done");
            editor.undo_button().emit_clicked();
            settle_gtk();
            assert_eq!(shown(), before, "{name}: one Undo step");
            assert!(arrow.is_visible());
        }

        click_tools(&editor, "tools-tabs", "Colour");
        click_tools(&editor, "editor-segments", "Adjust");
        let blue = descendants(&editor.root)
            .into_iter()
            .find(|widget| widget.has_css_class("mixer-blue"))
            .and_downcast::<gtk::Button>()
            .unwrap();
        blue.emit_clicked();
        let mixer: Vec<_> = shown().into_iter().skip(4).take(3).collect();
        assert_eq!(mixer, ["Hue 0.00", "Saturation 0.40", "Luminance 0.00"]);
        assert!(descendants(&editor.root)
            .iter()
            .filter_map(|widget| widget.downcast_ref::<gtk::Label>())
            .any(|label| label.text() == "Blues"));
        // The dots under red, which stays changed, and blue.
        let dots = || {
            ["mixer-red", "mixer-blue"].map(|class| {
                let all = descendants(&editor.root);
                let swatch = all.iter().find(|widget| widget.has_css_class(class));
                swatch.unwrap().next_sibling().unwrap().opacity()
            })
        };
        assert_eq!(dots(), [1.0, 1.0]);
        button("Reset blues").emit_clicked();
        assert_eq!(dots(), [1.0, 0.0]);
        assert!(!button("Reset blues").is_sensitive());
        editor.undo_button().emit_clicked();
        assert_eq!(dots(), [1.0, 1.0], "one Undo step");
        arrow("Reset colour mixer").emit_clicked();
        assert_eq!(dots(), [0.0, 0.0]);
        button("Reset adjustments").emit_clicked();
        settle_gtk();
        assert_eq!(counts(), ["", "", ""]);
    }

    /// Choose a shape and turn it on the wheel in a real editor.
    /// With `PIC_GRADING_SHOT` set, saves a picture of the window there.
    #[test]
    #[ignore = "requires a display"]
    fn a_grading_shape_turns_in_one_undo_step_and_the_sliders_follow() {
        use super::super::colour_grading::{ColourGrading, Harmony};
        adw::init().unwrap();
        crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
        let path = std::env::temp_dir().join(format!("pic-grading-{}.png", std::process::id()));
        image::RgbImage::from_pixel(300, 200, image::Rgb([90, 90, 90]))
            .save(&path)
            .unwrap();
        let reference = std::env::var("PIC_TEST_EDIT_REFERENCE")
            .unwrap_or_else(|_| path.to_string_lossy().into_owned());
        let (width, height) = image::image_dimensions(&reference).unwrap();
        let window = gtk::Window::new();
        window.set_default_size(1300, 1000);
        let photo: crate::photo_object::PhotoObject = glib::Object::new();
        photo.set_path(reference);
        photo.set_width(i64::from(width));
        photo.set_height(i64::from(height));
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let editor = build(
            &window,
            Rc::new(RefCell::new(connection)),
            photo,
            Rc::new(|| {}),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
        );
        window.set_child(Some(&editor.root));
        window.present();
        let wait = || {
            for _ in 0..40 {
                settle_gtk();
            }
        };
        wait();
        click_tools(&editor, "tools-tabs", "Colour");
        click_tools(&editor, "editor-segments", "Grading");
        wait();
        let widgets = descendants(&editor.root);
        let wheel = widgets
            .iter()
            .find(|widget| widget.has_css_class("editor-grade-wheel"))
            .and_then(|widget| widget.clone().downcast::<gtk::DrawingArea>().ok())
            .unwrap();
        let shapes: Vec<gtk::ToggleButton> = widgets
            .iter()
            .filter(|widget| widget.has_css_class("grade-shape"))
            .filter_map(|widget| widget.clone().downcast().ok())
            .collect();
        let active = || shapes.iter().map(|shape| shape.is_active()).collect::<Vec<_>>();
        let sliders = || {
            let section = wheel.parent().unwrap();
            descendants(&section)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk::Scale>().ok())
                .map(|scale| (scale.value() * 100.0).round() / 100.0)
                .collect::<Vec<_>>()
        };
        assert_eq!((active(), sliders()), (vec![false; 5], vec![0.0, 0.0]));

        shapes[1].emit_clicked();
        assert_eq!(active(), [false, true, false, false, false]);
        assert_eq!(sliders(), [0.25, 0.0]);

        // The shadows' dot, from where Y puts it to the left, half way out.
        let mut grade = ColourGrading::default();
        grade.choose(Harmony::SplitComplementary);
        let drag = (0..)
            .map_while(|i| wheel.observe_controllers().item(i))
            .find_map(|item| item.downcast::<gtk::GestureDrag>().ok())
            .unwrap();
        let place = GradeWheel::of(wheel.width(), wheel.height());
        let from = place.to_widget(grade.shown()[0]);
        let to = (place.centre.0 - place.radius * 0.5, place.centre.1);
        // Taken a little off its centre: it must not jump.
        drag.emit_by_name::<()>("drag-begin", &[&(from.0 + 4.0), &(from.1 - 3.0)]);
        assert_eq!(sliders(), [0.25, 0.0], "a press alone");
        for step in 1..=4 {
            let part = f64::from(step) / 4.0;
            let (dx, dy) = ((to.0 - from.0) * part, (to.1 - from.1) * part);
            drag.emit_by_name::<()>("drag-update", &[&dx, &dy]);
        }
        drag.emit_by_name::<()>("drag-end", &[&0.0f64, &0.0f64]);
        assert_eq!(sliders(), [0.5, 0.0]);
        if let Ok(shot) = std::env::var("PIC_GRADING_SHOT") {
            let mut parent = wheel.parent();
            while let Some(widget) = parent {
                if let Ok(scroll) = widget.clone().downcast::<gtk::ScrolledWindow>() {
                    let point = gtk::graphene::Point::new(0.0, -210.0);
                    let at = wheel.compute_point(&scroll, &point).unwrap().y();
                    scroll.vadjustment().set_value(f64::from(at));
                    break;
                }
                parent = widget.parent();
            }
            (0..4).for_each(|_| wait());
            let snapshot = gtk::Snapshot::new();
            gtk::WidgetPaintable::new(Some(&window)).snapshot(
                &snapshot,
                f64::from(window.width()),
                f64::from(window.height()),
            );
            window
                .renderer()
                .unwrap()
                .render_texture(snapshot.to_node().unwrap(), None)
                .save_to_png(shot)
                .unwrap();
        }
        editor.undo_button().emit_clicked();
        assert_eq!(sliders(), [0.25, 0.0], "the whole drag is one Undo step");
        // The chosen shape again clears it; Undo brings it back.
        shapes[1].emit_clicked();
        assert_eq!((active(), sliders()), (vec![false; 5], vec![0.0, 0.0]));
        editor.undo_button().emit_clicked();
        assert_eq!(active(), [false, true, false, false, false]);
        assert_eq!(sliders(), [0.25, 0.0]);
        editor.undo_button().emit_clicked();
        assert_eq!((active(), sliders()), (vec![false; 5], vec![0.0, 0.0]));
        assert!(!editor.undo_button().is_sensitive());
        std::fs::remove_file(path).unwrap();
    }

    /// Click a colour and move its sliders in a real editor: the photo on
    /// screen changes, in one Undo step each, and other colours stay.
    /// `PIC_EDIT_RENDERER=gpu` runs it on the GPU canvas.
    #[test]
    #[ignore = "requires a display"]
    fn the_colour_mixer_changes_the_photo_on_screen() {
        adw::init().unwrap();
        crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
        let file = std::env::temp_dir().join(format!("pic-mixer-{}.png", std::process::id()));
        // Sky above, leaves below.
        image::RgbImage::from_fn(600, 400, |_, y| {
            image::Rgb(if y < 200 { [90, 130, 210] } else { [80, 140, 60] })
        })
        .save(&file)
        .unwrap();
        let photo: crate::photo_object::PhotoObject = glib::Object::new();
        photo.set_path(file.to_string_lossy().into_owned());
        photo.set_width(600_i64);
        photo.set_height(400_i64);
        let window = gtk::Window::new();
        window.set_default_size(1500, 1000);
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let editor = build(
            &window,
            Rc::new(RefCell::new(connection)),
            photo,
            Rc::new(|| {}),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
        );
        window.set_child(Some(&editor.root));
        window.present();
        let wait = || {
            let until = std::time::Instant::now() + Duration::from_millis(1500);
            while std::time::Instant::now() < until {
                settle_gtk();
            }
        };
        wait();
        assert!(editor.preview_ready());
        // The colours at a quarter and three quarters of the photo's height.
        let shown = || -> [[u8; 3]; 2] {
            let gpu = editor.gpu_canvas.as_ref().filter(|gpu| {
                gpu.widget().is_visible() && gpu.has_presented_frame()
            });
            let (pixels, width, height, up) = if let Some(gpu) = gpu {
                gpu.request_readback();
                let pixels = loop {
                    settle_gtk();
                    if let Some(pixels) = gpu.take_readback() {
                        break pixels;
                    }
                };
                let area = gpu.widget();
                (pixels, area.width() as usize, area.height() as usize, true)
            } else {
                let texture = editor.picture.paintable().unwrap();
                let texture = texture.downcast::<gtk::gdk::Texture>().unwrap();
                let (width, height) = (texture.width() as usize, texture.height() as usize);
                let mut pixels = vec![0; width * height * 4];
                texture.download(&mut pixels, width * 4);
                (pixels, width, height, false)
            };
            let at = |row: usize| {
                let at = (row * width + width / 2) * 4;
                // A download is BGRA, a readback RGBA from the bottom up.
                let p = &pixels[at..at + 3];
                if up { [p[0], p[1], p[2]] } else { [p[2], p[1], p[0]] }
            };
            let (above, below) = (height * 2 / 5, height * 3 / 5);
            if up { [at(below), at(above)] } else { [at(above), at(below)] }
        };
        let [sky, leaf] = shown();
        eprintln!("mixer: sky {sky:?} leaf {leaf:?} gpu={}", editor.gpu_canvas.is_some());
        let widgets = descendants(&editor.root);
        let swatch = |class: &str| {
            widgets
                .iter()
                .find(|widget| widget.has_css_class(class))
                .and_then(|widget| widget.clone().downcast::<gtk::Button>().ok())
                .unwrap()
        };
        let section = swatch("mixer-blue")
            .ancestor(gtk::Box::static_type())
            .and_then(|cell| cell.parent()?.parent())
            .unwrap();
        let scales: Vec<gtk::Scale> = descendants(&section)
            .into_iter()
            .filter_map(|widget| widget.downcast().ok())
            .take(3) // Below them are those of the neutrals.
            .collect();

        // Pick from the photo: a click chooses its colour, a drag does not.
        let pick = widgets
            .iter()
            .find(|widget| widget.has_css_class("mixer-pick"))
            .and_then(|widget| widget.clone().downcast::<gtk::ToggleButton>().ok())
            .unwrap();
        let canvas = editor
            .picture
            .ancestor(gtk::ScrolledWindow::static_type())
            .unwrap();
        let controllers = canvas.observe_controllers();
        let pan = (0..controllers.n_items())
            .filter_map(|i| controllers.item(i).and_downcast::<gtk::GestureDrag>())
            .find(|drag| {
                drag.button() == 1 && drag.propagation_phase() == gtk::PropagationPhase::Capture
            })
            .unwrap();
        let press = |part: f64, moved: f64| {
            let x = f64::from(canvas.width()) / 2.0;
            let y = f64::from(canvas.height()) * part;
            pan.emit_by_name::<()>("drag-begin", &[&x, &y]);
            pan.emit_by_name::<()>("drag-end", &[&moved, &0.0f64]);
            wait();
        };
        let chosen = |class: &str| swatch(class).has_css_class("swatch-selected");
        press(0.4, 0.0);
        assert!(chosen("mixer-red"), "not picking yet");
        pick.set_active(true);
        let loupe = widgets
            .iter()
            .find_map(|widget| widget.downcast_ref::<ColourLoupe>())
            .unwrap();
        let motion = (0..controllers.n_items())
            .filter_map(|i| controllers.item(i).and_downcast::<gtk::EventControllerMotion>())
            .find(|motion| motion.propagation_phase() == gtk::PropagationPhase::Capture)
            .unwrap();
        let white = widgets
            .iter()
            .filter(|widget| widget.has_css_class("editor-pick-button"))
            .find_map(|widget| widget.clone().downcast::<gtk::ToggleButton>().ok())
            .unwrap();
        let hover = |part: f64| {
            let x = f64::from(canvas.width()) / 2.0;
            let y = f64::from(canvas.height()) * part;
            motion.emit_by_name::<()>("motion", &[&x, &y]);
            wait();
            loupe.shown()
        };
        assert_eq!(hover(0.4).as_deref(), Some("Blues"));
        assert_eq!(hover(0.6).as_deref(), Some("Greens"));
        assert_eq!(hover(0.001), None, "beside the photo");
        assert!(chosen("mixer-red"), "passing by chooses nothing");
        press(0.4, 0.0);
        assert!(chosen("mixer-blue"), "the sky");
        press(0.6, 40.0);
        assert!(chosen("mixer-blue"), "a drag pans");
        press(0.6, 0.0);
        assert!(chosen("mixer-green"), "the leaves");
        let dot = widgets
            .iter()
            .find(|widget| widget.has_css_class("mixer-picked"))
            .unwrap();
        assert!(dot.is_visible(), "the picked green");
        let blue = widgets
            .iter()
            .find(|widget| widget.has_css_class("mixer-blue"))
            .and_then(|widget| widget.downcast_ref::<gtk::Button>())
            .unwrap();
        blue.emit_clicked();
        assert!(!dot.is_visible(), "the standard blue");
        assert!(pick.is_active(), "stays on for the next colour");
        (editor.escape_action_handle())();
        assert!(!pick.is_active(), "Escape ends it");
        assert_eq!(loupe.shown(), None);

        // White balance: one picker at a time, and one Undo step.
        pick.set_active(true);
        white.set_active(true);
        assert!(!pick.is_active() && white.is_active());
        assert_eq!(hover(0.6).as_deref(), Some("R 31  G 55  B 24"));
        press(0.6, 0.0);
        let [_, corrected] = shown();
        assert!(
            corrected[1].abs_diff(corrected[0]) < leaf[1].abs_diff(leaf[0]),
            "less green: {corrected:?}"
        );
        editor.undo_button().emit_clicked();
        wait();
        assert_eq!(shown(), [sky, leaf]);
        assert!(!editor.undo_button().is_sensitive(), "one step");
        white.set_active(false);

        swatch("mixer-blue").emit_clicked();
        for scale in &scales {
            scale.set_value(-1.0);
            wait();
            let [new_sky, new_leaf] = shown();
            eprintln!("mixer: sky {new_sky:?} leaf {new_leaf:?}");
            let moved = (0..3).map(|i| new_sky[i].abs_diff(sky[i])).max().unwrap();
            assert!(moved >= 15, "the sky changes: {sky:?} {new_sky:?}");
            assert_eq!(new_leaf, leaf, "the leaves stay");
            scale.set_value(0.0);
            wait();
            assert_eq!(shown()[0], sky);
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn auto_strength_shows_only_while_the_edit_has_a_raw_auto() {
        gtk::init().unwrap();
        let parent = gtk::Window::new();
        let photo: crate::photo_object::PhotoObject = glib::Object::new();
        photo.set_path(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/screenshots/rc/photo wall sidebar hidden.jpg"
            )
            .to_string(),
        );
        photo.set_edit_recipe("v=1|rawproc=2|area=1,0.6,0.4,1.2,1.3,0.03,0.12".to_string());
        let editor = build(
            &parent,
            Rc::new(RefCell::new(Connection::open_in_memory().unwrap())),
            photo,
            Rc::new(|| {}),
            Rc::new(|_| {}),
            Rc::new(|_| {}),
        );
        parent.set_child(Some(&editor.root));
        parent.present();
        settle_gtk();
        let widgets = descendants(&editor.root);
        // Its slider and the row around it, which is what hides.
        let strength = |name: &str| {
            let label = widgets
                .iter()
                .filter_map(|widget| widget.clone().downcast::<gtk::Label>().ok())
                .find(|label| label.text() == name)
                .unwrap();
            std::iter::successors(label.parent(), |widget| widget.parent())
                .find_map(|row| {
                    let scale = descendants(&row)
                        .into_iter()
                        .find_map(|child| child.downcast::<gtk::Scale>().ok())?;
                    Some((scale, row))
                })
                .unwrap()
        };
        let (in_filters, in_tools) = (strength("Auto strength"), strength("Auto, area by area"));
        let shown = || {
            [&in_filters, &in_tools]
                .map(|(_, row)| row.get_visible() && row.parent().unwrap().get_visible())
        };
        let values = || [&in_filters, &in_tools].map(|(scale, _)| scale.value().round());
        assert_eq!(shown(), [true, true]);
        assert_eq!(values(), [60.0, 60.0]);
        in_tools.0.set_value(30.0);
        assert_eq!(values(), [30.0, 30.0], "Filters follows Tools");
        in_filters.0.set_value(80.0);
        assert_eq!(values(), [80.0, 80.0], "Tools follows Filters");
        for before in [30.0, 60.0] {
            editor.undo_button().emit_clicked();
            settle_gtk();
            assert_eq!(values(), [before, before], "one Undo step each");
        }
        // At 60%, beside the sliders, which stay at 0.
        let auto = |class: &str| {
            widgets
                .iter()
                .filter(|widget| widget.has_css_class(class) && widget.has_css_class("editor-auto"))
                .filter_map(|widget| widget.downcast_ref::<gtk::Label>())
                .filter(|label| label.get_visible())
                .map(|label| label.text().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            auto("fader-auto"),
            ["2%", "+0.7", "+0.2", "\u{2212}0.8", "\u{2013}"]
        );
        assert_eq!(auto("tools-caption"), ["Auto, area by area: Detail +7%"]);
        assert!(widgets
            .iter()
            .filter(|widget| widget.has_css_class("tools-tab-count"))
            .all(|widget| widget.downcast_ref::<gtk::Label>().unwrap().text() == ""));
        widgets
            .iter()
            .filter_map(|widget| widget.clone().downcast::<gtk::Button>().ok())
            .find(|button| button.label().as_deref() == Some("Reset adjustments"))
            .unwrap()
            .emit_clicked();
        settle_gtk();
        assert_eq!(shown(), [false, false]);
        assert!(auto("fader-auto").is_empty() && auto("tools-caption").is_empty());
        assert!(!widgets
            .iter()
            .find(|widget| widget.has_css_class("legend-auto"))
            .unwrap()
            .parent()
            .unwrap()
            .get_visible());
    }

    #[test]
    fn fit_anchor_uses_letterboxed_photo_rectangle() {
        let rect = fit_photo_rect(400.0, 400.0, 1000.0, 800.0);
        assert_eq!(rect, (0.0, 40.0, 400.0, 320.0));
        let normalized =
            normalized_image_point(200.0, 160.0, rect.0, rect.1, rect.2, rect.3, 0.0, 0.0)
                .expect("cursor is over photo");
        let target = (
            normalized_scroll_target(normalized.0, 200.0, 400.0, 1000.0),
            normalized_scroll_target(normalized.1, 160.0, 400.0, 800.0),
        );
        assert!((target.0 - 300.0).abs() < 0.001);
        assert!((target.1 - 140.0).abs() < 0.001);
    }

    #[test]
    fn fit_anchor_returns_none_when_pointer_is_in_margin() {
        assert!(normalized_image_point(10.0, 10.0, 0.0, 40.0, 400.0, 320.0, 0.0, 0.0).is_none());
    }

    #[test]
    fn zoom_anchor_keeps_centered_image_point_under_pointer() {
        let target = anchored_scroll_target(0.0, 500.0, 1000.0, 800.0, 1200.0);
        assert!((target - 100.0).abs() < 0.001);
    }

    #[test]
    fn zoom_anchor_preserves_off_center_scrolled_point() {
        let target = anchored_scroll_target(250.0, 125.0, 500.0, 1000.0, 2000.0);
        assert!((target - 625.0).abs() < 0.001);
    }

    #[test]
    fn zoom_anchor_handles_zooming_out_to_content_smaller_than_viewport() {
        let target = anchored_scroll_target(250.0, 250.0, 500.0, 1000.0, 400.0);
        assert!((target - 0.0).abs() < 0.001);
    }

    #[test]
    fn one_to_one_anchor_preserves_cursor_image_point() {
        let target = one_to_one_scroll_target(0.0, 400.0, 1000.0, 800.0, 4000.0, true);
        assert!((target - 1100.0).abs() < 0.001);
    }

    #[test]
    fn one_to_one_without_image_pointer_centers_native_image() {
        let target = one_to_one_scroll_target(0.0, 0.0, 1000.0, 800.0, 4000.0, false);
        assert!((target - 1500.0).abs() < 0.001);
    }

    #[test]
    fn pointer_must_be_over_centered_image_to_anchor_one_to_one() {
        assert!(!pointer_over_content(50.0, 1000.0, 800.0));
        assert!(pointer_over_content(100.0, 1000.0, 800.0));
        assert!(pointer_over_content(900.0, 1000.0, 800.0));
        assert!(!pointer_over_content(950.0, 1000.0, 800.0));
    }
}

/// The opening stand-in. GtkPicture snaps its image to whole pixels, but the
/// GPU canvas draws the photo at the exact fractional Fit rectangle, so a
/// Picture stand-in sat up to a pixel off and the photo visibly shifted when
/// it faded out. This draws the stand-in at the same rectangle as the canvas.
mod standin_view {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use glib::subclass::prelude::*;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use gtk4 as gtk;

    #[derive(Default)]
    pub struct StandinView {
        pub(super) paintable: RefCell<Option<gtk::gdk::Paintable>>,
        /// The editor's display dimensions once its preview is known.
        pub(super) preview_dimensions: RefCell<Option<Rc<Cell<(i32, i32)>>>>,
        /// Expected display dimensions until then (source size, library
        /// rotation and crop).
        pub(super) expected_dimensions: Cell<(f64, f64)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StandinView {
        const NAME: &'static str = "PicEditStandinView";
        type Type = super::StandinView;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for StandinView {}

    impl WidgetImpl for StandinView {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(paintable) = self.paintable.borrow().clone() else {
                return;
            };
            let widget = self.obj();
            let known = self
                .preview_dimensions
                .borrow()
                .as_ref()
                .map(|dimensions| dimensions.get())
                .filter(|&(width, height)| width > 1 && height > 1);
            let (image_w, image_h) = known
                .map(|(width, height)| (width as f64, height as f64))
                .unwrap_or_else(|| self.expected_dimensions.get());
            let (x, y, width, height) = super::contained_rect(
                widget.width() as f64,
                widget.height() as f64,
                image_w,
                image_h,
            );
            snapshot.save();
            snapshot.translate(&gtk::graphene::Point::new(x as f32, y as f32));
            paintable.snapshot(snapshot, width, height);
            snapshot.restore();
        }
    }
}

glib::wrapper! {
    pub struct StandinView(ObjectSubclass<standin_view::StandinView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl StandinView {
    fn imp(&self) -> &standin_view::StandinView {
        glib::subclass::prelude::ObjectSubclassIsExt::imp(self)
    }

    fn new(preview_dimensions: Rc<Cell<(i32, i32)>>, expected: (f64, f64)) -> Self {
        let view: Self = glib::Object::new();
        view.imp()
            .preview_dimensions
            .replace(Some(preview_dimensions));
        view.imp().expected_dimensions.set(expected);
        view
    }

    fn set_paintable(&self, paintable: Option<&gtk::gdk::Paintable>) {
        self.imp().paintable.replace(paintable.cloned());
        self.queue_draw();
    }

    fn paintable(&self) -> Option<gtk::gdk::Paintable> {
        self.imp().paintable.borrow().clone()
    }
}
