//! **Original pane**: Edit mode's side by side. The original on the left of
//! the canvas, the live edit on the right.
//!
//! The pane has no zoom or scroll of its own. It is as large as the canvas
//! and draws its picture where the canvas's photo lies, so Fit, zoom, 1:1 and
//! pan are the same on both sides by construction. Pan and wheel on the pane
//! move the canvas (the editor adds the canvas's own Ctrl+wheel to
//! [`OriginalPane::root`]).
//!
//! The picture is rendered once per geometry, off the GTK thread and first at
//! screen size; the full-size one follows only when a zoom needs it. Sliders
//! never touch it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

use super::model::EditRecipe;
use super::original_view::original_of;

const SETTLE: std::time::Duration = std::time::Duration::from_millis(80);

/// What the pane's picture was rendered from.
#[derive(Clone, Debug, PartialEq)]
struct Source {
    recipe: EditRecipe,
    rotation: i32,
}

struct State {
    path: String,
    shown: Cell<bool>,
    wanted: RefCell<Option<Source>>,
    /// The picture's source and whether it is the full-size one.
    ready: RefCell<Option<(Source, bool)>>,
    /// The render under way: its source and size. A newer one replaces it.
    running: RefCell<Option<(Source, bool)>>,
    generation: Cell<u64>,
    /// A look at whether the picture is still sharp enough is due.
    checking: Cell<bool>,
    canvas: PaneCanvas,
    spinner: gtk::Spinner,
    failed: gtk::Label,
}

#[derive(Clone)]
pub struct OriginalPane {
    root: gtk::Overlay,
    state: Rc<State>,
}

impl OriginalPane {
    /// A hidden pane for the photo at `path`, following `picture` in `scroll`.
    pub fn new(path: String, picture: &gtk::Picture, scroll: &gtk::ScrolledWindow) -> Self {
        let root = gtk::Overlay::new();
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_overflow(gtk::Overflow::Hidden);
        root.add_css_class("edit-preview");
        root.add_css_class("edit-original-pane");
        root.set_visible(false);
        let canvas: PaneCanvas = glib::Object::new();
        canvas.set_hexpand(true);
        canvas.set_vexpand(true);
        canvas.add_css_class("edit-canvas-stage");
        root.set_child(Some(&canvas));
        let label = canvas_label("Original");
        root.add_overlay(&label);
        let spinner = gtk::Spinner::new();
        spinner.add_css_class("photo-loading");
        spinner.set_halign(gtk::Align::Center);
        spinner.set_valign(gtk::Align::Center);
        spinner.set_visible(false);
        root.add_overlay(&spinner);
        let failed = gtk::Label::new(Some("Original not available"));
        failed.add_css_class("dim-label");
        failed.set_visible(false);
        root.add_overlay(&failed);

        let state = Rc::new(State {
            path,
            shown: Cell::new(false),
            wanted: RefCell::new(None),
            ready: RefCell::new(None),
            running: RefCell::new(None),
            generation: Cell::new(0),
            checking: Cell::new(false),
            canvas,
            spinner,
            failed,
        });
        state.canvas.follow(picture, scroll);
        // The canvas's photo moved or changed size.
        let moved = {
            let state = Rc::downgrade(&state);
            move || {
                if let Some(state) = state.upgrade().filter(|state| state.shown.get()) {
                    state.canvas.queue_draw();
                    // The size is known only after the layout, and a zoom
                    // under way needs no picture for each step. Not an idle:
                    // constant redrawing (a slow GPU) would starve it.
                    if !state.checking.replace(true) {
                        let state = Rc::downgrade(&state);
                        glib::timeout_add_local_once(SETTLE, move || {
                            if let Some(state) = state.upgrade() {
                                state.checking.set(false);
                                state.render();
                            }
                        });
                    }
                }
            }
        };
        for adjustment in [scroll.hadjustment(), scroll.vadjustment()] {
            let on_value = moved.clone();
            adjustment.connect_value_changed(move |_| on_value());
            let on_range = moved.clone();
            adjustment.connect_changed(move |_| on_range());
        }
        for property in ["width-request", "height-request"] {
            let moved = moved.clone();
            picture.connect_notify_local(Some(property), move |_, _| moved());
        }
        connect_pan(&root, scroll);
        Self { root, state }
    }

    pub fn root(&self) -> &gtk::Overlay {
        &self.root
    }

    pub fn is_shown(&self) -> bool {
        self.state.shown.get()
    }

