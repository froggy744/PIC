/// Where the opening picture is: x, y, width, height, then the same four for
/// the area it may paint in.
type OpenGeometry = [f64; 8];

const OPEN_TRANSITION_MS: f64 = 200.0;
const OPEN_CROSSFADE_MS: f64 = 90.0;

/// The way from the clicked thumbnail to the photo's place in the viewer.
/// `progress` runs from 0 to 1 over the whole animation.
struct OpenTween {
    from: OpenGeometry,
    to: OpenGeometry,
    /// The progress at which this leg started: above 0 after a change of
    /// target.
    since: f64,
}

impl OpenTween {
    fn new(from: OpenGeometry, to: OpenGeometry) -> Self {
        Self {
            from,
            to,
            since: 0.0,
        }
    }

    fn at(&self, progress: f64) -> OpenGeometry {
        let leg = if progress >= 1.0 {
            1.0
        } else {
            ((progress - self.since) / (1.0 - self.since).max(f64::EPSILON)).clamp(0.0, 1.0)
        };
        let eased = 1.0 - (1.0 - leg).powi(3);
        std::array::from_fn(|axis| self.from[axis] + (self.to[axis] - self.from[axis]) * eased)
    }

    /// The viewer was laid out anew: go on to `to` from where the picture is
    /// now, and still arrive on time.
    fn retarget(&mut self, to: OpenGeometry, progress: f64) {
        let moved = self
            .to
            .iter()
            .zip(&to)
            .any(|(old, new)| (old - new).abs() > 1.0);
        if moved {
            self.from = self.at(progress);
            self.to = to;
            self.since = progress;
        }
    }
}

/// How a viewer opens.
enum OpeningStyle {
    /// At once.
    Instant,
    /// The clicked thumbnail grows into the photo.
    FromTile(gtk::Widget, gtk::gdk::Paintable),
    /// The photo fades in, slightly smaller first (a honeycomb tile's shape
    /// does not match a photo).
    Honeycomb,
}

/// **Viewer opening** (candidate 140): from the request to the photo standing
/// in its place. While it runs, the picture and the backdrop can be see-through
/// and the opening decides the picture's size; whatever else wants the pane
/// calls [`ViewerOpening::skip`] first. A handle; clones share it.
#[derive(Clone)]
struct ViewerOpening {
    root: gtk::Overlay,
    backdrop: gtk::Box,
    picture: gtk::Picture,
    viewport: gtk::ScrolledWindow,
    /// Every opening has its own number; ending it moves on.
    serial: Rc<Cell<u64>>,
    running: Rc<Cell<bool>>,
    /// The first frame has not laid the photo out yet.
    unplaced: Rc<Cell<bool>>,
}

impl ViewerOpening {
    fn new(
        root: &gtk::Overlay,
        backdrop: &gtk::Box,
        picture: &gtk::Picture,
        viewport: &gtk::ScrolledWindow,
    ) -> Self {
        Self {
            root: root.clone(),
            backdrop: backdrop.clone(),
            picture: picture.clone(),
            viewport: viewport.clone(),
            serial: Rc::default(),
            running: Rc::default(),
            unplaced: Rc::default(),
        }
    }

    fn begin(&self, animated: bool) -> u64 {
        self.skip();
        self.running.set(true);
        self.unplaced.set(true);
        self.set_opacity(if animated { 0.0 } else { 1.0 });
        self.serial.get()
    }

    fn is_current(&self, serial: u64) -> bool {
        self.running.get() && self.serial.get() == serial && self.root.is_visible()
    }

    fn set_opacity(&self, opacity: f64) {
        self.picture.set_opacity(opacity);
        self.backdrop.set_opacity(opacity);
    }

