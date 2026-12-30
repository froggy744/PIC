//! Photo proxy: one small copy of the photo being edited, with every
//! adjustment applied (#307). The histogram and the navigator show it.
//!
//! The editor's live picture may exist only on the GPU, so nothing is read
//! back from it. A worker keeps one small copy of the photo and runs it
//! through the shared render chokepoint (`render::render_sized`), which gives
//! the same answer in GPU and CPU mode and costs the same for a photo of any
//! size. Text, overlays and drawings are left out: the proxy is the photo.
//!
//! [`ProxyFeed`] is the editor's side: it asks for the newest edit while
//! someone is looking and tells them when a frame arrived.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};

use gtk4::glib;

use super::model::EditRecipe;
use super::recipe_parts::PAINTED;
use super::render::{EditBase, NoObserver, RenderSize};
use super::white_balance::Automatic;

/// Long edge of the small copy.
const PROXY_EDGE: u32 = 512;

/// A colour with less than this share of its pixels at the end of the scale
/// is not reported as clipped: a glint or a black speck is not a mistake.
const CLIPPED_SHARE: f32 = 0.001;

/// Detail lost at one end of the scale. Measured on the small copy, so spots
/// smaller than its pixels are averaged away and not seen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clipping {
    /// Share of the photo, `0..=1`, where at least one colour is at the end.
    pub share: f32,
    /// Whether red, green and blue lose more than [`CLIPPED_SHARE`].
    pub channels: [bool; 3],
}

impl Clipping {
    pub fn is_on(&self) -> bool {
        self.channels.contains(&true)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Histogram {
    /// Pixels per level, for red, green and blue.
    channels: [[u32; 256]; 3],
    pub shadows: Clipping,
    pub highlights: Clipping,
}

impl Histogram {
    pub fn of(image: &image::RgbaImage) -> Self {
        let mut channels = [[0; 256]; 3];
        let (mut pixels, mut black, mut white) = (0u32, 0u32, 0u32);
        for pixel in image.pixels().filter(|pixel| pixel[3] >= 16) {
            for (bins, level) in channels.iter_mut().zip(pixel.0) {
                bins[level as usize] += 1;
            }
            pixels += 1;
            black += u32::from(pixel.0[..3].contains(&0));
            white += u32::from(pixel.0[..3].contains(&255));
        }
        let share = |count: u32| count as f32 / pixels.max(1) as f32;
        let clipping = |level: usize, count: u32| Clipping {
            share: share(count),
            channels: channels.map(|bins: [u32; 256]| share(bins[level]) >= CLIPPED_SHARE),
        };
        Self {
            shadows: clipping(0, black),
            highlights: clipping(255, white),
            channels,
        }
    }

    /// Bar heights in `0..=1` for red, green and blue on one shared scale.
    /// Pure black, pure white and a rare narrow spike may run off the top, so
    /// that they do not flatten everything else.
    pub fn heights(&self) -> [[f32; 256]; 3] {
        let mut inner: Vec<u32> = self
            .channels
            .iter()
            .flat_map(|bins| bins[1..255].iter().copied())
            .collect();
        inner.sort_unstable();
        let tall = inner[inner.len() * 99 / 100];
        let peak = if tall > 0 {
            tall
        } else {
            self.channels.iter().flatten().copied().max().unwrap_or(0)
        }
        .max(1) as f32;
        self.channels
            .map(|bins| bins.map(|count| (count as f32 / peak).min(1.0)))
    }
}

/// The edited photo, small, and what was counted in it.
pub struct ProxyFrame {
    pub image: image::RgbaImage,
    pub histogram: Histogram,
}

/// What to render.
#[derive(Clone, Debug, PartialEq)]
pub struct ProxyRequest {
    pub path: String,
    pub rotation: i32,
    pub recipe: EditRecipe,
    /// The RAW stage (`EditSession::raw_stage`).
    pub raw: Option<crate::develop::Scene2Settings>,
    /// Long edge of the original, 0 when unknown.
    pub source_long_edge: u32,
}

enum Job {
    Frame(ProxyRequest),
    /// The picture that colours are picked from.
    PickSource(ProxyRequest, Sender<Option<image::RgbaImage>>),
    /// The Warmth and Tint that make a point of that picture neutral.
    Neutral(ProxyRequest, (f64, f64), Sender<Option<(f32, f32)>>),
    /// Those that make the greys of the photo neutral.
    AutoWhiteBalance(ProxyRequest, Sender<Option<Automatic>>),
}

/// Renders on its own thread, newest request first; the thread and its small
/// copy go when this is dropped.
struct ProxyWorker {
    jobs: Sender<Job>,
    results: Receiver<(ProxyRequest, Option<ProxyFrame>)>,
    wanted: Option<ProxyRequest>,
    busy: bool,
}

impl ProxyWorker {
    fn spawn() -> Self {
        let (sender, jobs) = channel::<Job>();
        let (done, results) = channel();
        std::thread::spawn(move || {
            let mut proxy = None;
            while let Ok(job) = jobs.recv() {
                let mut newest = None;
                for job in std::iter::once(job).chain(jobs.try_iter()) {
                    match job {
                        Job::Frame(request) => newest = Some(request),
                        Job::PickSource(request, reply) => {
                            let _ = reply.send(render_image(&request, &mut proxy));
                        }
                        Job::Neutral(request, at, reply) => {
                            let _ = reply.send(neutral(request, at, &mut proxy));
                        }
                        Job::AutoWhiteBalance(request, reply) => {
                            let _ = reply.send(auto_white_balance(request, &mut proxy));
                        }
                    }
                }
                let Some(request) = newest else {
                    continue;
                };
                let frame = render(&request, &mut proxy);
                if done.send((request, frame)).is_err() {
                    break;
                }
            }
        });
        Self {
            jobs: sender,
            results,
            wanted: None,
            busy: false,
        }
    }

    /// Ask for a frame. Asking again for the same edit does nothing.
    fn request(&mut self, mut request: ProxyRequest) {
        request.recipe.clear(&PAINTED);
        if self.wanted.as_ref() == Some(&request) {
            return;
        }
        self.wanted = Some(request.clone());
        self.busy = self.jobs.send(Job::Frame(request)).is_ok();
    }

    /// `request` as [`PickStage::of`] made it.
    fn pick_source(&self, request: ProxyRequest) -> Receiver<Option<image::RgbaImage>> {
        let (reply, image) = channel();
        let _ = self.jobs.send(Job::PickSource(request, reply));
        image
    }

    /// The newest finished frame, if one finished since the last call.
    /// During a drag this may be a step behind the last request. The inner
    /// `None` means the photo could not be read.
    fn poll(&mut self) -> Option<Option<ProxyFrame>> {
        let (request, frame) = self.results.try_iter().last()?;
        if self.wanted.as_ref() == Some(&request) {
            self.busy = false;
        }
        Some(frame)
    }

    /// Whether the last request is still to come.
    fn busy(&self) -> bool {
        self.busy
    }
}

/// Where in the edit a colour is picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickStage {
    /// What the colour mixer is given.
    Mixer,
    /// After Warmth and Tint, before anything else that changes colour.
    WhiteBalance,
}

impl PickStage {
    /// What to render for the picture to pick from.
    fn of(self, mut request: ProxyRequest) -> ProxyRequest {
        request.recipe = match self {
            Self::Mixer => super::tone::before_mixer(&request.recipe),
            Self::WhiteBalance => super::tone::white_balance_only(&request.recipe),
        };
        request.recipe.clear(&PAINTED);
        request
    }

