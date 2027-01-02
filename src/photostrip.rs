//! **Photostrip**: a row of thumbnails of the photos being browsed, shown
//! above the InfoBar while the viewer is open.
//!
//! The owner calls [`Photostrip::show`] with the photos and the current
//! position whenever either may have changed; the strip works out what to
//! redraw and scroll. A click reports the position to open. Everything else
//! (layout, which thumbnails to load, badges) stays in here.
//!
//! The strip is one widget that draws only the thumbnails on screen, so its
//! cost does not grow with the library. Thumbnails come from the thumbnail
//! cache, a few at a time off the GTK thread, and what to load next is
//! decided from the current scroll position: photos scrolled past are never
//! read. A RAW is never developed for the strip.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use libadwaita as adw;
use libadwaita::prelude::*;
use rusqlite::Connection;

use crate::photo_hover::Rise;
use crate::photo_object::PhotoObject;
use crate::spring::Spring;
use crate::thumbnail_display::{self, DisplayOutcome, DisplayRequest};
use crate::toolbar_action::icons;

const KEY: &str = "show-photostrip";
const SIZE_KEY: &str = "photostrip-size";

/// The height of the thumbnails, which the user sets by dragging the
/// strip's top edge.
const DEFAULT_SIZE: i32 = 64;
const MIN_SIZE: i32 = 48;
const MAX_SIZE: i32 = 160;
/// The heights thumbnails are loaded for: a drag reloads them only when it
/// passes one of these.
const LOAD_SIZES: [i32; 3] = [DEFAULT_SIZE, 112, MAX_SIZE];
const PADDING: f64 = 8.0;
const GAP: f64 = 6.0;
/// Bounds of a thumbnail's cell; a more extreme photo is shown whole inside.
const MIN_WIDTH: f64 = 24.0;
/// The widest cell, as a multiple of the height.
const MAX_ASPECT: f64 = 4.0;
/// The grip along the top edge; it ends above the thumbnails.
const GRIP: i32 = 6;

/// How fast the strip and the outline follow their target, per second:
/// most of the way in a fifth of a second. Higher is quicker.
const FOLLOW: f64 = 20.0;

/// How far the photo under the pointer grows on each side.
const RAISE: f32 = 3.0;

const MAX_LOADS: usize = 3;
/// Loaded thumbnails kept before those away from the viewport are dropped.
const KEEP_THUMBNAILS: usize = 400;
/// How often a thumbnail that is still being created is looked for.
const RETRY: Duration = Duration::from_secs(1);
const MAX_RETRIES: u32 = 10;

// ----- The saved choices -----

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(true) };
    static SIZE: Cell<i32> = const { Cell::new(DEFAULT_SIZE) };
    static CHANGED: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

/// The library's saved choice; shown when none is saved.
pub fn saved(connection: &Connection) -> bool {
    crate::settings::saved_bool(connection, KEY).unwrap_or(true)
}

pub fn save(connection: &Connection, enabled: bool) -> anyhow::Result<()> {
    crate::db::set_setting(connection, KEY, &enabled.to_string())?;
    apply(enabled);
    Ok(())
}

/// Turn the strip on or off without saving.
pub fn apply(enabled: bool) {
    if ENABLED.replace(enabled) != enabled {
        notify();
    }
}

fn notify() {
    let changed = CHANGED.with(|slot| slot.borrow().clone());
    if let Some(changed) = changed {
        changed();
    }
}

/// The library's saved thumbnail height.
pub fn saved_size(connection: &Connection) -> i32 {
    crate::db::setting(connection, SIZE_KEY)
        .ok()
        .flatten()
        .and_then(|size| size.parse().ok())
        .unwrap_or(DEFAULT_SIZE)
        .clamp(MIN_SIZE, MAX_SIZE)
}

/// Remember the current thumbnail height.
pub fn save_size(connection: &Connection) -> anyhow::Result<()> {
    crate::db::set_setting(connection, SIZE_KEY, &SIZE.get().to_string())
}

/// Set the thumbnail height, within its limits, without saving.
pub fn apply_size(size: i32) {
    let size = size.clamp(MIN_SIZE, MAX_SIZE);
    if SIZE.replace(size) != size {
        notify();
    }
}

/// The strip's height, with its padding and divider.
pub fn height() -> i32 {
    SIZE.get() + 2 * PADDING as i32 + 1
}

pub fn enabled() -> bool {
    ENABLED.get()
}

/// Switch the strip and remember the choice.
pub fn toggle(connection: &Connection) {
    if let Err(error) = save(connection, !enabled()) {
        eprintln!("Could not save the photostrip setting: {error}");
    }
}

/// Called after the strip was turned on or off or its height changed (one
/// listener: the window, which then calls [`Photostrip::fit_height`]).
pub fn set_changed_handler(handler: impl Fn() + 'static) {
    CHANGED.with(|slot| slot.replace(Some(Rc::new(handler))));
}

// ----- Layout (pure) -----

/// Where each thumbnail sits along the strip.
#[derive(Default)]
struct StripLayout {
    /// Left edge and width.
    cells: Vec<(f64, f64)>,
    total: f64,
}

impl StripLayout {
    fn new(size: f64, aspect_ratios: impl Iterator<Item = f64>) -> Self {
        let mut x = PADDING;
        let cells: Vec<_> = aspect_ratios
            .map(|ratio| {
                let width = (size * ratio).round().clamp(MIN_WIDTH, size * MAX_ASPECT);
                let cell = (x, width);
                x += width + GAP;
                cell
            })
            .collect();
        let total = if cells.is_empty() {
            0.0
        } else {
            x - GAP + PADDING
        };
        Self { cells, total }
    }

    /// The thumbnail under `x`; `None` over a gap or past the ends.
    fn at(&self, x: f64) -> Option<usize> {
        let index = self
            .cells
            .partition_point(|(start, _)| *start <= x)
            .checked_sub(1)?;
        let (start, width) = self.cells[index];
        (x < start + width).then_some(index)
    }

    /// The thumbnails touching `from..to`.
    fn between(&self, from: f64, to: f64) -> Range<usize> {
        let first = self
            .cells
            .partition_point(|(start, width)| start + width <= from);
        let last = self.cells.partition_point(|(start, _)| *start < to);
        first..last.max(first)
    }

    /// The scroll position that puts `index` in the middle of a
    /// viewport `page` wide, as far as the ends allow.
    fn scroll_to(&self, index: usize, page: f64) -> f64 {
        let Some((start, width)) = self.cells.get(index) else {
            return 0.0;
        };
        (start + width / 2.0 - page / 2.0).clamp(0.0, (self.total - page).max(0.0))
    }
}