    /// Show the original of `edit`, or hide the pane (its picture goes too).
    pub fn show(&self, on: bool, edit: &EditRecipe, rotation: i32) {
        self.state.shown.set(on);
        self.root.set_visible(on);
        if on {
            self.update(edit, rotation);
        } else {
            self.release();
        }
    }

    /// The edit or the library rotation may have changed: render again only
    /// when the original did (its geometry).
    pub fn update(&self, edit: &EditRecipe, rotation: i32) {
        if !self.is_shown() {
            return;
        }
        let source = Source {
            recipe: original_of(edit),
            rotation,
        };
        self.state.wanted.replace(Some(source));
        self.state.render();
        self.state.canvas.queue_draw();
    }

    /// Drop the picture and any render under way.
    pub fn release(&self) {
        let state = &self.state;
        state.shown.set(false);
        state.generation.set(state.generation.get().wrapping_add(1));
        state.wanted.take();
        state.ready.take();
        state.running.take();
        state.canvas.set_texture(None);
        state.set_busy(false);
        state.failed.set_visible(false);
    }
}

impl State {
    fn set_busy(&self, busy: bool) {
        self.spinner.set_visible(busy);
        self.spinner.set_spinning(busy);
    }

    /// Start the render the pane needs now, if it is not there or under way.
    fn render(self: &Rc<Self>) {
        let Some(wanted) = self.wanted.borrow().clone() else {
            return;
        };
        let same = self
            .ready
            .borrow()
            .as_ref()
            .is_some_and(|(source, _)| *source == wanted);
        let full = same && self.canvas.needs_more_pixels();
        if self
            .ready
            .borrow()
            .as_ref()
            .is_some_and(|(source, is_full)| *source == wanted && (*is_full || !full))
        {
            return;
        }
        let request = (wanted, full);
        if self
            .running
            .borrow()
            .as_ref()
            .is_some_and(|running| *running == request)
        {
            return;
        }
        self.running.replace(Some(request.clone()));
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        self.set_busy(!same);
        self.failed.set_visible(false);
        let bound = if full { u32::MAX } else { self.screen_edge() };
        let path = self.path.clone();
        let source = request.0.clone();
        let state = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let started = std::time::Instant::now();
            let result = gtk::gio::spawn_blocking(move || {
                super::render::render_for_viewer(
                    &path,
                    source.rotation,
                    &source.recipe,
                    bound,
                    bound,
                )
                .map(|image| {
                    let size = (image.width() as i32, image.height() as i32);
                    (size, glib::Bytes::from_owned(image.into_raw()))
                })
            })
            .await;
            let Some(state) = state
                .upgrade()
                .filter(|state| state.generation.get() == generation)
            else {
                return;
            };
            state.running.take();
            state.set_busy(false);
            match result {
                Ok(Ok(((width, height), bytes))) => {
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!(
                            "PIC_EDIT original_pane full={full} size={width}x{height} elapsed_ms={:.1}",
                            started.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                    let texture = gtk::gdk::MemoryTexture::new(
                        width,
                        height,
                        gtk::gdk::MemoryFormat::R8g8b8a8,
                        &bytes,
                        width as usize * 4,
                    );
                    state.canvas.set_texture(Some(texture.upcast()));
                    state.ready.replace(Some(request));
                    // The view may have been zoomed meanwhile.
                    state.render();
                }
                _ if full => {
                    // Keep the screen-size picture; do not try again.
                    state.ready.replace(Some(request));
                }
                _ => {
                    state.canvas.set_texture(None);
                    state.failed.set_visible(true);
                    state.ready.replace(Some((request.0, true)));
                }
            }
        });
    }

    /// Enough for the photo at Fit in this window, in device pixels.
    fn screen_edge(&self) -> u32 {
        let window = self.canvas.root();
        let edge = window.map_or(0, |window| window.width().max(window.height()));
        (edge.max(1024) * self.canvas.scale_factor().max(1)) as u32
    }
}

/// The small caption over a canvas ("Original", "Edited").
pub fn canvas_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_can_target(false);
    label.set_halign(gtk::Align::Center);
    label.set_valign(gtk::Align::Start);
    label.set_margin_top(12);
    label.add_css_class("osd");
    label.add_css_class("edit-original-label");
    label
}