    /// The colour at a point, `0..=1` from the left and top edge. White
    /// balance averages 3 by 3 pixels: it needs parts of a level.
    fn colour_in(self, image: &image::RgbaImage, (x, y): (f64, f64)) -> Option<[f32; 3]> {
        let last = (
            image.width().checked_sub(1)?,
            image.height().checked_sub(1)?,
        );
        let pixel = |at: f64, last: u32| ((at * f64::from(last + 1)) as u32).min(last);
        let (x, y) = (pixel(x, last.0), pixel(y, last.1));
        // One level of noise turns a dark pixel's hue: take its neighbours too.
        let dark = image.get_pixel(x, y).0[..3].iter().all(|&level| level < 64);
        let reach = u32::from(dark || self == Self::WhiteBalance);
        let (mut sum, mut count) = ([0u32; 3], 0u32);
        for y in y.saturating_sub(reach)..=(y + reach).min(last.1) {
            for x in x.saturating_sub(reach)..=(x + reach).min(last.0) {
                let pixel = image.get_pixel(x, y).0;
                for (sum, level) in sum.iter_mut().zip(pixel) {
                    *sum += u32::from(level);
                }
                count += 1;
            }
        }
        Some(sum.map(|sum| sum as f32 / (count * 255) as f32))
    }
}

/// `request` comes from [`PickStage::of`].
fn neutral(
    mut request: ProxyRequest,
    at: (f64, f64),
    proxy: &mut Option<Base>,
) -> Option<(f32, f32)> {
    let started = std::time::Instant::now();
    let found = super::white_balance::neutralise(|warmth, tint| {
        balance(&mut request, warmth, tint);
        PickStage::WhiteBalance.colour_in(&render_image(&request, proxy)?, at)
    });
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT white_balance found={found:?} elapsed_ms={:.1}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    found
}

/// `request` comes from [`PickStage::of`].
fn auto_white_balance(mut request: ProxyRequest, proxy: &mut Option<Base>) -> Option<Automatic> {
    let started = std::time::Instant::now();
    let found = super::white_balance::automatic(|warmth, tint| {
        balance(&mut request, warmth, tint);
        render_image(&request, proxy)
    });
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT auto_white_balance found={found:?} elapsed_ms={:.1}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    found
}

/// A RAW takes Warmth and Tint in its develop, any other photo in the recipe.
fn balance(request: &mut ProxyRequest, warmth: f32, tint: f32) {
    request.recipe.temperature = warmth;
    request.recipe.tint = tint;
    if let Some(raw) = &mut request.raw {
        raw.temperature = warmth;
        raw.tint = tint;
    }
}

/// Pass the worker's answer to `done`, `None` if it has none.
fn when_answered<T: 'static>(answer: Receiver<Option<T>>, done: impl FnOnce(Option<T>) + 'static) {
    let mut done = Some(done);
    glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
        let answer = match answer.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
            answer => answer.ok().flatten(),
        };
        if let Some(done) = done.take() {
            done(answer);
        }
        glib::ControlFlow::Break
    });
}