/// The photo's rectangle inside its cell: whole, centred, never cropped.
fn contain(cell: graphene::Rect, width: f64, height: f64) -> graphene::Rect {
    if width <= 0.0 || height <= 0.0 {
        return cell;
    }
    let scale = (f64::from(cell.width()) / width).min(f64::from(cell.height()) / height);
    let (width, height) = ((width * scale) as f32, (height * scale) as f32);
    graphene::Rect::new(
        cell.x() + (cell.width() - width) / 2.0,
        cell.y() + (cell.height() - height) / 2.0,
        width,
        height,
    )
}

/// `radius`, or less on a thin photo, which would look like a pill.
fn fitting_radius(frame: &graphene::Rect, radius: f32) -> f32 {
    radius.min(frame.width().min(frame.height()) / 5.0)
}

/// Draw `content` with the corners of `frame` rounded by `radius`.
fn with_corners(
    snapshot: &gtk::Snapshot,
    frame: &graphene::Rect,
    radius: f32,
    content: impl FnOnce(),
) {
    let radius = fitting_radius(frame, radius);
    if radius <= 0.0 {
        return content();
    }
    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(*frame, radius));
    content();
    snapshot.pop();
}

/// The corner radius of the first rounded box drawn in `node`.
fn rounded_by(node: &gsk::RenderNode) -> Option<f32> {
    if let Some(clip) = node.downcast_ref::<gsk::RoundedClipNode>() {
        Some(clip.clip().corner()[0].width())
    } else if let Some(transform) = node.downcast_ref::<gsk::TransformNode>() {
        rounded_by(&transform.child())
    } else if let Some(container) = node.downcast_ref::<gsk::ContainerNode>() {
        (0..container.n_children()).find_map(|index| rounded_by(&container.child(index)))
    } else {
        None
    }
}

// ----- Thumbnails -----

enum Thumbnail {
    /// With what to show meanwhile: the texture of a smaller strip.
    Loading(Option<gdk::Texture>),
    /// Loaded for this height.
    Ready(gdk::Texture, i32),
    /// Not in the cache yet; looked for this many times.
    Waiting(u32),
    Failed,
}

/// Off the GTK thread: the cached thumbnail with its edits. For a RAW edit
/// not developed yet that is a stand-in; [`thumbnails_landed`] follows. A photo without
/// one is queued for the gallery's thumbnail generator, which reads a RAW's
/// embedded preview.
fn load(request: DisplayRequest) -> DisplayOutcome {
    let outcome = thumbnail_display::load_edited_display_thumbnail(
        &request,
        crate::thumbnail::DevelopMiss::MakeOrQueue,
    );
    if matches!(outcome, DisplayOutcome::Missing) {
        if crate::thumbnail::known_decode_failure(
            &request.source_path,
            std::path::Path::new(&request.cached_path),
        ) {
            return DisplayOutcome::Failed;
        }
        // The generator's last resort for a DNG without a usable preview is
        // a full develop: leave that to the gallery.
        let dng = std::path::Path::new(&request.source_path)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("dng"));
        if dng {
            return outcome;
        }
        crate::thumbnail::request_priority(
            request.source_path,
            Some(request.mtime),
            Some(request.size_bytes),
            true,
        );
    }
    outcome
}

thread_local! {
    static TRACKS: RefCell<Vec<glib::WeakRef<Track>>> = const { RefCell::new(Vec::new()) };
}

/// New thumbnails of these photos are in the cache: every strip that shows
/// one loads it again, now or once it is scrolled to.
pub fn thumbnails_landed(paths: &[std::path::PathBuf]) {
    let tracks: Vec<Track> = TRACKS.with_borrow_mut(|tracks| {
        tracks.retain(|track| track.upgrade().is_some());
        tracks.iter().filter_map(glib::WeakRef::upgrade).collect()
    });
    for track in tracks {
        if track.imp().thumbnails.borrow().is_empty() {
            continue;
        }
        track
            .imp()
            .landed
            .borrow_mut()
            .extend(paths.iter().map(|path| path.to_string_lossy().into_owned()));
        track.pump();
    }
}

fn request_for(photo: &PhotoObject, size: i32, scale: i32) -> Option<DisplayRequest> {
    let mut request = thumbnail_display::request_for(
        photo.cached_thumbnail_path()?,
        photo.path(),
        photo.mtime(),
        photo.size_bytes(),
        photo.rotation(),
        photo.edit_recipe(),
        photo.width(),
        photo.height(),
        true,
    );
    request.target_short_edge = Some((size * scale.max(1)) as u32);
    Some(request)
}

