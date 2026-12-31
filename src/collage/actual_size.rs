//! The collage at 1:1: the editor's own canvas at the size the export window
//! has chosen, one picture pixel on one screen pixel, in a view that scrolls.
//! There is no second picture: every control, Undo and the tile menu act on
//! it as at Fit and show at once. Once a change rests, each photo is replaced
//! by the pixels the export makes for its tile (`render::tile_photo`).
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gtk4::{self as gtk, prelude::*};

use super::editor::{photo_key, sharpen_pool, PhotoKey, PreviewFrame};
use super::model::CollageProject;
use super::render::{canvas_size, tile_photo};
use super::tile_plan::TilePlan;

/// Rest after a change before the photos are made at their new size; until
/// then they are shown scaled, so a slider moves freely.
const SETTLE: Duration = Duration::from_millis(120);
/// Free space around the canvas.
const MARGIN: i32 = 24;

pub(super) struct ActualSize {
    pub(super) root: gtk::Overlay,
    scroll: gtk::ScrolledWindow,
    /// Keeps the canvas in the collage's shape, and holds `bounds`.
    frame: gtk::AspectFrame,
    /// Gives the canvas its size: the view's at Fit, the export's at 1:1.
    bounds: gtk::Overlay,
    canvas: gtk::Fixed,
    note: gtk::Label,
    project: Rc<RefCell<CollageProject>>,
    tiles: Rc<RefCell<Vec<PreviewFrame>>>,
    /// The export's long edge for a project.
    edge: fn(&CollageProject) -> u32,
    on: Rc<Cell<bool>>,
    /// Counts changes; photos asked for by an older count are dropped.
    serial: Arc<AtomicU64>,
    settling: RefCell<Option<glib::SourceId>>,
}

impl ActualSize {
    pub(super) fn new(
        frame: &gtk::AspectFrame,
        bounds: &gtk::Overlay,
        canvas: &gtk::Fixed,
        project: &Rc<RefCell<CollageProject>>,
        tiles: &Rc<RefCell<Vec<PreviewFrame>>>,
        edge: fn(&CollageProject) -> u32,
    ) -> Rc<Self> {
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hexpand(true);
        scroll.set_vexpand(true);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
        scroll.set_child(Some(frame));
        for set in [
            gtk::Widget::set_margin_top,
            gtk::Widget::set_margin_bottom,
            gtk::Widget::set_margin_start,
            gtk::Widget::set_margin_end,
        ] {
            set(frame.upcast_ref(), MARGIN);
        }
        let on = Rc::new(Cell::new(false));
        if let Some(viewport) = scroll.child() {
            viewport.add_controller(pan(&scroll, &on));
        }
        let note = gtk::Label::new(None);
        note.add_css_class("osd");
        note.add_css_class("collage-actual-size-note");
        note.set_halign(gtk::Align::Center);
        note.set_valign(gtk::Align::End);
        note.set_margin_bottom(18);
        note.set_can_target(false);
        note.set_visible(false);
        let root = gtk::Overlay::new();
        root.set_child(Some(&scroll));
        root.add_overlay(&note);
        Rc::new(Self {
            root,
            scroll,
            frame: frame.clone(),
            bounds: bounds.clone(),
            canvas: canvas.clone(),
            note,
            project: project.clone(),
            tiles: tiles.clone(),
            edge,
            on,
            serial: Arc::default(),
            settling: RefCell::default(),
        })
    }

    pub(super) fn set_on(self: &Rc<Self>, on: bool) {
        if self.on.replace(on) == on {
            return;
        }
        self.forget_photos_on_their_way();
        self.note.set_visible(on);
        self.frame.set_obey_child(on);
        let (policy, align) = if on {
            self.canvas.add_css_class("collage-actual-size");
            (gtk::PolicyType::Automatic, gtk::Align::Center)
        } else {
            self.canvas.remove_css_class("collage-actual-size");
            (gtk::PolicyType::Never, gtk::Align::Fill)
        };
        self.scroll.set_policy(policy, policy);
        self.frame.set_halign(align);
        self.frame.set_valign(align);
        if on {
            let size = self.place();
            self.start_in_the_middle(size);
            self.make_photos();
        } else {
            self.bounds.set_size_request(-1, -1);
            for tile in self.tiles.borrow().iter() {
                tile.show_fit();
            }
        }
    }

    /// The collage, or the size it is exported at, changed. The canvas has
    /// already moved its tiles.
    pub(super) fn changed(self: &Rc<Self>) {
        if !self.on.get() {
            return;
        }
        self.forget_photos_on_their_way();
        self.place();
        let this = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(SETTLE, move || {
            if let Some(this) = this.upgrade() {
                this.settling.take();
                this.make_photos();
            }
        });
        self.settling.replace(Some(source));
    }

    fn forget_photos_on_their_way(&self) {
        self.serial.fetch_add(1, Ordering::Relaxed);
        if let Some(source) = self.settling.take() {
            source.remove();
        }
    }

    fn export_size(&self) -> (u32, u32) {
        let project = self.project.borrow();
        canvas_size(&project, (self.edge)(&project))
    }

    /// Give the canvas the export's size; the canvas then moves its tiles.
    fn place(&self) -> (i32, i32) {
        let (width, height) = self.export_size();
        let scale = self
            .root
            .native()
            .and_then(|native| native.surface())
            .map(|surface| surface.scale())
            .filter(|scale| scale.is_finite() && *scale > 0.0)
            .unwrap_or_else(|| f64::from(self.root.scale_factor().max(1)));
        let logical = |side: u32| ((f64::from(side) / scale).round() as i32).max(1);
        let size = (logical(width), logical(height));
        self.bounds.set_size_request(size.0, size.1);
        self.note
            .set_text(&format!("Actual size: {width} × {height} px"));
        size
    }