    /// End the opening now, with the picture and backdrop fully visible. Does
    /// nothing when none is running.
    fn skip(&self) {
        if !self.running.replace(false) {
            return;
        }
        self.serial.set(self.serial.get().wrapping_add(1));
        self.unplaced.set(false);
        self.set_opacity(1.0);
        let mut child = self.root.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if widget.is::<OpeningTransitionImage>() {
                lightbox_open_trace("transition_cancel");
                self.root.remove_overlay(&widget);
            }
        }
    }

    /// The area of the viewer photos are shown in.
    fn area(&self) -> gtk::graphene::Rect {
        self.viewport
            .compute_bounds(&self.root)
            .filter(|bounds| bounds.width() > 1.0 && bounds.height() > 1.0)
            .unwrap_or_else(|| {
                gtk::graphene::Rect::new(
                    0.0,
                    0.0,
                    self.root.width() as f32,
                    self.root.height() as f32,
                )
            })
    }

    /// The photo's place, as it is laid out now.
    fn destination(&self) -> OpenGeometry {
        let area = self.area();
        let [x, y, width, height] =
            [area.x(), area.y(), area.width(), area.height()].map(f64::from);
        let photo_width = f64::from(self.picture.width_request().max(1));
        let photo_height = f64::from(self.picture.height_request().max(1));
        [
            x + (width - photo_width) * 0.5,
            y + (height - photo_height) * 0.5,
            photo_width,
            photo_height,
            x,
            y,
            width,
            height,
        ]
    }

    fn add_moving_picture(
        &self,
        name: &str,
        paintable: gtk::gdk::Paintable,
        content_fit: gtk::ContentFit,
        geometry: OpenGeometry,
    ) -> OpeningTransitionImage {
        let moving = OpeningTransitionImage::new(
            paintable,
            content_fit,
            geometry[2].round() as i32,
            geometry[3].round() as i32,
        );
        moving.set_widget_name(name);
        moving.set_halign(gtk::Align::Fill);
        moving.set_valign(gtk::Align::Fill);
        moving.set_hexpand(true);
        moving.set_vexpand(true);
        moving.set_can_target(false);
        place(&moving, geometry);
        self.root.add_overlay(&moving);
        self.root.set_measure_overlay(&moving, false);
        moving
    }

    /// The photo is laid out and, if `decoded` says so, there. Animate from
    /// here on; the returned handler wants to know once it is decoded.
    fn start(&self, serial: u64, style: OpeningStyle) -> DecodedHandler {
        self.unplaced.set(false);
        match style {
            OpeningStyle::Instant => {
                self.skip();
                Rc::new(|_| {})
            }
            OpeningStyle::Honeycomb => {
                let opening = self.clone();
                Rc::new(move |_| opening.start_honeycomb(serial))
            }
            OpeningStyle::FromTile(tile, paintable) => {
                match TileOpening::start(self, serial, &tile, paintable) {
                    Some(from_tile) => Rc::new(move |decoded| from_tile.decoded(decoded)),
                    None => {
                        self.skip();
                        Rc::new(|_| {})
                    }
                }
            }
        }
    }

    fn start_honeycomb(&self, serial: u64) {
        if !self.is_current(serial) {
            return;
        }
        let Some(paintable) = self.picture.paintable() else {
            self.skip();
            return;
        };
        let place_at = self.destination();
        let moving = self.add_moving_picture(
            "honeycomb-open-transition",
            paintable,
            gtk::ContentFit::Contain,
            place_at,
        );
        moving.set_opacity(0.0);
        let opening = self.clone();
        let started = Cell::new(None::<Instant>);
        moving.add_tick_callback(move |moving, _| {
            if !opening.is_current(serial) {
                return glib::ControlFlow::Break;
            }
            let progress = progress_of(&started, OPEN_TRANSITION_MS);
            let eased = progress * progress * (3.0 - 2.0 * progress);
            let scale = 0.97 + 0.03 * eased;
            let [x, y, width, height, ..] = place_at;
            let mut geometry = place_at;
            geometry[0] = x + width * (1.0 - scale) * 0.5;
            geometry[1] = y + height * (1.0 - scale) * 0.5;
            geometry[2] = width * scale;
            geometry[3] = height * scale;
            place(moving, geometry);
            moving.set_opacity(eased);
            opening.backdrop.set_opacity(eased);
            if progress < 1.0 {
                return glib::ControlFlow::Continue;
            }
            opening.skip();
            glib::ControlFlow::Break
        });
    }
}