type FoundColour = Box<dyn FnOnce([f32; 3])>;

/// The picture that colours are picked from, kept until the edit changes.
#[derive(Default)]
struct PickSource {
    request: Option<ProxyRequest>,
    /// `None` while it is being rendered, or when it cannot be read.
    image: Option<image::RgbaImage>,
    waiting: Vec<(PickStage, (f64, f64), FoundColour)>,
}

struct Viewer {
    looking: Box<dyn Fn() -> bool>,
    changed: Box<dyn Fn()>,
}

/// The editor's handle on the proxy. Clones share one feed.
#[derive(Clone)]
pub struct ProxyFeed(Rc<Feed>);

struct Feed {
    /// The edit on screen, `None` while the photo is still opening: the proxy
    /// never competes with the first preview.
    current: Box<dyn Fn() -> Option<ProxyRequest>>,
    worker: RefCell<Option<ProxyWorker>>,
    viewers: RefCell<Vec<Rc<Viewer>>>,
    frame: RefCell<Option<Rc<ProxyFrame>>>,
    pick: RefCell<PickSource>,
    polling: Cell<bool>,
}

impl Feed {
    fn show(&self, frame: Option<ProxyFrame>) {
        self.frame.replace(frame.map(Rc::new));
        let viewers = self.viewers.borrow().clone();
        for viewer in viewers {
            (viewer.changed)();
        }
    }
}

impl ProxyFeed {
    pub fn new(current: impl Fn() -> Option<ProxyRequest> + 'static) -> Self {
        Self(Rc::new(Feed {
            current: Box::new(current),
            worker: RefCell::new(Some(ProxyWorker::spawn())),
            viewers: RefCell::default(),
            frame: RefCell::default(),
            pick: RefCell::default(),
            polling: Cell::new(false),
        }))
    }

    /// `changed` runs after each new frame. Nothing is rendered unless some
    /// viewer is `looking`.
    pub fn add_viewer(&self, looking: impl Fn() -> bool + 'static, changed: impl Fn() + 'static) {
        self.0.viewers.borrow_mut().push(Rc::new(Viewer {
            looking: Box::new(looking),
            changed: Box::new(changed),
        }));
    }

    /// The photo is still opening and `picture` stands in for it: show that,
    /// small, until the first real frame. A RAW takes about a second.
    pub fn stand_in(&self, picture: &gtk4::gdk::Texture) {
        let (reply, answer) = channel();
        let picture = picture.clone();
        std::thread::spawn(move || {
            let _ = reply.send(small_copy(&picture));
        });
        let feed = Rc::downgrade(&self.0);
        when_answered(answer, move |frame| {
            let (Some(feed), Some(frame)) = (feed.upgrade(), frame) else {
                return;
            };
            if feed.frame.borrow().is_none() && feed.worker.borrow().is_some() {
                feed.show(Some(frame));
            }
        });
    }

    pub fn frame(&self) -> Option<Rc<ProxyFrame>> {
        self.0.frame.borrow().clone()
    }