// ----- The drawn track -----

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Track {
        /// A `.thumbnail` that is never shown, only asked for its corners.
        pub corner: gtk::Box,
        pub photos: RefCell<Vec<PhotoObject>>,
        pub current: Cell<usize>,
        /// The photo shown beside the current one (Compare's other side).
        pub beside: Cell<Option<usize>>,
        /// The photos picked with Ctrl or Shift.
        pub picked: RefCell<HashSet<i64>>,
        /// The thumbnail height the layout was made for.
        pub size: Cell<i32>,
        pub(super) layout: RefCell<StripLayout>,
        pub(super) thumbnails: RefCell<HashMap<String, Thumbnail>>,
        /// Photos with a newer thumbnail in the cache than the loaded one.
        pub(super) landed: RefCell<HashSet<String>>,
        pub loads: Cell<usize>,
        pub retry_pending: Cell<bool>,
        pub adjustment: RefCell<Option<gtk::Adjustment>>,
        /// The current photo still has to be scrolled into view: the strip
        /// was not laid out yet for its photos. Nothing is drawn until then.
        pub scroll_pending: Cell<bool>,
        /// Where the current photo's outline was last drawn.
        pub outline: Cell<Option<graphene::Rect>>,
        pub(super) motion: RefCell<Motion>,
        /// Where the pointer is, from the left edge of what is on screen.
        pub pointer: Cell<Option<f64>>,
        /// The pending scroll is for a new height only: draw meanwhile as if
        /// already scrolled, or the strip would blink during the drag.
        pub resizing: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Track {
        const NAME: &'static str = "PicPhotostripTrack";
        type Type = super::Track;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Track {
        fn constructed(&self) {
            self.parent_constructed();
            TRACKS.with_borrow_mut(|tracks| tracks.push(self.obj().downgrade()));
            self.size.set(SIZE.get());
            self.corner.add_css_class("thumbnail");
            self.corner.set_can_target(false);
            self.corner.set_parent(&*self.obj());
        }

        fn dispose(&self) {
            self.corner.unparent();
        }
    }

    impl WidgetImpl for Track {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let size = if orientation == gtk::Orientation::Horizontal {
                self.layout.borrow().total.ceil() as i32
            } else {
                self.size.get() + 2 * PADDING as i32
            };
            (size, size, -1, -1)
        }

        fn size_allocate(&self, _width: i32, _height: i32, _baseline: i32) {
            // GTK wants a child measured before it is allocated.
            self.corner.measure(gtk::Orientation::Horizontal, -1);
            let size = DEFAULT_SIZE;
            self.corner.allocate(size, size, -1, None);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if self.scroll_pending.get() && !self.resizing.get() {
                return;
            }
            let track = self.obj();
            let photos = self.photos.borrow();
            let layout = self.layout.borrow();
            let (mut from, mut to) = track.viewport();
            if self.scroll_pending.get() {
                let target = layout.scroll_to(self.current.get(), to - from);
                snapshot.translate(&graphene::Point::new((from - target) as f32, 0.0));
                (from, to) = (target, target + to - from);
            }
            let picked = self.picked.borrow();
            let radius = track.corner_radius();
            let outline = |frame: &graphene::Rect, beside: bool| {
                let outline = graphene::Rect::new(
                    frame.x() - 2.0,
                    frame.y() - 2.0,
                    frame.width() + 4.0,
                    frame.height() + 4.0,
                );
                // Its inner edge is the photo's own corner.
                let radius = match fitting_radius(frame, radius) {
                    radius if radius > 0.0 => radius + 2.0,
                    _ => 0.0,
                };
                // White, with a dark edge that shows it on a white bar.
                let color = if beside {
                    let edge = gsk::RoundedRect::from_rect(
                        graphene::Rect::new(
                            outline.x() - 1.0,
                            outline.y() - 1.0,
                            outline.width() + 2.0,
                            outline.height() + 2.0,
                        ),
                        if radius > 0.0 { radius + 1.0 } else { 0.0 },
                    );
                    let dark = gdk::RGBA::new(0.0, 0.0, 0.0, 0.45);
                    snapshot.append_border(&edge, &[1.0; 4], &[dark; 4]);
                    gdk::RGBA::WHITE
                } else {
                    track.color()
                };
                snapshot.append_border(
                    &gsk::RoundedRect::from_rect(outline, radius),
                    &[2.0; 4],
                    &[color; 4],
                );
            };
            for index in layout.between(from, to) {
                let photo = &photos[index];
                let (texture, frame) = track.place(index);
                // The one under the pointer rises, as in the galleries.
                let pointed = self.motion.borrow().pointed.level(index);
                let grown = RAISE * crate::photo_hover::raise_part() * pointed;
                let frame = frame.inset_r(-grown, -grown);
                match texture {
                    Some(texture) => {
                        // It zooms inside its frame, which cuts it off.
                        let zoom = crate::photo_zoom::scale(pointed) - 1.0;
                        let photo = frame
                            .inset_r(-frame.width() * zoom / 2.0, -frame.height() * zoom / 2.0);
                        if zoom > 0.0 {
                            snapshot.push_clip(&frame);
                        }
                        with_corners(snapshot, &frame, radius, || {
                            snapshot.append_scaled_texture(
                                &texture,
                                gsk::ScalingFilter::Trilinear,
                                &photo,
                            );
                        });
                        if zoom > 0.0 {
                            snapshot.pop();
                        }
                    }
                    None => {
                        with_corners(snapshot, &frame, radius, || {
                            snapshot.append_color(&gdk::RGBA::new(0.5, 0.5, 0.5, 0.25), &frame);
                        });
                    }
                }
                let current = index == self.current.get();
                let picked = picked.contains(&photo.id());
                // The open photo is one of the picked ones; it stays clear.
                if picked && !current {
                    let tint = track.color().with_alpha(0.35);
                    with_corners(snapshot, &frame, radius, || {
                        snapshot.append_color(&tint, &frame);
                    });
                }
                track.draw_badges(snapshot, photo, &frame);
                let beside = self.beside.get() == Some(index);
                if (picked || beside) && !current {
                    outline(&frame, beside);
                } else if !current {
                    track.draw_pointed(snapshot, &frame, radius, pointed);
                }
            }
            // The current photo's, over the others: it glides across them.
            let current = self.current.get();
            if current < layout.cells.len() {
                let gliding = self.motion.borrow().outline;
                let frame = match gliding {
                    Some([x, y, width, height]) => graphene::Rect::new(
                        x.value as f32,
                        y.value as f32,
                        width.value as f32,
                        height.value as f32,
                    ),
                    None => track.place(current).1,
                };
                self.outline.set(Some(frame));
                outline(&frame, self.beside.get() == Some(current));
            }
        }
    }
}

mod slide_layout {
    use super::*;

    /// The strip's own layout: its one child at full height, of which only
    /// the top `progress` has room. The strip clips the rest, so it slides
    /// up from the bottom edge without its content being laid out anew.
    pub struct SlideLayout {
        pub progress: Cell<f64>,
    }