fn place(moving: &OpeningTransitionImage, geometry: OpenGeometry) {
    let [x, y, width, height, clip_x, clip_y, clip_width, clip_height] = geometry;
    moving.set_geometry(
        x,
        y,
        width.round().max(1.0) as i32,
        height.round().max(1.0) as i32,
        clip_x,
        clip_y,
        clip_width,
        clip_height,
    );
}

/// How far along something is that started at its first frame.
fn progress_of(started: &Cell<Option<Instant>>, duration_ms: f64) -> f64 {
    let start = started.get().unwrap_or_else(Instant::now);
    started.set(Some(start));
    (start.elapsed().as_secs_f64() * 1000.0 / duration_ms).clamp(0.0, 1.0)
}

/// The clicked thumbnail on its way to the photo's place. It turns into the
/// decoded photo as soon as there is one, also while still moving; it goes
/// when it has both arrived and turned. Without a decoded photo it waits.
#[derive(Clone)]
struct TileOpening(Rc<TileOpeningInner>);

struct TileOpeningInner {
    opening: ViewerOpening,
    serial: u64,
    moving: OpeningTransitionImage,
    tween: RefCell<OpenTween>,
    started: Cell<Option<Instant>>,
    arrived: Cell<bool>,
    turned: Cell<bool>,
}

impl TileOpening {
    /// `None` when the tile or the photo has no place to animate between.
    fn start(
        opening: &ViewerOpening,
        serial: u64,
        tile: &gtk::Widget,
        paintable: gtk::gdk::Paintable,
    ) -> Option<Self> {
        let (bounds, clip, content_fit) =
            lightbox_transition_source_geometry(tile, opening.root.upcast_ref::<gtk::Widget>())?;
        let to = opening.destination();
        if bounds.width() <= 1.0 || bounds.height() <= 1.0 || to[2] <= 1.0 || to[3] <= 1.0 {
            return None;
        }
        let from = [
            bounds.x(),
            bounds.y(),
            bounds.width(),
            bounds.height(),
            clip.x(),
            clip.y(),
            clip.width(),
            clip.height(),
        ]
        .map(f64::from);
        // The tile's paintable is the cached JPEG thumbnail, which lost a
        // PNG's alpha and paints black where the source is transparent. The
        // viewer decode is RGBA, so it replaces the thumbnail as soon as it
        // is available; the animated geometry is untouched.
        let moving =
            opening.add_moving_picture("lightbox-open-transition", paintable, content_fit, from);
        if opening.picture.has_css_class("photo-grid") {
            moving.add_css_class("photo-grid");
        }
        lightbox_open_trace(format!(
            "overlay_created serial={serial} tile_mapped={} from={from:.1?} to={to:.1?} content_fit={content_fit:?}",
            tile.is_mapped(),
        ));
        let tile_opening = Self(Rc::new(TileOpeningInner {
            opening: opening.clone(),
            serial,
            moving,
            tween: RefCell::new(OpenTween::new(from, to)),
            started: Cell::new(None),
            arrived: Cell::new(false),
            turned: Cell::new(false),
        }));
        tile_opening.start_clock_after_first_paint();
        let this = tile_opening.clone();
        tile_opening
            .0
            .moving
            .add_tick_callback(move |_, _| this.moved());
        Some(tile_opening)
    }

    /// The first frame can take long; the animation starts when it is seen.
    fn start_clock_after_first_paint(&self) {
        let Some(clock) = self.0.opening.root.frame_clock() else {
            return;
        };
        let weak = Rc::downgrade(&self.0);
        let signal = Rc::new(RefCell::new(None));
        let signal_for_paint = signal.clone();
        let handler = clock.connect_after_paint(move |clock| {
            if let Some(this) = weak.upgrade() {
                this.started.set(Some(Instant::now()));
                lightbox_open_trace(format!(
                    "gtk_frame_after_paint serial={} widget_snapshots={} frame_counter={}",
                    this.serial,
                    this.moving.snapshot_count(),
                    clock.frame_counter(),
                ));
            }
            if let Some(handler) = signal_for_paint.borrow_mut().take() {
                clock.disconnect(handler);
            }
        });
        signal.replace(Some(handler));
        clock.request_phase(gtk::gdk::FrameClockPhase::AFTER_PAINT);
    }

