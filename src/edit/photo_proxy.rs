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
use super::render::{EditBase, NoObserver, RenderSize};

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
    /// What the colour mixer is given at a point of the photo.
    Colour(ProxyRequest, (f64, f64), Sender<Option<[f32; 3]>>),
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
                        Job::Colour(request, at, reply) => {
                            let _ = reply.send(mixer_input(&request, at, &mut proxy));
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
        without_layers(&mut request.recipe);
        if self.wanted.as_ref() == Some(&request) {
            return;
        }
        self.wanted = Some(request.clone());
        self.busy = self.jobs.send(Job::Frame(request)).is_ok();
    }

    fn colour_at(&self, mut request: ProxyRequest, at: (f64, f64)) -> Receiver<Option<[f32; 3]>> {
        without_layers(&mut request.recipe);
        let (reply, colour) = channel();
        let _ = self.jobs.send(Job::Colour(request, at, reply));
        colour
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

fn without_layers(recipe: &mut EditRecipe) {
    recipe.overlays.clear();
    recipe.text_layers.clear();
    recipe.drawings.clear();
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
    polling: Cell<bool>,
}

impl ProxyFeed {
    pub fn new(current: impl Fn() -> Option<ProxyRequest> + 'static) -> Self {
        Self(Rc::new(Feed {
            current: Box::new(current),
            worker: RefCell::new(Some(ProxyWorker::spawn())),
            viewers: RefCell::default(),
            frame: RefCell::default(),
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

    pub fn frame(&self) -> Option<Rc<ProxyFrame>> {
        self.0.frame.borrow().clone()
    }

    /// Find the colour that the colour mixer is given at a point of the edited
    /// photo (`0..=1` from its left and top edge) and pass it to `found`. An
    /// area of a few photo pixels counts as one, as in the histogram. `found`
    /// does not run if the photo cannot be read or closes first.
    pub fn colour_at(&self, at: (f64, f64), found: impl FnOnce([f32; 3]) + 'static) {
        let Some(request) = (self.0.current)() else {
            return;
        };
        let colour = match self.0.worker.borrow().as_ref() {
            Some(worker) => worker.colour_at(request, at),
            None => return,
        };
        let mut found = Some(found);
        glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
            match colour.try_recv() {
                Ok(colour) => {
                    if let (Some(colour), Some(found)) = (colour, found.take()) {
                        found(colour);
                    }
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            }
        });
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
                feed.frame.replace(frame.map(Rc::new));
                let viewers = feed.viewers.borrow().clone();
                for viewer in viewers {
                    (viewer.changed)();
                }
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
    }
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

fn mixer_input(
    request: &ProxyRequest,
    (x, y): (f64, f64),
    proxy: &mut Option<Base>,
) -> Option<[f32; 3]> {
    let mut request = request.clone();
    request.recipe = super::tone::before_mixer(&request.recipe);
    let image = render_image(&request, proxy)?;
    let pixel = |at: f64, size: u32| ((at * f64::from(size)) as u32).min(size.saturating_sub(1));
    let pixel = image.get_pixel_checked(pixel(x, image.width()), pixel(y, image.height()))?;
    let [r, g, b, _] = pixel.0.map(|level| f32::from(level) / 255.0);
    Some([r, g, b])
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
        if let Ok(Some(image)) = crate::develop::scene2_thumbnail_float(
            std::path::Path::new(&request.path),
            settings,
            PROXY_EDGE / 8,
            true,
            &|| false,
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
        let at = |x, y| worker.colour_at(request.clone(), (x, y)).recv().unwrap();
        let levels = |colour: Option<[f32; 3]>| colour.unwrap().map(|c| (c * 255.0).round() as u8);
        assert_eq!(levels(at(0.5, 0.1)), [40, 60, 200], "left is now the top");
        assert_eq!(levels(at(1.0, 1.0)), [40, 160, 40], "the last pixel");
        std::fs::remove_file(path).unwrap();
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