/// Drag and plain wheel on the pane move the canvas.
fn connect_pan(root: &gtk::Overlay, scroll: &gtk::ScrolledWindow) {
    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    let origin = Rc::new(Cell::new((0.0, 0.0)));
    drag.connect_drag_begin({
        let (scroll, origin) = (scroll.clone(), origin.clone());
        move |_, _, _| origin.set((scroll.hadjustment().value(), scroll.vadjustment().value()))
    });
    drag.connect_drag_update({
        let scroll = scroll.clone();
        move |_, dx, dy| {
            // An adjustment keeps its value within its range.
            scroll.hadjustment().set_value(origin.get().0 - dx);
            scroll.vadjustment().set_value(origin.get().1 - dy);
        }
    });
    root.add_controller(drag);
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    wheel.connect_scroll({
        let scroll = scroll.clone();
        move |controller, dx, dy| {
            for (adjustment, delta) in [(scroll.hadjustment(), dx), (scroll.vadjustment(), dy)] {
                // A wheel notch moves as far as GtkScrolledWindow's does.
                let step = match controller.unit() {
                    gtk::gdk::ScrollUnit::Surface => 1.0,
                    _ => adjustment.page_size().powf(2.0 / 3.0),
                };
                adjustment.set_value(adjustment.value() + delta * step);
            }
            glib::Propagation::Stop
        }
    });
    root.add_controller(wheel);
}

mod imp {
    use super::*;
    use gtk4::subclass::prelude::*;

    #[derive(Default)]
    pub struct PaneCanvas {
        pub texture: RefCell<Option<gtk::gdk::Texture>>,
        pub picture: glib::WeakRef<gtk::Picture>,
        pub scroll: glib::WeakRef<gtk::ScrolledWindow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PaneCanvas {
        const NAME: &'static str = "PicEditOriginalPaneCanvas";
        type Type = super::PaneCanvas;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for PaneCanvas {}

    impl WidgetImpl for PaneCanvas {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let texture = self.texture.borrow();
            if let (Some(texture), Some(rect)) = (texture.as_ref(), self.obj().photo_rect()) {
                let filter = if texture.width() as f32 > rect.width() {
                    gtk::gsk::ScalingFilter::Trilinear
                } else {
                    gtk::gsk::ScalingFilter::Linear
                };
                let widget = self.obj();
                snapshot.push_clip(&gtk::graphene::Rect::new(
                    0.0,
                    0.0,
                    widget.width() as f32,
                    widget.height() as f32,
                ));
                snapshot.append_scaled_texture(texture, filter, &rect);
                snapshot.pop();
            }
        }
    }
}

glib::wrapper! {
    pub struct PaneCanvas(ObjectSubclass<imp::PaneCanvas>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl PaneCanvas {
    fn imp(&self) -> &imp::PaneCanvas {
        glib::subclass::prelude::ObjectSubclassIsExt::imp(self)
    }

    fn follow(&self, picture: &gtk::Picture, scroll: &gtk::ScrolledWindow) {
        self.imp().picture.set(Some(picture));
        self.imp().scroll.set(Some(scroll));
    }

    fn set_texture(&self, texture: Option<gtk::gdk::Texture>) {
        self.imp().texture.replace(texture);
        self.queue_draw();
    }

    /// Where the photo lies: inside the canvas picture's place in its scroll
    /// view, which is as large as this pane.
    fn photo_rect(&self) -> Option<gtk::graphene::Rect> {
        let imp = self.imp();
        let bounds = imp
            .picture
            .upgrade()?
            .compute_bounds(&imp.scroll.upgrade()?)?;
        let texture = imp.texture.borrow();
        let texture = texture.as_ref()?;
        let (width, height) = (texture.width() as f32, texture.height() as f32);
        let scale = (bounds.width() / width).min(bounds.height() / height);
        let (width, height) = (width * scale, height * scale);
        Some(gtk::graphene::Rect::new(
            bounds.x() + (bounds.width() - width) / 2.0,
            bounds.y() + (bounds.height() - height) / 2.0,
            width,
            height,
        ))
    }

    /// The photo is drawn larger than the picture has pixels.
    fn needs_more_pixels(&self) -> bool {
        let scale = self
            .root()
            .and_then(|root| root.surface())
            .map_or(1.0, |surface| surface.scale() as f32);
        let texture = self.imp().texture.borrow().clone();
        match (texture, self.photo_rect()) {
            (Some(texture), Some(rect)) => rect.width() * scale > texture.width() as f32 * 1.02,
            _ => false,
        }
    }

    #[cfg(test)]
    pub(super) fn shown_rect(&self) -> Option<gtk::graphene::Rect> {
        self.photo_rect()
    }
}

#[cfg(test)]
impl OriginalPane {
    pub fn shown_rect(&self) -> Option<gtk::graphene::Rect> {
        self.state.canvas.shown_rect()
    }

    pub fn texture(&self) -> Option<gtk::gdk::Texture> {
        self.state.canvas.imp().texture.borrow().clone()
    }
}