    /// Find the colour at a point of the edited photo (`0..=1` from its left
    /// and top edge) and pass it to `found`: at once, or after the first point
    /// of an edit when the picture is ready. An area of a few photo pixels
    /// counts as one, as in the histogram. `found` does not run if the photo
    /// cannot be read or closes first.
    pub fn colour_at(
        &self,
        stage: PickStage,
        at: (f64, f64),
        found: impl FnOnce([f32; 3]) + 'static,
    ) {
        let Some(request) = (self.0.current)().map(|request| stage.of(request)) else {
            return;
        };
        let mut pick = self.0.pick.borrow_mut();
        if pick.request.as_ref() == Some(&request) {
            if let Some(image) = &pick.image {
                let colour = stage.colour_in(image, at);
                drop(pick);
                if let Some(colour) = colour {
                    found(colour);
                }
            } else {
                pick.waiting.push((stage, at, Box::new(found)));
            }
            return;
        }
        let answer = match self.0.worker.borrow().as_ref() {
            Some(worker) => worker.pick_source(request.clone()),
            None => return,
        };
        pick.request = Some(request.clone());
        pick.image = None;
        pick.waiting.push((stage, at, Box::new(found)));
        drop(pick);
        let feed = Rc::downgrade(&self.0);
        when_answered(answer, move |image| {
            let Some(feed) = feed.upgrade() else {
                return;
            };
            let mut pick = feed.pick.borrow_mut();
            // A newer edit has its own answer on the way.
            if pick.request.as_ref() != Some(&request) {
                return;
            }
            let found: Vec<_> = std::mem::take(&mut pick.waiting)
                .into_iter()
                .filter_map(|(stage, at, found)| {
                    Some((stage.colour_in(image.as_ref()?, at)?, found))
                })
                .collect();
            if image.is_none() {
                // Not readable now; the next point asks again.
                pick.request = None;
            }
            pick.image = image;
            drop(pick);
            for (colour, found) in found {
                found(colour);
            }
        });
    }

    /// Find the Warmth and Tint at which a point of the photo is grey, or as
    /// near as they reach, and pass them to `found`. A RAW takes several small
    /// develops. `found` does not run if the photo cannot be read or closes.
    pub fn neutral_at(&self, at: (f64, f64), found: impl FnOnce(f32, f32) + 'static) {
        let Some(request) = (self.0.current)() else {
            return;
        };
        let (reply, answer) = channel();
        let job = Job::Neutral(PickStage::WhiteBalance.of(request), at, reply);
        match self.0.worker.borrow().as_ref() {
            Some(worker) if worker.jobs.send(job).is_ok() => {}
            _ => return,
        }
        when_answered(answer, move |answer| {
            if let Some((warmth, tint)) = answer {
                found(warmth, tint);
            }
        });
    }

    /// Find the Warmth and Tint that make the greys of the photo neutral and
    /// pass them to `found`, `None` if the photo cannot be read. `false`: the
    /// photo is not open yet, and `found` does not run.
    pub fn auto_white_balance(&self, found: impl FnOnce(Option<Automatic>) + 'static) -> bool {
        let Some(request) = (self.0.current)() else {
            return false;
        };
        let (reply, answer) = channel();
        let job = Job::AutoWhiteBalance(PickStage::WhiteBalance.of(request), reply);
        match self.0.worker.borrow().as_ref() {
            Some(worker) if worker.jobs.send(job).is_ok() => {}
            _ => return false,
        }
        when_answered(answer, found);
        true
    }

    /// The edit and the library rotation on screen; `None` while the photo is
    /// still opening.
    pub fn on_screen(&self) -> Option<(EditRecipe, i32)> {
        (self.0.current)().map(|request| (request.recipe, request.rotation))
    }

    /// The small photo with each of `edits` (crop included), its short side
    /// `edge` pixels, passed to `drawn` when all are ready; `None` or missing
    /// for one that failed. On a thread of its own, so the histogram does not wait.
    /// `false`: the photo is not open yet, ask again.
    pub fn styles(
        &self,
        edits: Vec<EditRecipe>,
        edge: u32,
        drawn: impl FnOnce(Vec<Option<image::RgbaImage>>) + 'static,
    ) -> bool {
        let Some(request) = (self.0.current)() else {
            return false;
        };
        let (reply, answer) = channel();
        std::thread::spawn(move || {
            let mut base = None;
            let images = edits.into_iter().map(|mut recipe| {
                recipe.clear(&PAINTED);
                let raw = recipe.scene2_settings(request.raw.is_some()).map(|raw| {
                    // Not worth its time on a picture this small.
                    crate::develop::Scene2Settings { noise: 0.0, ..raw }
                });
                let request = ProxyRequest {
                    recipe,
                    raw,
                    ..request.clone()
                };
                let image = render_image(&request, &mut base)?;
                let (width, height) = image.dimensions();
                let scale = f64::from(edge) / f64::from(width.min(height).max(1));
                if scale >= 1.0 {
                    return Some(image);
                }
                let scaled = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
                Some(image::imageops::resize(
                    &image,
                    scaled(width),
                    scaled(height),
                    image::imageops::FilterType::Triangle,
                ))
            });
            let _ = reply.send(Some(images.collect()));
        });
        when_answered(answer, move |images| {
            drawn(images.unwrap_or_default());
        });
        true
    }