    /// Once the canvas has its size, show its middle.
    fn start_in_the_middle(&self, (width, _): (i32, i32)) {
        let (canvas, on) = (self.canvas.downgrade(), self.on.clone());
        self.scroll.add_tick_callback(move |scroll, _| {
            let Some(canvas) = canvas.upgrade().filter(|_| on.get()) else {
                return glib::ControlFlow::Break;
            };
            if canvas.width() != width {
                return glib::ControlFlow::Continue;
            }
            for side in [scroll.hadjustment(), scroll.vadjustment()] {
                side.set_value((side.upper() - side.page_size()) / 2.0);
            }
            glib::ControlFlow::Break
        });
    }

    /// Make the export's pixels for every photo whose size or edit changed,
    /// off the GTK thread, the ones on screen first.
    fn make_photos(self: &Rc<Self>) {
        struct Made {
            index: usize,
            key: PhotoKey,
            size: (u32, u32),
            image: anyhow::Result<image::DynamicImage>,
        }
        let (width, height) = self.export_size();
        let mut jobs = Vec::new();
        {
            let (project, tiles) = (self.project.borrow(), self.tiles.borrow());
            for (index, (item, tile)) in project.items.iter().zip(tiles.iter()).enumerate() {
                let plan = TilePlan::of(&project, item, width, height);
                let aspect = (item.photo.aspect_ratio.max(0.01) * 1_000_000.0).round() as u32;
                let size = plan.photo_size(aspect, 1_000_000);
                let key = photo_key(&item.photo);
                if !tile.holds(&key, size) {
                    let hidden = !self.on_screen(&plan, width);
                    jobs.push((hidden, index, key, size, item.photo.clone(), plan));
                }
            }
        }
        jobs.sort_by_key(|(hidden, index, ..)| (*hidden, *index));
        let asked = self.serial.load(Ordering::Relaxed);
        let (sender, receiver) = std::sync::mpsc::channel();
        for (_, index, key, size, photo, plan) in jobs {
            let (sender, serial) = (sender.clone(), self.serial.clone());
            sharpen_pool().spawn_fifo(move || {
                if serial.load(Ordering::Relaxed) == asked {
                    let _ = sender.send(Made {
                        index,
                        key,
                        size,
                        image: tile_photo(&photo, &plan),
                    });
                }
            });
        }
        drop(sender);
        let this = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(16), move || {
            use std::sync::mpsc::TryRecvError;
            let Some(this) = this.upgrade() else {
                return glib::ControlFlow::Break;
            };
            loop {
                let made = match receiver.try_recv() {
                    Ok(made) => made,
                    Err(TryRecvError::Empty) => return glib::ControlFlow::Continue,
                    Err(TryRecvError::Disconnected) => return glib::ControlFlow::Break,
                };
                if this.serial.load(Ordering::Relaxed) != asked {
                    return glib::ControlFlow::Break;
                }
                match made.image {
                    Ok(image) => {
                        if let Some(tile) = this.tiles.borrow().get(made.index) {
                            tile.show_actual(made.key, made.size, image.into_rgba8());
                        }
                    }
                    // The tile keeps its preview; the export names the file.
                    Err(error) => eprintln!("Collage 1:1: {error:#}"),
                }
            }
        });
    }

    /// Whether any part of a tile, planned for an export `width` pixels
    /// wide, is in view.
    fn on_screen(&self, plan: &TilePlan, width: u32) -> bool {
        let scale = f64::from(self.canvas.width().max(1)) / f64::from(width.max(1));
        let seen = |side: gtk::Adjustment, start: i64, length: u32| {
            let start = start as f64 * scale + f64::from(MARGIN);
            start < side.value() + side.page_size()
                && start + f64::from(length) * scale > side.value()
        };
        let g = plan.geometry;
        seen(self.scroll.hadjustment(), g.x, g.w) && seen(self.scroll.vadjustment(), g.y, g.h)
    }
}

/// At 1:1 dragging moves the view, as in the viewer; at Fit the drag is the
/// tile's, which swaps photos.
fn pan(scroll: &gtk::ScrolledWindow, on: &Rc<Cell<bool>>) -> gtk::GestureDrag {
    let drag = gtk::GestureDrag::new();
    drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    let from = Rc::new(Cell::new((0.0, 0.0)));
    drag.connect_drag_begin({
        let (scroll, from, on) = (scroll.downgrade(), from.clone(), on.clone());
        move |drag, _, _| {
            let Some(scroll) = scroll.upgrade().filter(|_| on.get()) else {
                drag.set_state(gtk::EventSequenceState::Denied);
                return;
            };
            drag.set_state(gtk::EventSequenceState::Claimed);
            from.set((scroll.hadjustment().value(), scroll.vadjustment().value()));
        }
    });
    drag.connect_drag_update({
        let (scroll, on) = (scroll.downgrade(), on.clone());
        move |_, x, y| {
            if let Some(scroll) = scroll.upgrade().filter(|_| on.get()) {
                scroll.hadjustment().set_value(from.get().0 - x);
                scroll.vadjustment().set_value(from.get().1 - y);
            }
        }
    });
    drag
}