    fn moved(&self) -> glib::ControlFlow {
        let this = &*self.0;
        if !this.opening.is_current(this.serial) {
            return glib::ControlFlow::Break;
        }
        let progress = progress_of(&this.started, OPEN_TRANSITION_MS);
        let geometry = {
            let mut tween = this.tween.borrow_mut();
            tween.retarget(this.opening.destination(), progress);
            tween.at(progress)
        };
        place(&this.moving, geometry);
        this.opening.backdrop.set_opacity(progress);
        lightbox_open_trace(format_args!(
            "gtk_animation_tick serial={} progress={progress:.3} geometry={geometry:.1?}",
            this.serial
        ));
        if progress < 1.0 {
            return glib::ControlFlow::Continue;
        }
        this.arrived.set(true);
        self.finish_if_done();
        glib::ControlFlow::Break
    }

    /// The decode is over. Crossfade to the photo, if there is one.
    fn decoded(&self, decoded: bool) {
        let this = &*self.0;
        if !this.opening.is_current(this.serial) {
            return;
        }
        let crossfades = this
            .opening
            .picture
            .paintable()
            .is_some_and(|photo| this.moving.begin_handoff(photo));
        lightbox_open_trace(format!(
            "decode_handoff_start serial={} decoded={decoded} crossfades={crossfades} overlap_animation={}",
            this.serial,
            !this.arrived.get(),
        ));
        if !crossfades {
            this.turned.set(true);
            self.finish_if_done();
            return;
        }
        let started = Cell::new(Some(Instant::now()));
        let turning = self.clone();
        this.moving.add_tick_callback(move |moving, _| {
            let this = &*turning.0;
            if !this.opening.is_current(this.serial) {
                return glib::ControlFlow::Break;
            }
            let progress = progress_of(&started, OPEN_CROSSFADE_MS);
            moving.set_handoff_progress(1.0 - (1.0 - progress).powi(3));
            if progress < 1.0 {
                return glib::ControlFlow::Continue;
            }
            this.turned.set(true);
            turning.finish_if_done();
            glib::ControlFlow::Break
        });
    }

    fn finish_if_done(&self) {
        let this = &*self.0;
        if !this.arrived.get() || !this.turned.get() {
            return;
        }
        let picture = &this.opening.picture;
        if picture.paintable().is_none() {
            // Keep the visible tile as a last-resort display surface for corrupt
            // or unavailable originals; the root remains interactive afterward.
            // The normal online path always hands off to the decoded texture.
            picture.set_paintable(this.moving.current_paintable().as_ref());
        }
        lightbox_open_trace(format!(
            "transition_complete serial={} picture_request={:?} transition_snapshots={}",
            this.serial,
            picture.size_request(),
            this.moving.snapshot_count(),
        ));
        this.opening.skip();
    }
}

#[cfg(test)]
mod open_tween_rules {
    use super::*;

    const TILE: OpenGeometry = [0.0, 0.0, 100.0, 80.0, 0.0, 0.0, 100.0, 80.0];
    const PHOTO: OpenGeometry = [200.0, 100.0, 900.0, 720.0, 0.0, 0.0, 1300.0, 920.0];

    #[test]
    fn the_picture_leaves_the_tile_fast_and_arrives_at_the_photo() {
        let tween = OpenTween::new(TILE, PHOTO);
        assert_eq!(tween.at(0.0), TILE);
        assert_eq!(
            tween.at(0.5)[2],
            800.0,
            "seven eighths of the way at half time"
        );
        assert_eq!(tween.at(1.0), PHOTO);
    }

    #[test]
    fn a_new_layout_continues_from_where_the_picture_is() {
        let mut tween = OpenTween::new(TILE, PHOTO);
        let before = tween.at(0.5);
        let mut smaller = PHOTO;
        smaller[2] = 600.0;
        tween.retarget(smaller, 0.5);
        assert_eq!(tween.at(0.5), before, "no jump");
        assert_eq!(tween.at(1.0), smaller, "and on time");
        let mut nearly = smaller;
        nearly[2] = 600.5;
        tween.retarget(nearly, 0.7);
        assert_eq!(tween.at(1.0), smaller, "half a pixel is no new layout");
    }
}