    impl Default for SlideLayout {
        fn default() -> Self {
            Self {
                progress: Cell::new(1.0),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SlideLayout {
        const NAME: &'static str = "PicPhotostripSlideLayout";
        type Type = super::SlideLayout;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for SlideLayout {}

    impl LayoutManagerImpl for SlideLayout {
        fn measure(
            &self,
            root: &gtk::Widget,
            orientation: gtk::Orientation,
            _for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let Some(child) = root.first_child() else {
                return (0, 0, -1, -1);
            };
            let (minimum, natural, _, _) = child.measure(orientation, -1);
            if orientation == gtk::Orientation::Horizontal {
                return (minimum, natural, -1, -1);
            }
            let height = slid(natural, self.progress.get());
            (height, height, -1, -1)
        }

        fn allocate(&self, root: &gtk::Widget, width: i32, height: i32, _baseline: i32) {
            if let Some(child) = root.first_child() {
                let (_, natural, _, _) = child.measure(gtk::Orientation::Vertical, -1);
                child.allocate(width, natural.max(height), -1, None);
            }
        }
    }
}

glib::wrapper! {
    pub struct SlideLayout(ObjectSubclass<slide_layout::SlideLayout>) @extends gtk::LayoutManager;
}

/// How much of `height` shows at `progress`.
fn slid(height: i32, progress: f64) -> i32 {
    (f64::from(height) * progress.clamp(0.0, 1.0)).round() as i32
}

glib::wrapper! {
    pub struct Track(ObjectSubclass<imp::Track>) @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// The photo under the pointer on its way up, and those it has left on their
/// way down.
#[derive(Default)]
struct Pointed(Vec<(usize, Rise)>);

impl Pointed {
    /// `seconds` later, with the pointer on photo `on`. True while one is
    /// still moving. Without `animate` all are there, or gone, at once.
    fn step(&mut self, on: Option<usize>, seconds: f64, animate: bool) -> bool {
        if let Some(on) = on.filter(|on| self.0.iter().all(|(index, _)| index != on)) {
            self.0.push((on, Rise::default()));
        }
        let mut moving = false;
        self.0.retain_mut(|(index, rise)| {
            let up = Some(*index) == on;
            if !animate {
                *rise = Rise::at(up);
            } else if rise.step(up, seconds) {
                moving = true;
                return true;
            }
            up
        });
        moving
    }

    /// From 0 to 1.
    fn level(&self, index: usize) -> f32 {
        let pointed = self.0.iter().find(|(pointed, _)| *pointed == index);
        pointed.map_or(0.0, |(_, rise)| rise.level() as f32)
    }
}

/// What moves in the strip, all on one clock.
#[derive(Default)]
struct Motion {
    pointed: Pointed,
    scroll: Option<Scroll>,
    /// The outline's x, y, width and height, on their way to the current
    /// photo's.
    outline: Option<[Spring; 4]>,
    /// The time of the last step, while steps are being made.
    stepped: Option<i64>,
}

#[derive(Clone, Copy)]
struct Scroll {
    spring: Spring,
    target: f64,
    /// Where the last step left the strip. Anywhere else, the user has
    /// scrolled it since.
    left_at: f64,
}

impl Track {
    /// The thumbnail of the photo at `index`, once loaded, and where it goes.
    fn place(&self, index: usize) -> (Option<gdk::Texture>, graphene::Rect) {
        let imp = self.imp();
        let (x, width) = imp.layout.borrow().cells[index];
        let cell = graphene::Rect::new(
            x as f32,
            PADDING as f32,
            width as f32,
            imp.size.get() as f32,
        );
        let key = imp.photos.borrow()[index].presentation_key();
        let thumbnails = imp.thumbnails.borrow();
        match key.and_then(|key| thumbnails.get(&key)) {
            Some(Thumbnail::Ready(texture, _) | Thumbnail::Loading(Some(texture))) => {
                let (width, height) = (texture.width(), texture.height());
                let frame = contain(cell, f64::from(width), f64::from(height));
                (Some(texture.clone()), frame)
            }
            _ => (None, cell),
        }
    }

    /// Scroll to `target`, or as far as the strip goes.
    fn glide_to(&self, target: f64) {
        let Some(adjustment) = self.imp().adjustment.borrow().clone() else {
            return;
        };
        let end = adjustment.upper() - adjustment.page_size();
        let target = target.clamp(0.0, end.max(0.0));
        if !self.animates() {
            self.stop_scroll();
            adjustment.set_value(target);
            return;
        }
        let now = adjustment.value();
        {
            let mut motion = self.imp().motion.borrow_mut();
            let spring = motion.scroll.map_or(Spring::at(now), |it| it.spring);
            motion.scroll = Some(Scroll {
                spring,
                target,
                left_at: now,
            });
        }
        self.start_steps();
    }

    /// Scroll `distance` on from where the strip is going.
    fn glide_by(&self, distance: f64) {
        let going = self.imp().motion.borrow().scroll.map(|it| it.target);
        self.glide_to(going.unwrap_or(self.viewport().0) + distance);
    }

    /// The outline goes to the current photo, from where it is now.
    fn glide_outline(&self) {
        let Some(from) = self.imp().outline.get().filter(|_| self.animates()) else {
            self.stop_outline();
            return;
        };
        self.imp()
            .motion
            .borrow_mut()
            .outline
            .get_or_insert_with(|| {
                [from.x(), from.y(), from.width(), from.height()]
                    .map(|it| Spring::at(f64::from(it)))
            });
        self.start_steps();
    }

    fn stop_scroll(&self) {
        self.imp().motion.borrow_mut().scroll = None;
    }

    /// The photos' places changed: the outline is on the current one, and
    /// what the pointer had marked is gone.
    fn stop_outline(&self) {
        let mut motion = self.imp().motion.borrow_mut();
        motion.outline = None;
        motion.pointed = Pointed::default();
    }

    fn animates(&self) -> bool {
        self.is_mapped() && self.settings().is_gtk_enable_animations()
    }

    fn start_steps(&self) {
        let Some(clock) = self.frame_clock() else {
            return;
        };
        let stepped = &mut self.imp().motion.borrow_mut().stepped;
        if stepped.is_none() {
            *stepped = Some(clock.frame_time());
            self.add_tick_callback(|track, clock| track.step(clock.frame_time()));
        }
    }

    fn step(&self, now: i64) -> glib::ControlFlow {
        let imp = self.imp();
        let Some(adjustment) = imp.adjustment.borrow().clone() else {
            return glib::ControlFlow::Break;
        };
        if !self.is_mapped() {
            imp.motion.take();
            return glib::ControlFlow::Break;
        }
        let current = imp.current.get();
        let goal = (current < imp.photos.borrow().len()).then(|| self.place(current).1);
        let mut motion = imp.motion.borrow_mut();
        // After a stall it goes on from where it was, without a leap.
        let since = now - motion.stepped.replace(now).unwrap_or(now);
        let seconds = (since as f64 / 1e6).clamp(0.0, 0.05);
        if let (Some(springs), Some(goal)) = (&mut motion.outline, goal) {
            let goal = [goal.x(), goal.y(), goal.width(), goal.height()];
            let mut arrived = true;
            for (spring, goal) in springs.iter_mut().zip(goal) {
                arrived &= spring.step(f64::from(goal), seconds, FOLLOW);
            }
            if arrived {
                motion.outline = None;
            }
        } else {
            motion.outline = None;
        }
        let at = adjustment.value();
        let mut scroll = motion.scroll.filter(|it| (it.left_at - at).abs() < 0.5);
        let mut scrolled = None;
        if let Some(moving) = &mut scroll {
            let arrived = moving.spring.step(moving.target, seconds, FOLLOW);
            scrolled = Some((moving.spring.value, arrived));
        }
        motion.scroll = scroll;
        drop(motion);
        // This redraws and loads, which must find the motion free.
        if let Some((value, arrived)) = scrolled {
            adjustment.set_value(value);
            let mut motion = imp.motion.borrow_mut();
            match &mut motion.scroll {
                Some(_) if arrived => motion.scroll = None,
                Some(scroll) => scroll.left_at = adjustment.value(),
                None => {}
            }
        }
        self.queue_draw();
        let on = self.under_pointer();
        let mut motion = imp.motion.borrow_mut();
        let fading = motion.pointed.step(on, seconds, true);
        if motion.scroll.is_none() && motion.outline.is_none() && !fading {
            motion.stepped = None;
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    }

    /// The photo under the pointer. None while the strip glides: photos that
    /// slide past are not marked, as in the galleries.
    fn under_pointer(&self) -> Option<usize> {
        let imp = self.imp();
        if imp.motion.borrow().scroll.is_some() || imp.scroll_pending.get() {
            return None;
        }
        let x = self.viewport().0 + imp.pointer.get()?;
        imp.layout.borrow().at(x)
    }

    /// The pointer, or the strip under it, has moved.
    fn point(&self) {
        let on = self.under_pointer();
        let animate = self.animates();
        let fading = self
            .imp()
            .motion
            .borrow_mut()
            .pointed
            .step(on, 0.0, animate);
        if fading {
            self.start_steps();
        } else {
            self.queue_draw();
        }
    }

    /// The mark round the photo under the pointer, as the galleries have it
    /// (`photo_wall.css`): where the strip's other outlines go, and a thin
    /// line inside it.
    fn draw_pointed(
        &self,
        snapshot: &gtk::Snapshot,
        frame: &graphene::Rect,
        radius: f32,
        level: f32,
    ) {
        if level <= 0.0 {
            return;
        }
        let radius = fitting_radius(frame, radius);
        #[allow(deprecated)] // Theme colour lookup has no GTK 4.12 replacement.
        let colour = |name: &str| {
            let named = self.style_context().lookup_color(name);
            named.unwrap_or_else(|| self.color())
        };
        for (grow, width, name, alpha) in [
            (0.0, 1.0, "pic_photo_pointed_line", 0.8),
            (2.0, 2.0, "pic_photo_pointed", 1.0),
        ] {
            let colour = colour(name);
            let colour = colour.with_alpha(alpha * level * colour.alpha());
            let edge = graphene::Rect::new(
                frame.x() - grow,
                frame.y() - grow,
                frame.width() + 2.0 * grow,
                frame.height() + 2.0 * grow,
            );
            let radius = if radius > 0.0 { radius + grow } else { 0.0 };
            let edge = gsk::RoundedRect::from_rect(edge, radius);
            snapshot.append_border(&edge, &[width; 4], &[colour; 4]);
        }
    }

    /// The part of the track on screen.
    fn viewport(&self) -> (f64, f64) {
        match self.imp().adjustment.borrow().as_ref() {
            Some(adjustment) => (
                adjustment.value(),
                adjustment.value() + adjustment.page_size(),
            ),
            None => (0.0, 0.0),
        }
    }

    /// The corners every thumbnail has now, from the theme and Settings >
    /// Interface > Corner style. GTK has no getter for a CSS radius, so it is
    /// read from how the hidden thumbnail draws; a change of style redraws
    /// that one, and the strip with it.
    fn corner_radius(&self) -> f32 {
        let drawn = gtk::Snapshot::new();
        self.snapshot_child(&self.imp().corner, &drawn);
        drawn
            .to_node()
            .and_then(|node| rounded_by(&node))
            .unwrap_or(0.0)
    }

    /// Rating bottom left, favourite top right, edited top left, video bottom
    /// right.
    fn draw_badges(&self, snapshot: &gtk::Snapshot, photo: &PhotoObject, frame: &graphene::Rect) {
        const SIZE: f32 = 14.0;
        const INSET: f32 = 2.0;
        let (left, top) = (frame.x() + INSET, frame.y() + INSET);
        let right = frame.x() + frame.width() - INSET;
        let bottom = frame.y() + frame.height() - INSET;
        if photo.favorite() {
            self.draw_badge(snapshot, icons::FAVOURITE, right - SIZE, top, None);
        }
        let recipe = photo.edit_recipe();
        if !recipe.is_empty() && !crate::edit::EditRecipe::decode(&recipe).is_default() {
            self.draw_badge(snapshot, icons::EDIT, left, top, None);
        }
        let rating = photo.rating();
        if rating > 0 {
            self.draw_badge(snapshot, icons::RATED, left, bottom - SIZE, Some(rating));
        }
        if photo.is_clip() {
            self.draw_badge(snapshot, icons::VIDEO, right - SIZE, bottom - SIZE, None);
        }
    }

    fn draw_badge(
        &self,
        snapshot: &gtk::Snapshot,
        icon: &str,
        x: f32,
        y: f32,
        number: Option<i32>,
    ) {
        const SIZE: f32 = 14.0;
        const ICON: i32 = 10;
        let white = gdk::RGBA::WHITE;
        let width = if number.is_some() { 24.0 } else { SIZE };
        let pill = gsk::RoundedRect::from_rect(graphene::Rect::new(x, y, width, SIZE), SIZE / 2.0);
        snapshot.push_rounded_clip(&pill);
        snapshot.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, 0.62), pill.bounds());
        snapshot.pop();
        let icon = gtk::IconTheme::for_display(&self.display()).lookup_icon(
            icon,
            &[],
            ICON,
            self.scale_factor(),
            self.direction(),
            gtk::IconLookupFlags::FORCE_SYMBOLIC,
        );
        snapshot.save();
        snapshot.translate(&graphene::Point::new(x + 2.0, y + 2.0));
        icon.snapshot_symbolic(snapshot, f64::from(ICON), f64::from(ICON), &[white; 4]);
        snapshot.restore();
        if let Some(number) = number {
            let text = self.create_pango_layout(Some(&number.to_string()));
            let mut font = gtk::pango::FontDescription::new();
            font.set_weight(gtk::pango::Weight::Bold);
            font.set_absolute_size(10.0 * f64::from(gtk::pango::SCALE));
            text.set_font_description(Some(&font));
            let (_, height) = text.pixel_size();
            snapshot.save();
            snapshot.translate(&graphene::Point::new(
                x + 14.0,
                y + (SIZE - height as f32) / 2.0,
            ));
            snapshot.append_layout(&text, &white);
            snapshot.restore();
        }
    }

    /// The photos to load, the ones on screen first, then half a screen to
    /// each side.
    fn wanted(&self) -> Vec<usize> {
        let layout = self.imp().layout.borrow();
        let (from, to) = self.viewport();
        let margin = (to - from) / 2.0;
        let visible = layout.between(from, to);
        let near = layout.between(from - margin, to + margin);
        visible
            .clone()
            .chain(visible.end..near.end)
            .chain((near.start..visible.start).rev())
            .collect()
    }

    /// Start the next loads for the current viewport.
    fn pump(&self) {
        let imp = self.imp();
        if !self.is_mapped() || imp.scroll_pending.get() {
            return;
        }
        let photos = imp.photos.borrow();
        let wanted: Vec<(String, &PhotoObject)> = self
            .wanted()
            .into_iter()
            .filter_map(|index| Some((photos[index].presentation_key()?, &photos[index])))
            .collect();
        {
            let mut thumbnails = imp.thumbnails.borrow_mut();
            if thumbnails.len() > KEEP_THUMBNAILS {
                let keep: HashSet<&String> = wanted.iter().map(|(key, _)| key).collect();
                thumbnails.retain(|key, thumbnail| {
                    matches!(thumbnail, Thumbnail::Loading(_)) || keep.contains(key)
                });
            }
        }
        let size = LOAD_SIZES
            .into_iter()
            .find(|size| *size >= imp.size.get())
            .unwrap_or(MAX_SIZE);
        for (key, photo) in wanted {
            if imp.loads.get() >= MAX_LOADS {
                break;
            }
            let landed =
                !imp.landed.borrow().is_empty() && imp.landed.borrow().contains(&photo.path());
            let retries = match imp.thumbnails.borrow().get(&key) {
                None => 0,
                // Read before the new one landed: once more when it is done.
                Some(Thumbnail::Loading(_)) => continue,
                Some(_) if landed => 0,
                Some(Thumbnail::Waiting(retries)) if !imp.retry_pending.get() => *retries,
                // The strip has grown past what this one was loaded for.
                Some(Thumbnail::Ready(_, loaded)) if *loaded < size => 0,
                Some(_) => continue,
            };
            let Some(request) = request_for(photo, size, self.scale_factor()) else {
                continue;
            };
            if landed {
                imp.landed.borrow_mut().remove(&photo.path());
            }
            {
                let mut thumbnails = imp.thumbnails.borrow_mut();
                let smaller = match thumbnails.remove(&key) {
                    Some(Thumbnail::Ready(texture, _)) => Some(texture),
                    _ => None,
                };
                thumbnails.insert(key.clone(), Thumbnail::Loading(smaller));
            }
            imp.loads.set(imp.loads.get() + 1);
            let track = self.downgrade();
            glib::MainContext::default().spawn_local(async move {
                let outcome = gio::spawn_blocking(move || load(request)).await;
                if let Some(track) = track.upgrade() {
                    track.loaded(
                        key,
                        outcome.unwrap_or(DisplayOutcome::Failed),
                        size,
                        retries,
                    );
                }
            });
        }
    }

    fn loaded(&self, key: String, outcome: DisplayOutcome, size: i32, retries: u32) {
        let imp = self.imp();
        imp.loads.set(imp.loads.get() - 1);
        let smaller = match imp.thumbnails.borrow_mut().remove(&key) {
            Some(Thumbnail::Loading(smaller)) => smaller,
            _ => None,
        };
        let thumbnail = match (outcome, smaller) {
            (outcome, Some(smaller)) if !matches!(outcome, DisplayOutcome::Loaded { .. }) => {
                Thumbnail::Ready(smaller, size)
            }
            (outcome, _) => self.thumbnail_of(outcome, size, retries),
        };
        imp.thumbnails.borrow_mut().insert(key, thumbnail);
        self.queue_draw();
        self.pump();
    }

    fn thumbnail_of(&self, outcome: DisplayOutcome, size: i32, retries: u32) -> Thumbnail {
        let imp = self.imp();
        match outcome {
            DisplayOutcome::Loaded {
                width,
                height,
                pixels,
                ..
            } => Thumbnail::Ready(
                gdk::MemoryTexture::new(
                    width,
                    height,
                    gdk::MemoryFormat::R8g8b8a8,
                    &glib::Bytes::from_owned(pixels),
                    width as usize * 4,
                )
                .upcast(),
                size,
            ),
            DisplayOutcome::Missing if retries < MAX_RETRIES => {
                if !imp.retry_pending.replace(true) {
                    let track = self.downgrade();
                    glib::timeout_add_local_once(RETRY, move || {
                        if let Some(track) = track.upgrade() {
                            track.imp().retry_pending.set(false);
                            track.pump();
                        }
                    });
                }
                Thumbnail::Waiting(retries + 1)
            }
            DisplayOutcome::Missing | DisplayOutcome::Failed => Thumbnail::Failed,
        }
    }
}

#[cfg(test)]
impl Track {
    pub fn photo_count(&self) -> usize {
        self.imp().photos.borrow().len()
    }

    pub fn thumbnail_count(&self) -> usize {
        self.imp().thumbnails.borrow().len()
    }

    pub fn on_screen(&self) -> usize {
        let (from, to) = self.viewport();
        self.imp().layout.borrow().between(from, to).len()
    }

    /// Where the thumbnail at `index` is, in the track.
    pub fn cell(&self, index: usize) -> (f64, f64) {
        self.imp().layout.borrow().cells[index]
    }

    pub fn picked(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self.imp().picked.borrow().iter().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// The current position and the one beside it.
    pub fn shown(&self) -> (usize, Option<usize>) {
        (self.imp().current.get(), self.imp().beside.get())
    }

    /// The height the thumbnail of `index` was loaded for.
    pub fn loaded_for(&self, index: usize) -> Option<i32> {
        let key = self.imp().photos.borrow()[index].presentation_key()?;
        match self.imp().thumbnails.borrow().get(&key)? {
            Thumbnail::Ready(_, size) => Some(*size),
            _ => None,
        }
    }

    pub fn ready_on_screen(&self) -> usize {
        let imp = self.imp();
        let (from, to) = self.viewport();
        let (photos, thumbnails) = (imp.photos.borrow(), imp.thumbnails.borrow());
        imp.layout
            .borrow()
            .between(from, to)
            .filter_map(|index| photos[index].presentation_key())
            .filter(|key| matches!(thumbnails.get(key), Some(Thumbnail::Ready(..))))
            .count()
    }
}

// ----- The strip -----

fn layout_of(size: i32, photos: &[PhotoObject]) -> StripLayout {
    let ratios = photos.iter().map(PhotoObject::photo_wall_aspect_ratio);
    StripLayout::new(f64::from(size), ratios)
}

/// The strip's top edge, which drags to a new height.
fn grip(resized: impl Fn() + 'static) -> gtk::Box {
    let grip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    grip.set_height_request(GRIP);
    grip.set_valign(gtk::Align::Start);
    grip.set_cursor_from_name(Some("ns-resize"));
    let drag = gtk::GestureDrag::new();
    // In the window: the grip itself moves with the edge.
    let pointer = |drag: &gtk::GestureDrag, offset: f64| {
        let widget = drag.widget()?;
        let (_, y) = drag.start_point()?;
        let point = graphene::Point::new(0.0, (y + offset) as f32);
        Some(widget.compute_point(&widget.root()?, &point)?.y())
    };
    // The size and the pointer's height in the window when the drag began.
    let began = Rc::new(Cell::new(None));
    drag.connect_drag_begin({
        let began = began.clone();
        move |drag, _, _| began.set(pointer(drag, 0.0).map(|y| (SIZE.get(), y)))
    });
    drag.connect_drag_update({
        let began = began.clone();
        move |drag, _, offset| {
            if let (Some((size, from)), Some(to)) = (began.get(), pointer(drag, offset)) {
                apply_size(size + (from - to).round() as i32);
            }
        }
    });
    drag.connect_drag_end(move |_, _, _| {
        if began.take().is_some_and(|(size, _)| size != SIZE.get()) {
            resized();
        }
    });
    grip.add_controller(drag);
    grip
}

pub struct Photostrip {
    pub root: gtk::Box,
    track: Track,
    adjustment: gtk::Adjustment,
    slide_layout: SlideLayout,
    slide: adw::SpringAnimation,
    /// The strip shows, or is sliding in.
    revealed: Cell<bool>,
    slid: RefCell<Option<Box<dyn Fn()>>>,
}

impl Photostrip {
    /// A hidden strip. `click` gets the position of a clicked photo and the
    /// keys held; `menu` a right-click, with the widget and the point in it;
    /// `resized` the end of a drag that set a new height.
    pub fn new(
        click: impl Fn(usize, gdk::ModifierType) + 'static,
        menu: impl Fn(&gtk::Widget, f64, f64) + 'static,
        resized: impl Fn() + 'static,
    ) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("photo-info-bar");
        root.add_css_class("photostrip");
        root.set_valign(gtk::Align::End);
        root.set_visible(false);
        root.set_overflow(gtk::Overflow::Hidden);
        let slide_layout: SlideLayout = glib::Object::new();
        root.set_layout_manager(Some(slide_layout.clone()));

        let track: Track = glib::Object::new();
        track.add_css_class("photostrip-track");
        track.set_has_tooltip(true);
        // A row shorter than the strip sits in its middle.
        track.set_halign(gtk::Align::Center);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hexpand(true)
            .child(&track)
            .build();
        let adjustment = scroller.hadjustment();
        // Over the padding under the thumbnails, which it leaves uncovered.
        let scrollbar = gtk::Scrollbar::new(gtk::Orientation::Horizontal, Some(&adjustment));
        scrollbar.set_valign(gtk::Align::End);
        let content = gtk::Overlay::new();
        content.set_child(Some(&scroller));
        content.add_overlay(&grip(resized));
        content.add_overlay(&scrollbar);
        root.append(&content);
        track.imp().adjustment.replace(Some(adjustment.clone()));

        let primary = gtk::GestureClick::new();
        primary.connect_released({
            let track = track.downgrade();
            move |gesture, _, x, _| {
                let index = track
                    .upgrade()
                    .and_then(|track| track.imp().layout.borrow().at(x));
                if let Some(index) = index {
                    click(index, gesture.current_event_state());
                }
            }
        });
        track.add_controller(primary);
        let pointer = gtk::EventControllerMotion::new();
        let point = |controller: &gtk::EventControllerMotion, x: Option<f64>| {
            if let Some(track) = controller.widget().and_downcast::<Track>() {
                let x = x.map(|x| x - track.viewport().0);
                track.imp().pointer.set(x);
                track.point();
            }
        };
        pointer.connect_enter(move |controller, x, _| point(controller, Some(x)));
        pointer.connect_motion(move |controller, x, _| point(controller, Some(x)));
        pointer.connect_leave(move |controller| point(controller, None));
        track.add_controller(pointer);
        let secondary = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        secondary.connect_pressed(move |gesture, _, x, y| {
            if let Some(widget) = gesture.widget() {
                menu(&widget, x, y);
            }
        });
        root.add_controller(secondary);
        track.connect_query_tooltip(|track, x, _, _, tooltip| {
            let imp = track.imp();
            let Some(index) = imp.layout.borrow().at(f64::from(x)) else {
                return false;
            };
            tooltip.set_text(Some(&imp.photos.borrow()[index].filename()));
            true
        });

        // A plain wheel (or a vertical swipe) scrolls the strip sideways; a
        // sideways swipe is the scroller's own.
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        wheel.connect_scroll({
            let adjustment = adjustment.clone();
            let track = track.downgrade();
            move |controller, dx, dy| {
                let Some(track) = track.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                if dx.abs() >= dy.abs() {
                    track.stop_scroll();
                    return glib::Propagation::Proceed;
                }
                if controller.unit() == gdk::ScrollUnit::Wheel {
                    track.glide_by(dy * 2.0 * f64::from(SIZE.get()));
                } else {
                    // A touchpad has its own glide: follow the fingers.
                    track.stop_scroll();
                    adjustment.set_value(adjustment.value() + dy);
                }
                glib::Propagation::Stop
            }
        });
        root.add_controller(wheel);

        let strip = Rc::new_cyclic(|strip: &Weak<Self>| {
            let strip = strip.clone();
            // The sidebar's spring (libadwaita's AdwOverlaySplitView).
            let slide = adw::SpringAnimation::new(
                &root,
                0.0,
                1.0,
                adw::SpringParams::new(1.0, 0.5, 500.0),
                adw::CallbackAnimationTarget::new({
                    let strip = strip.clone();
                    move |progress| {
                        if let Some(strip) = strip.upgrade() {
                            strip.set_progress(progress);
                        }
                    }
                }),
            );
            slide.connect_done(move |_| {
                if let Some(strip) = strip.upgrade() {
                    strip.root.set_visible(strip.revealed.get());
                    strip.notify_slid();
                }
            });
            Self {
                root,
                track,
                adjustment,
                slide_layout,
                slide,
                revealed: Cell::new(false),
                slid: RefCell::new(None),
            }
        });
        // Shown again: start at the current photo, wherever it was scrolled.
        strip.track.connect_map({
            let strip = Rc::downgrade(&strip);
            move |track| {
                if let Some(strip) = strip.upgrade() {
                    strip.track.stop_outline();
                    strip.scroll_to_current(false);
                }
                track.pump();
            }
        });
        strip.adjustment.connect_value_changed({
            let track = strip.track.downgrade();
            move |_| {
                if let Some(track) = track.upgrade() {
                    track.point();
                    track.queue_draw();
                    track.pump();
                }
            }
        });
        // New photos or a new width are being laid out. Scrolling inside the
        // layout would leave the scroller waiting for another one, undrawn.
        strip.adjustment.connect_changed({
            let strip = Rc::downgrade(&strip);
            move |adjustment| {
                // Not its visibility: that would ask for another layout.
                let scrolls = adjustment.upper() > adjustment.page_size();
                scrollbar.set_opacity(if scrolls { 1.0 } else { 0.0 });
                scrollbar.set_can_target(scrolls);
                if let Some(strip) = strip.upgrade() {
                    if !strip.track.imp().scroll_pending.get() {
                        strip.track.queue_draw();
                        strip.track.pump();
                        return;
                    }
                    let strip = Rc::downgrade(&strip);
                    glib::idle_add_local_full(glib::Priority::HIGH, move || {
                        if let Some(strip) = strip.upgrade() {
                            if strip.track.imp().scroll_pending.get() {
                                strip.scroll_to_current(false);
                                strip.track.queue_draw();
                                strip.track.pump();
                            }
                        }
                        glib::ControlFlow::Break
                    });
                }
            }
        });
        strip
    }

    /// Show or hide the strip; `animated` slides it, as the sidebar does.
    /// Without, a slide that is already bringing it in goes on.
    pub fn reveal(&self, revealed: bool, animated: bool) {
        let changed = self.revealed.replace(revealed) != revealed;
        let sliding = self.slide.state() == adw::AnimationState::Playing;
        if !changed && (!sliding || animated || revealed) {
            return;
        }
        let from = if sliding {
            self.slide_layout.imp().progress.get()
        } else {
            f64::from(u8::from(!revealed))
        };
        self.slide.pause();
        if !animated {
            self.set_progress(1.0);
            self.root.set_visible(revealed);
            return;
        }
        self.set_progress(from);
        self.root.set_visible(true);
        self.slide.set_value_from(from);
        self.slide.set_value_to(f64::from(u8::from(revealed)));
        // Straight to the end when animations are off or nothing is on
        // screen.
        self.slide.play();
    }

    /// The height of the strip on screen while it slides.
    pub fn sliding_height(&self) -> Option<i32> {
        (self.slide.state() == adw::AnimationState::Playing)
            .then(|| 1 + slid(height() - 1, self.slide_layout.imp().progress.get()))
    }

    /// Called for every step of a slide and at its end.
    pub fn set_slid_handler(&self, handler: impl Fn() + 'static) {
        self.slid.replace(Some(Box::new(handler)));
    }

    fn set_progress(&self, progress: f64) {
        self.slide_layout.imp().progress.set(progress);
        self.root.queue_resize();
        self.notify_slid();
    }

    fn notify_slid(&self) {
        if let Some(handler) = self.slid.borrow().as_ref() {
            handler();
        }
    }

    /// Show `photos` with the one at `current` highlighted. Call it after
    /// anything about them changed (order, marks, edits, position): a new
    /// current photo is scrolled into view, otherwise the strip stays where
    /// the user scrolled it.
    pub fn show(&self, photos: Vec<PhotoObject>, current: usize) {
        let imp = self.track.imp();
        let same_photos = *imp.photos.borrow() == photos;
        let moved = imp.current.replace(current) != current;
        let layout = layout_of(imp.size.get(), &photos);
        let resized = imp.layout.borrow().cells != layout.cells;
        imp.photos.replace(photos);
        imp.layout.replace(layout);
        if resized {
            self.track.queue_resize();
        }
        if resized || !same_photos {
            self.track.stop_outline();
        } else if moved {
            self.track.glide_outline();
        }
        if !same_photos {
            self.scroll_to_current(false);
        } else if moved {
            self.scroll_to_current(true);
        }
        self.track.queue_draw();
        self.track.pump();
    }

    /// Move to the photo at `current`, with the one at `beside` marked as
    /// shown next to it. Cheap: the photos stay those of the last `show`.
    pub fn show_position(&self, current: usize, beside: Option<usize>) {
        let imp = self.track.imp();
        imp.beside.set(beside);
        if imp.current.replace(current) != current {
            self.track.glide_outline();
            self.scroll_to_current(true);
        }
        self.track.queue_draw();
        self.track.pump();
    }

    /// Where the current photo's outline was last drawn along the strip.
    #[cfg(test)]
    pub fn outline_at(&self) -> f32 {
        self.track.imp().outline.get().map_or(0.0, |it| it.x())
    }

    #[cfg(test)]
    pub fn track(&self) -> &Track {
        &self.track
    }

    /// What the strip has loaded of the photo at `index`, with its edits.
    pub fn thumbnail(&self, index: usize) -> Option<gdk::Texture> {
        let imp = self.track.imp();
        let key = imp.photos.borrow().get(index)?.presentation_key()?;
        match imp.thumbnails.borrow().get(&key)? {
            Thumbnail::Ready(texture, _) | Thumbnail::Loading(Some(texture)) => {
                Some(texture.clone())
            }
            _ => None,
        }
    }

    /// Mark these photos as picked.
    pub fn show_picked(&self, ids: HashSet<i64>) {
        if *self.track.imp().picked.borrow() != ids {
            self.track.imp().picked.replace(ids);
            self.track.queue_draw();
        }
    }

    /// Take over a new thumbnail height, with the current photo in view.
    pub fn fit_height(&self) {
        let imp = self.track.imp();
        if imp.size.replace(SIZE.get()) == SIZE.get() {
            return;
        }
        let layout = layout_of(SIZE.get(), &imp.photos.borrow());
        imp.layout.replace(layout);
        imp.resizing.set(true);
        self.track.stop_outline();
        self.track.queue_resize();
        self.scroll_to_current(false);
        self.track.queue_draw();
        self.track.pump();
    }

    fn scroll_to_current(&self, animated: bool) {
        let imp = self.track.imp();
        let layout = imp.layout.borrow();
        let page = self.adjustment.page_size();
        let laid_out = page > 1.0
            && self.root.is_mapped()
            && (self.adjustment.upper() - layout.total.ceil().max(page)).abs() < 1.0;
        imp.scroll_pending.set(!laid_out);
        if !laid_out {
            self.track.stop_scroll();
            return;
        }
        imp.resizing.set(false);
        let target = layout.scroll_to(imp.current.get(), page);
        drop(layout);
        if animated {
            self.track.glide_to(target);
        } else {
            self.track.stop_scroll();
            self.adjustment.set_value(target);
        }
    }
}

#[cfg(test)]
#[path = "photostrip_tests.rs"]
mod tests;
