//! Histogram of the photo as edited (#307): how many pixels have each red,
//! green and blue level once every adjustment is applied.
//!
//! The editor's live picture may exist only on the GPU, so the histogram
//! does not read it back. A worker keeps one small copy of the photo and runs
//! it through the shared render chokepoint (`render::render_sized`), which
//! gives the same answer in GPU and CPU mode and costs the same for a photo
//! of any size. Text, overlays and drawings are left out: it describes the
//! photo.

use std::sync::mpsc::{channel, Receiver, Sender};

use super::model::EditRecipe;
use super::render::{EditBase, NoObserver, RenderSize};

/// Long edge of the small copy.
const PROXY_EDGE: u32 = 512;

#[derive(Clone, Debug, PartialEq)]
pub struct Histogram {
    /// Pixels per level, for red, green and blue.
    channels: [[u32; 256]; 3],
}

impl Histogram {
    pub fn of(image: &image::RgbaImage) -> Self {
        let mut channels = [[0; 256]; 3];
        for pixel in image.pixels().filter(|pixel| pixel[3] >= 16) {
            for (bins, level) in channels.iter_mut().zip(pixel.0) {
                bins[level as usize] += 1;
            }
        }
        Self { channels }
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

/// What to measure.
#[derive(Clone, Debug, PartialEq)]
pub struct HistogramRequest {
    pub path: String,
    pub rotation: i32,
    pub recipe: EditRecipe,
    /// The RAW stage (`EditSession::raw_stage`).
    pub raw: Option<crate::develop::Scene2Settings>,
    /// Long edge of the original, 0 when unknown.
    pub source_long_edge: u32,
}

/// Measures on its own thread, newest request first; the thread and its small
/// copy go when this is dropped.
pub struct HistogramWorker {
    requests: Sender<HistogramRequest>,
    results: Receiver<(HistogramRequest, Option<Histogram>)>,
    wanted: Option<HistogramRequest>,
    busy: bool,
}

impl HistogramWorker {
    pub fn spawn() -> Self {
        let (requests, jobs) = channel::<HistogramRequest>();
        let (done, results) = channel();
        std::thread::spawn(move || {
            let mut proxy = None;
            while let Ok(mut request) = jobs.recv() {
                while let Ok(newer) = jobs.try_recv() {
                    request = newer;
                }
                let histogram = measure(&request, &mut proxy);
                if done.send((request, histogram)).is_err() {
                    break;
                }
            }
        });
        Self {
            requests,
            results,
            wanted: None,
            busy: false,
        }
    }

    /// Ask for a histogram. Asking again for the same edit does nothing.
    pub fn request(&mut self, mut request: HistogramRequest) {
        request.recipe.overlays.clear();
        request.recipe.text_layers.clear();
        request.recipe.drawings.clear();
        if self.wanted.as_ref() == Some(&request) {
            return;
        }
        self.wanted = Some(request.clone());
        self.busy = self.requests.send(request).is_ok();
    }

    /// The newest finished histogram, if one finished since the last call.
    /// During a drag this may be a step behind the last request. The inner
    /// `None` means the photo could not be read.
    pub fn poll(&mut self) -> Option<Option<Histogram>> {
        let (request, histogram) = self.results.try_iter().last()?;
        if self.wanted.as_ref() == Some(&request) {
            self.busy = false;
        }
        Some(histogram)
    }

    /// Whether the last request is still to come.
    pub fn busy(&self) -> bool {
        self.busy
    }
}

struct Proxy {
    path: String,
    raw: Option<crate::develop::Scene2Settings>,
    base: EditBase,
}

fn measure(request: &HistogramRequest, proxy: &mut Option<Proxy>) -> Option<Histogram> {
    let started = std::time::Instant::now();
    if !proxy
        .as_ref()
        .is_some_and(|proxy| proxy.path == request.path && proxy.raw == request.raw)
    {
        *proxy = Some(Proxy {
            path: request.path.clone(),
            raw: request.raw,
            base: decode(request)?,
        });
    }
    let base = &proxy.as_ref()?.base;
    let image = super::render::render_sized(
        base.image.clone(),
        request.rotation,
        &base.display_recipe(&request.recipe),
        RenderSize {
            source_long_edge: request.source_long_edge,
            max_edge: 0,
        },
        &mut NoObserver,
    )?;
    let histogram = Histogram::of(&image);
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT histogram size={}x{} elapsed_ms={:.1}",
            image.width(),
            image.height(),
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    Some(histogram)
}

/// The small copy, not yet turned by the library rotation. A RAW slider
/// changes it, so it comes from the frame the editor already developed when
/// there is one.
fn decode(request: &HistogramRequest) -> Option<EditBase> {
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
        .map_err(|error| eprintln!("PIC_EDIT histogram: {error}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(worker: &mut HistogramWorker) -> Histogram {
        for _ in 0..1000 {
            if let Some(result) = worker.poll() {
                if !worker.busy() {
                    return result.expect("the photo can be read");
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no histogram");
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
    fn it_follows_the_edit_and_ignores_layers() {
        let path = std::env::temp_dir().join(format!("pic-histogram-{}.png", std::process::id()));
        image::RgbaImage::from_pixel(64, 48, image::Rgba([100, 100, 100, 255]))
            .save(&path)
            .unwrap();
        let mut worker = HistogramWorker::spawn();
        let mut request = HistogramRequest {
            path: path.to_string_lossy().into_owned(),
            rotation: 90,
            recipe: EditRecipe::default(),
            raw: None,
            source_long_edge: 64,
        };
        worker.request(request.clone());
        assert_eq!(wait(&mut worker).channels[0][100], 64 * 48);

        request.recipe.text_layers = vec![super::super::model::TextLayerSpec::new_default()];
        worker.request(request.clone());
        assert!(!worker.busy(), "a text layer changes nothing");

        request.recipe.curve.move_to(0, 0.0, 1.0);
        request.recipe.curve.move_to(1, 1.0, 0.0);
        worker.request(request);
        assert_eq!(wait(&mut worker).channels[0][155], 64 * 48);
        std::fs::remove_file(path).unwrap();
    }
}