    /// Call after an edit, and when a viewer starts looking.
    pub fn refresh(&self) {
        let looking = self
            .0
            .viewers
            .borrow()
            .iter()
            .any(|viewer| (viewer.looking)());
        if !looking || self.0.polling.replace(true) {
            return;
        }
        let feed = Rc::downgrade(&self.0);
        let mut asked = false;
        glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
            let Some(feed) = feed.upgrade() else {
                return glib::ControlFlow::Break;
            };
            // Each tick asks for the newest edit, so a drag needs no queue.
            let request = (feed.current)();
            let (result, busy) = {
                let mut worker = feed.worker.borrow_mut();
                let Some(worker) = worker.as_mut() else {
                    return glib::ControlFlow::Break;
                };
                let Some(request) = request else {
                    return glib::ControlFlow::Continue;
                };
                worker.request(request);
                (worker.poll(), worker.busy())
            };
            if let Some(frame) = result {
                feed.show(frame);
            }
            if busy || !std::mem::replace(&mut asked, true) {
                return glib::ControlFlow::Continue;
            }
            feed.polling.set(false);
            glib::ControlFlow::Break
        });
    }

    /// The editor closed: end the thread and free the pixels.
    pub fn close(&self) {
        self.0.worker.borrow_mut().take();
        self.0.viewers.borrow_mut().clear();
        self.0.frame.borrow_mut().take();
        self.0.pick.take();
    }
}

