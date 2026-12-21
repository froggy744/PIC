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
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use libadwaita as adw;
use libadwaita::prelude::*;
use rusqlite::Connection;

use crate::photo_object::PhotoObject;
use crate::thumbnail_display::{self, DisplayOutcome, DisplayRequest};
use crate::toolbar_action::icons;

const KEY: &str = "show-photostrip";

const THUMB_HEIGHT: f64 = 64.0;
const PADDING: f64 = 8.0;
const GAP: f64 = 6.0;
/// The strip's height with its divider.
pub const HEIGHT: i32 = 81;
/// Bounds of a thumbnail's cell; a more extreme photo is shown whole inside.
const MIN_WIDTH: f64 = 24.0;
const MAX_WIDTH: f64 = 256.0;

const MAX_LOADS: usize = 3;
/// Loaded thumbnails kept before those away from the viewport are dropped.
const KEEP_THUMBNAILS: usize = 400;
/// How often a thumbnail that is still being created is looked for.
const RETRY: Duration = Duration::from_secs(1);
const MAX_RETRIES: u32 = 10;

// ----- The saved choice -----

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(true) };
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
        let changed = CHANGED.with(|slot| slot.borrow().clone());
        if let Some(changed) = changed {
            changed();
        }
    }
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

/// Called after the strip was turned on or off (one listener: the window).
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
    fn new(aspect_ratios: impl Iterator<Item = f64>) -> Self {
        let mut x = PADDING;
        let cells: Vec<_> = aspect_ratios
            .map(|ratio| {
                let width = (THUMB_HEIGHT * ratio).round().clamp(MIN_WIDTH, MAX_WIDTH);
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

// ----- Thumbnails -----

enum Thumbnail {
    Loading,
    Ready(gdk::Texture),
    /// Not in the cache yet; looked for this many times.
    Waiting(u32),
    Failed,
}

/// Off the GTK thread: the cached thumbnail with its edits. A photo without
/// one is queued for the gallery's thumbnail generator, which reads a RAW's
/// embedded preview.
fn load(request: DisplayRequest) -> DisplayOutcome {
    let outcome = thumbnail_display::load_cached_display_thumbnail(&request);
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

fn request_for(photo: &PhotoObject, scale: i32) -> Option<DisplayRequest> {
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
    request.target_short_edge = Some(THUMB_HEIGHT as u32 * scale.max(1) as u32);
    Some(request)
}

// ----- The drawn track -----

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Track {
        pub photos: RefCell<Vec<PhotoObject>>,
        pub current: Cell<usize>,
        pub(super) layout: RefCell<StripLayout>,
        pub(super) thumbnails: RefCell<HashMap<String, Thumbnail>>,
        pub loads: Cell<usize>,
        pub retry_pending: Cell<bool>,
        pub adjustment: RefCell<Option<gtk::Adjustment>>,
        /// The current photo still has to be scrolled into view: the strip
        /// was not laid out yet for its photos. Nothing is drawn until then.
        pub scroll_pending: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Track {
        const NAME: &'static str = "PicPhotostripTrack";
        type Type = super::Track;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Track {}

    impl WidgetImpl for Track {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let size = if orientation == gtk::Orientation::Horizontal {
                self.layout.borrow().total.ceil() as i32
            } else {
                (THUMB_HEIGHT + 2.0 * PADDING) as i32
            };
            (size, size, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if self.scroll_pending.get() {
                return;
            }
            let track = self.obj();
            let photos = self.photos.borrow();
            let layout = self.layout.borrow();
            let thumbnails = self.thumbnails.borrow();
            let (from, to) = track.viewport();
            for index in layout.between(from, to) {
                let (x, width) = layout.cells[index];
                let photo = &photos[index];
                let cell = graphene::Rect::new(
                    x as f32,
                    PADDING as f32,
                    width as f32,
                    THUMB_HEIGHT as f32,
                );
                let thumbnail = photo.presentation_key();
                let texture = match thumbnail.and_then(|key| thumbnails.get(&key)) {
                    Some(Thumbnail::Ready(texture)) => Some(texture),
                    _ => None,
                };
                let frame = match texture {
                    Some(texture) => {
                        let frame = contain(
                            cell,
                            f64::from(texture.width()),
                            f64::from(texture.height()),
                        );
                        snapshot.append_scaled_texture(
                            texture,
                            gsk::ScalingFilter::Trilinear,
                            &frame,
                        );
                        frame
                    }
                    None => {
                        snapshot.append_color(&gdk::RGBA::new(0.5, 0.5, 0.5, 0.25), &cell);
                        cell
                    }
                };
                track.draw_badges(snapshot, photo, &frame);
                if index == self.current.get() {
                    let outline = graphene::Rect::new(
                        frame.x() - 2.0,
                        frame.y() - 2.0,
                        frame.width() + 4.0,
                        frame.height() + 4.0,
                    );
                    snapshot.append_border(
                        &gsk::RoundedRect::from_rect(outline, 2.0),
                        &[2.0; 4],
                        &[track.color(); 4],
                    );
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct Track(ObjectSubclass<imp::Track>) @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Track {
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

    /// Rating bottom left, favourite top right, edited top left.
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
                    matches!(thumbnail, Thumbnail::Loading) || keep.contains(key)
                });
            }
        }
        for (key, photo) in wanted {
            if imp.loads.get() >= MAX_LOADS {
                break;
            }
            let retries = match imp.thumbnails.borrow().get(&key) {
                None => 0,
                Some(Thumbnail::Waiting(retries)) if !imp.retry_pending.get() => *retries,
                Some(_) => continue,
            };
            let Some(request) = request_for(photo, self.scale_factor()) else {
                continue;
            };
            imp.thumbnails
                .borrow_mut()
                .insert(key.clone(), Thumbnail::Loading);
            imp.loads.set(imp.loads.get() + 1);
            let track = self.downgrade();
            glib::MainContext::default().spawn_local(async move {
                let outcome = gio::spawn_blocking(move || load(request)).await;
                if let Some(track) = track.upgrade() {
                    track.loaded(key, outcome.unwrap_or(DisplayOutcome::Failed), retries);
                }
            });
        }
    }

    fn loaded(&self, key: String, outcome: DisplayOutcome, retries: u32) {
        let imp = self.imp();
        imp.loads.set(imp.loads.get() - 1);
        let thumbnail = match outcome {
            DisplayOutcome::Loaded {
                width,
                height,
                pixels,
            } => Thumbnail::Ready(
                gdk::MemoryTexture::new(
                    width,
                    height,
                    gdk::MemoryFormat::R8g8b8a8,
                    &glib::Bytes::from_owned(pixels),
                    width as usize * 4,
                )
                .upcast(),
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
        };
        imp.thumbnails.borrow_mut().insert(key, thumbnail);
        self.queue_draw();
        self.pump();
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

    pub fn ready_on_screen(&self) -> usize {
        let imp = self.imp();
        let (from, to) = self.viewport();
        let (photos, thumbnails) = (imp.photos.borrow(), imp.thumbnails.borrow());
        imp.layout
            .borrow()
            .between(from, to)
            .filter_map(|index| photos[index].presentation_key())
            .filter(|key| matches!(thumbnails.get(key), Some(Thumbnail::Ready(_))))
            .count()
    }
}

// ----- The strip -----

pub struct Photostrip {
    pub root: gtk::Box,
    track: Track,
    adjustment: gtk::Adjustment,
    animation: adw::TimedAnimation,
}

impl Photostrip {
    /// A hidden strip. `open` gets the position of a clicked photo; `menu`
    /// a right-click, with the widget and the point in it.
    pub fn new(
        open: impl Fn(usize) + 'static,
        menu: impl Fn(&gtk::Widget, f64, f64) + 'static,
    ) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("photo-info-bar");
        root.add_css_class("photostrip");
        root.set_valign(gtk::Align::End);
        root.set_visible(false);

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
        content.add_overlay(&scrollbar);
        root.append(&content);
        track.imp().adjustment.replace(Some(adjustment.clone()));
        let animation = adw::TimedAnimation::new(
            &track,
            0.0,
            0.0,
            200,
            adw::PropertyAnimationTarget::new(&adjustment, "value"),
        );
        animation.set_easing(adw::Easing::EaseOutCubic);

        let click = gtk::GestureClick::new();
        click.connect_released({
            let track = track.downgrade();
            move |_, _, x, _| {
                let index = track
                    .upgrade()
                    .and_then(|track| track.imp().layout.borrow().at(x));
                if let Some(index) = index {
                    open(index);
                }
            }
        });
        track.add_controller(click);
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
            let (adjustment, animation) = (adjustment.clone(), animation.downgrade());
            move |controller, dx, dy| {
                if let Some(animation) = animation.upgrade() {
                    animation.pause();
                }
                if dx.abs() >= dy.abs() {
                    return glib::Propagation::Proceed;
                }
                let step = if controller.unit() == gdk::ScrollUnit::Wheel {
                    2.0 * THUMB_HEIGHT
                } else {
                    1.0
                };
                adjustment.set_value(adjustment.value() + dy * step);
                glib::Propagation::Stop
            }
        });
        root.add_controller(wheel);

        let strip = Rc::new(Self {
            root,
            track,
            adjustment,
            animation,
        });
        // Shown again: start at the current photo, wherever it was scrolled.
        strip.track.connect_map({
            let strip = Rc::downgrade(&strip);
            move |track| {
                if let Some(strip) = strip.upgrade() {
                    strip.scroll_to_current(false);
                }
                track.pump();
            }
        });
        strip.adjustment.connect_value_changed({
            let track = strip.track.downgrade();
            move |_| {
                if let Some(track) = track.upgrade() {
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

    /// Show `photos` with the one at `current` highlighted. Call it after
    /// anything about them changed (order, marks, edits, position): a new
    /// current photo is scrolled into view, otherwise the strip stays where
    /// the user scrolled it.
    pub fn show(&self, photos: Vec<PhotoObject>, current: usize) {
        let imp = self.track.imp();
        let same_photos = *imp.photos.borrow() == photos;
        let moved = imp.current.replace(current) != current;
        let layout = StripLayout::new(photos.iter().map(PhotoObject::photo_wall_aspect_ratio));
        let resized = imp.layout.borrow().cells != layout.cells;
        imp.photos.replace(photos);
        imp.layout.replace(layout);
        if resized {
            self.track.queue_resize();
        }
        if !same_photos {
            self.scroll_to_current(false);
        } else if moved {
            self.scroll_to_current(true);
        }
        self.track.queue_draw();
        self.track.pump();
    }

    fn scroll_to_current(&self, animated: bool) {
        self.animation.pause();
        let imp = self.track.imp();
        let layout = imp.layout.borrow();
        let page = self.adjustment.page_size();
        let laid_out = page > 1.0
            && self.root.is_mapped()
            && (self.adjustment.upper() - layout.total.ceil().max(page)).abs() < 1.0;
        imp.scroll_pending.set(!laid_out);
        if !laid_out {
            return;
        }
        let target = layout.scroll_to(imp.current.get(), page);
        drop(layout);
        if animated {
            self.animation.set_value_from(self.adjustment.value());
            self.animation.set_value_to(target);
            self.animation.play();
        } else {
            self.adjustment.set_value(target);
        }
    }
}

#[cfg(test)]
#[path = "photostrip_tests.rs"]
mod tests;