/// `picture` at the proxy's size, counted.
fn small_copy(picture: &gtk4::gdk::Texture) -> Option<ProxyFrame> {
    use gtk4::prelude::TextureExt;
    let started = std::time::Instant::now();
    let mut downloader = gtk4::gdk::TextureDownloader::new(picture);
    downloader.set_format(gtk4::gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    let (width, height) = (picture.width() as u32, picture.height() as u32);
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for row in bytes.chunks(stride).take(height as usize) {
        pixels.extend_from_slice(&row[..width as usize * 4]);
    }
    let image = image::RgbaImage::from_raw(width, height, pixels)?;
    let image = if width.max(height) > PROXY_EDGE {
        image::DynamicImage::ImageRgba8(image)
            .thumbnail(PROXY_EDGE, PROXY_EDGE)
            .into_rgba8()
    } else {
        image
    };
    let histogram = Histogram::of(&image);
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT proxy_stand_in from={width}x{height} elapsed_ms={:.1}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    Some(ProxyFrame { image, histogram })
}

struct Base {
    path: String,
    raw: Option<crate::develop::Scene2Settings>,
    base: EditBase,
}

fn render(request: &ProxyRequest, proxy: &mut Option<Base>) -> Option<ProxyFrame> {
    let started = std::time::Instant::now();
    let image = render_image(request, proxy)?;
    let histogram = Histogram::of(&image);
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT proxy size={}x{} elapsed_ms={:.1}",
            image.width(),
            image.height(),
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    Some(ProxyFrame { image, histogram })
}

fn render_image(request: &ProxyRequest, proxy: &mut Option<Base>) -> Option<image::RgbaImage> {
    if !proxy
        .as_ref()
        .is_some_and(|proxy| proxy.path == request.path && proxy.raw == request.raw)
    {
        *proxy = Some(Base {
            path: request.path.clone(),
            raw: request.raw,
            base: decode(request)?,
        });
    }
    let base = &proxy.as_ref()?.base;
    super::render::render_sized(
        base.image.clone(),
        request.rotation,
        &base.display_recipe(&request.recipe),
        RenderSize {
            source_long_edge: request.source_long_edge,
            max_edge: 0,
        },
        &mut NoObserver,
    )
}

/// The small copy, not yet turned by the library rotation. A RAW slider
/// changes it, so it comes from the frame the editor already developed when
/// there is one.
fn decode(request: &ProxyRequest) -> Option<EditBase> {
    if let Some(settings) = &request.raw {
        // The developer returns at least eight times the edge asked for.
        if let Ok(Some(image)) = crate::develop::scene2_proxy_float(
            std::path::Path::new(&request.path),
            settings,
            PROXY_EDGE / 8,
        ) {
            let oriented = crate::thumbnail::apply_orientation(
                image::DynamicImage::ImageRgba32F(image),
                crate::thumbnail::exif_orientation(&request.path),
            );
            return Some(EditBase {
                image: oriented.into_rgba32f().into(),
                provenance: crate::thumbnail::SourceProvenance::Decoded,
                raw_stage_applied: true,
            });
        }
    }
    super::render::decode_edit_base_raw(&request.path, 0, request.raw, PROXY_EDGE, PROXY_EDGE)
        .map_err(|error| eprintln!("PIC_EDIT proxy: {error}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(worker: &mut ProxyWorker) -> ProxyFrame {
        for _ in 0..1000 {
            if let Some(result) = worker.poll() {
                if !worker.busy() {
                    return result.expect("the photo can be read");
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no frame");
    }

    /// Owner, 2026-12-28: the histogram of a RAW came half a second and more
    /// after its picture.
    #[test]
    fn the_picture_on_screen_is_counted_until_the_photo_is_open() {
        let path = std::env::temp_dir().join(format!("pic-opening-{}.png", std::process::id()));
        image::RgbImage::from_pixel(40, 20, image::Rgb([200, 200, 200]))
            .save(&path)
            .unwrap();
        let open = Rc::new(Cell::new(false));
        let feed = ProxyFeed::new({
            let (open, path) = (open.clone(), path.to_string_lossy().into_owned());
            move || {
                open.get().then(|| ProxyRequest {
                    path: path.clone(),
                    rotation: 0,
                    recipe: EditRecipe::default(),
                    raw: None,
                    source_long_edge: 40,
                })
            }
        });
        let told = Rc::new(Cell::new(0));
        feed.add_viewer(|| true, {
            let told = told.clone();
            move || told.set(told.get() + 1)
        });
        let pump = |milliseconds: u64| {
            let until = std::time::Instant::now() + std::time::Duration::from_millis(milliseconds);
            while std::time::Instant::now() < until {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        let level = || feed.frame().map(|frame| frame.image.get_pixel(5, 5).0);
        let (width, height) = (1200, 600);
        let picture: gtk4::gdk::Texture = gtk4::gdk::MemoryTexture::new(
            width,
            height,
            gtk4::gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_owned([90, 60, 30, 255].repeat((width * height) as usize)),
            width as usize * 4,
        )
        .into();
        feed.refresh();
        pump(50);
        assert!(level().is_none(), "nothing to show yet");
        feed.stand_in(&picture);
        pump(300);
        assert_eq!(level(), Some([90, 60, 30, 255]));
        assert_eq!(feed.frame().unwrap().image.dimensions(), (512, 256));
        assert_eq!(told.get(), 1);

        open.set(true);
        pump(300);
        assert_eq!(level(), Some([200, 200, 200, 255]), "the photo itself");
        // One that comes too late changes nothing.
        feed.stand_in(&picture);
        pump(300);
        assert_eq!(level(), Some([200, 200, 200, 255]));
        assert_eq!(told.get(), 2);
        feed.close();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_black_border_does_not_flatten_the_rest() {
        let image = image::RgbaImage::from_fn(256, 100, |x, y| {
            let level = if y < 50 { 0 } else { x as u8 };
            image::Rgba([level, level, level, 255])
        });
        let [red, ..] = Histogram::of(&image).heights();
        assert_eq!(red[0], 1.0);
        assert_eq!(red[128], 1.0, "the even ramp fills the graph");
    }

    #[test]
    fn clipping_names_the_lost_colours_and_ignores_specks() {
        // 10 000 pixels: 9 white specks, then 200 with no red.
        let image = image::RgbaImage::from_fn(100, 100, |x, y| {
            image::Rgba(match (x, y) {
                (0..=8, 0) => [255, 255, 255, 255],
                (_, 1..=2) => [0, 90, 90, 255],
                _ => [90, 90, 90, 255],
            })
        });
        let histogram = Histogram::of(&image);
        assert!(!histogram.highlights.is_on());
        assert_eq!(histogram.shadows.share, 0.02);
        assert_eq!(histogram.shadows.channels, [true, false, false]);
        let clear = image::RgbaImage::new(4, 4);
        assert_eq!(Histogram::of(&clear).shadows, Clipping::default());
    }

    /// Every later stage would hide the colour, and the photo is turned: the
    /// answer is still what the mixer is given at that point on screen.
    #[test]
    fn a_picked_point_gives_the_colour_before_the_mixer() {
        let path = std::env::temp_dir().join(format!("pic-pick-{}.png", std::process::id()));
        image::RgbImage::from_fn(60, 40, |x, _| {
            image::Rgb(if x < 30 { [40, 60, 200] } else { [40, 160, 40] })
        })
        .save(&path)
        .unwrap();
        let mut recipe = EditRecipe {
            black_white: true,
            contrast: 1.0,
            vignette: -1.0,
            grain: 1.0,
            clarity: 1.0,
            dehaze: 1.0,
            ..EditRecipe::default()
        };
        for colour in super::super::colour_mixer::MixerColour::EACH {
            recipe.mixer.get_mut(colour).saturation = -1.0;
        }
        let request = ProxyRequest {
            path: path.to_string_lossy().into_owned(),
            rotation: 90,
            recipe,
            raw: None,
            source_long_edge: 60,
        };
        let worker = ProxyWorker::spawn();
        let image = worker
            .pick_source(PickStage::Mixer.of(request))
            .recv()
            .unwrap();
        let image = image.expect("the photo can be read");
        let at = |x, y| PickStage::Mixer.colour_in(&image, (x, y));
        let levels = |colour: Option<[f32; 3]>| colour.unwrap().map(|c| (c * 255.0).round() as u8);
        assert_eq!(levels(at(0.5, 0.1)), [40, 60, 200], "left is now the top");
        assert_eq!(levels(at(1.0, 1.0)), [40, 160, 40], "the last pixel");
        std::fs::remove_file(path).unwrap();
    }

    fn assert_neutral_after_picking(mut request: ProxyRequest, at: (f64, f64)) {
        let stage = PickStage::WhiteBalance;
        let mut proxy = None;
        let started = std::time::Instant::now();
        let (warmth, tint) = neutral(stage.of(request.clone()), at, &mut proxy).unwrap();
        let elapsed = started.elapsed();
        let mut spot = |warmth: f32, tint: f32| {
            request.recipe.temperature = warmth;
            request.recipe.tint = tint;
            if let Some(raw) = &mut request.raw {
                raw.temperature = warmth;
                raw.tint = tint;
            }
            let image = render_image(&stage.of(request.clone()), &mut proxy).unwrap();
            stage.colour_in(&image, at).unwrap()
        };
        let distance = super::super::white_balance::distance;
        let rgb = spot(warmth, tint);
        eprintln!("spot {warmth} {tint} {rgb:?} {elapsed:?}");
        let left = distance(rgb);
        if warmth.abs() < 1.0 && tint.abs() < 1.0 {
            assert!(left < 0.03, "{rgb:?}");
        }
        // Nothing beside it is nearer to grey.
        for (dw, dt) in [(0.1, 0.0), (-0.1, 0.0), (0.0, 0.1), (0.0, -0.1)] {
            let (w, t) = (warmth + dw, tint + dt);
            if w.abs() <= 1.0 && t.abs() <= 1.0 {
                let other = distance(spot(w, t));
                assert!(other > left - 0.01, "{w} {t} is nearer: {other} {left}");
            }
        }
    }

    /// Through the real rendering, with a look and a colour boost that would
    /// mislead the picker.
    #[test]
    fn a_picked_grey_is_neutral_afterwards() {
        let path = std::env::temp_dir().join(format!("pic-white-{}.png", std::process::id()));
        for cast in [[130, 118, 100], [100, 118, 128], [120, 105, 120]] {
            image::RgbImage::from_pixel(40, 40, image::Rgb(cast))
                .save(&path)
                .unwrap();
            let request = ProxyRequest {
                path: path.to_string_lossy().into_owned(),
                rotation: 0,
                recipe: EditRecipe {
                    temperature: 0.4,
                    saturation: 0.8,
                    exposure: 0.3,
                    filter: super::super::filters::FilterPreset::Kodachrome,
                    ..EditRecipe::default()
                },
                raw: None,
                source_long_edge: 40,
            };
            assert_neutral_after_picking(request, (0.5, 0.5));
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "needs a RAW: PIC_TEST_RAW=/path/to/file"]
    fn a_picked_grey_in_a_raw_is_neutral_afterwards() {
        // As in the editor: the developed frame is kept.
        let _editor = crate::full_resolution::FullResolutionUse::acquire();
        let path = std::env::var("PIC_TEST_RAW").unwrap();
        crate::develop::camera_image(std::path::Path::new(&path), &|| false).unwrap();
        let request = ProxyRequest {
            path,
            rotation: 0,
            recipe: EditRecipe {
                raw_process: crate::develop::RawProcess::Scene2,
                ..EditRecipe::default()
            },
            raw: Some(crate::develop::Scene2Settings::default()),
            source_long_edge: 0,
        };
        // The first usable points of a grid that are nearly grey as shot.
        let stage = PickStage::WhiteBalance;
        let image = render_image(&stage.of(request.clone()), &mut None).unwrap();
        let points: Vec<_> = (1..400)
            .map(|i| (f64::from(i % 20) / 20.0, f64::from(i / 20) / 20.0))
            .filter(|&at| {
                let rgb = stage.colour_in(&image, at).unwrap();
                let high = rgb.iter().fold(0.0f32, |a, &b| a.max(b));
                let low = rgb.iter().fold(1.0f32, |a, &b| a.min(b));
                super::super::white_balance::unusable(rgb).is_none()
                    && low > 0.1
                    && high - low > 0.02
                    && high - low < 0.2
            })
            .take(3)
            .collect();
        assert!(!points.is_empty(), "no nearly grey spot");
        for at in points {
            assert_neutral_after_picking(request.clone(), at);
        }
    }

    /// Before and after, side by side, to look at. `PIC_TEST_PHOTOS`: files,
    /// one per line; `PIC_TEST_OUT`: a folder for the pictures.
    #[test]
    #[ignore = "needs photos: PIC_TEST_PHOTOS and PIC_TEST_OUT"]
    fn auto_white_balance_of_real_photos() {
        let _editor = crate::full_resolution::FullResolutionUse::acquire();
        let photos = std::env::var("PIC_TEST_PHOTOS").unwrap();
        let folder = std::path::PathBuf::from(std::env::var("PIC_TEST_OUT").unwrap());
        for path in photos.lines() {
            let raw = crate::image_format::uses(path, crate::image_format::DecoderKind::Raw);
            let mut request = ProxyRequest {
                path: path.to_owned(),
                rotation: 0,
                recipe: EditRecipe::default(),
                raw: raw.then(crate::develop::Scene2Settings::default),
                source_long_edge: 0,
            };
            if raw {
                request.recipe.raw_process = crate::develop::RawProcess::Scene2;
                if crate::develop::camera_image(std::path::Path::new(path), &|| false).is_err() {
                    eprintln!("BALANCE unsupported {path}");
                    continue;
                }
            }
            let mut proxy = None;
            let Some(before) = render_image(&request, &mut proxy) else {
                eprintln!("BALANCE unreadable {path}");
                continue;
            };
            let started = std::time::Instant::now();
            let stage = PickStage::WhiteBalance;
            let found = auto_white_balance(stage.of(request.clone()), &mut proxy);
            eprintln!("BALANCE {found:?} {:?} {path}", started.elapsed());
            if let Some(Automatic::Found(warmth, tint)) = found {
                balance(&mut request, warmth, tint);
            }
            let after = render_image(&request, &mut proxy).unwrap();
            let (width, height) = before.dimensions();
            let mut both = image::RgbaImage::new(width * 2, height);
            image::imageops::replace(&mut both, &before, 0, 0);
            image::imageops::replace(&mut both, &after, width.into(), 0);
            let name = std::path::Path::new(path).file_name().unwrap();
            let both = image::DynamicImage::ImageRgba8(both).into_rgb8();
            both.save(folder.join(name).with_extension("both.jpg"))
                .unwrap();
        }
    }

    #[test]
    fn it_follows_the_edit_and_ignores_layers() {
        let path = std::env::temp_dir().join(format!("pic-histogram-{}.png", std::process::id()));
        image::RgbaImage::from_pixel(64, 48, image::Rgba([100, 100, 100, 255]))
            .save(&path)
            .unwrap();
        let mut worker = ProxyWorker::spawn();
        let mut request = ProxyRequest {
            path: path.to_string_lossy().into_owned(),
            rotation: 90,
            recipe: EditRecipe::default(),
            raw: None,
            source_long_edge: 64,
        };
        worker.request(request.clone());
        assert_eq!(wait(&mut worker).histogram.channels[0][100], 64 * 48);

        request.recipe.text_layers = vec![super::super::model::TextLayerSpec::new_default()];
        worker.request(request.clone());
        assert!(!worker.busy(), "a text layer changes nothing");

        let curve = request
            .recipe
            .curves
            .get_mut(super::super::tone_curve::CurveChannel::All);
        curve.move_to(0, 0.0, 1.0);
        curve.move_to(1, 1.0, 0.0);
        worker.request(request);
        assert_eq!(wait(&mut worker).histogram.channels[0][155], 64 * 48);
        std::fs::remove_file(path).unwrap();
    }
}
