#[derive(Clone)]
struct PreviewBase {
    path: String,
    rotation: i32,
    target_width: u32,
    target_height: u32,
    /// The RAW-stage settings the base was developed with (Scene2).
    raw: Option<crate::develop::Scene2Settings>,
    image: super::render::RenderFrame,
    provenance: crate::thumbnail::SourceProvenance,
    raw_stage_applied: bool,
}

impl PreviewBase {
    fn matches(
        &self,
        path: &str,
        rotation: i32,
        target_width: u32,
        target_height: u32,
        raw: Option<crate::develop::Scene2Settings>,
    ) -> bool {
        self.path == path
            && self.rotation == rotation
            && self.target_width == target_width
            && self.target_height == target_height
            && self.raw == raw
    }
}

const PREVIEW_BASE_CACHE_CAPACITY: usize = 2;

/// Copy a source-resolution preview image on the rayon pool. A plain clone of
/// a 24 MP base (96 MB) took about 50 ms on one thread, all of it before the
/// editor's first frame. The zeroed allocation is lazily mapped, so the page
/// faults are spread over the copying threads too. Scene2 float frames are
/// four times larger, so they take the same path.
fn copy_preview_image(image: &super::render::RenderFrame) -> super::render::RenderFrame {
    use super::render::RenderFrame;
    match image {
        RenderFrame::Bytes(image) => RenderFrame::Bytes(copy_preview_channels(image)),
        RenderFrame::Float(image) => RenderFrame::Float(copy_preview_channels(image)),
    }
}

fn copy_preview_channels<T: super::render::RenderChannel + 'static>(
    image: &super::render::Channels<T>,
) -> super::render::Channels<T>
where
    image::Rgba<T>: image::Pixel<Subpixel = T>,
{
    use rayon::prelude::*;
    const BAND_BYTES: usize = 1 << 20;
    let band = BAND_BYTES / std::mem::size_of::<T>();
    let mut pixels = vec![T::default(); image.as_raw().len()];
    pixels
        .par_chunks_mut(band)
        .zip(image.as_raw().par_chunks(band))
        .for_each(|(to, from)| to.copy_from_slice(from));
    image::ImageBuffer::from_raw(image.width(), image.height(), pixels)
        .expect("copied preview buffer matches its dimensions")
}

fn preview_target_dimensions(source_width: i64, source_height: i64) -> (u32, u32) {
    // These are decode bounds, so they must stay in the source's unrotated
    // coordinate system. decode_base_for_viewer applies the library rotation
    // only after decoding; swapping bounds here makes a quarter-turned image
    // get downscaled before the rotation is applied.
    (
        if source_width > 0 {
            source_width as u32
        } else {
            u32::MAX
        },
        if source_height > 0 {
            source_height as u32
        } else {
            u32::MAX
        },
    )
}

fn cached_preview_base(
    cache: &Arc<Mutex<Vec<PreviewBase>>>,
    path: &str,
    rotation: i32,
    target_width: u32,
    target_height: u32,
    raw: Option<crate::develop::Scene2Settings>,
) -> Option<super::render::EditBase> {
    cache
        .lock()
        .ok()?
        .iter()
        .find(|entry| entry.matches(path, rotation, target_width, target_height, raw))
        .map(|entry| super::render::EditBase {
            image: copy_preview_image(&entry.image),
            provenance: entry.provenance.clone(),
            raw_stage_applied: entry.raw_stage_applied,
        })
}

fn store_preview_base(cache: &Arc<Mutex<Vec<PreviewBase>>>, entry: PreviewBase) {
    let Ok(mut cache) = cache.lock() else {
        return;
    };
    cache.retain(|existing| {
        !existing.matches(
            &entry.path,
            entry.rotation,
            entry.target_width,
            entry.target_height,
            entry.raw,
        )
    });
    cache.push(entry);
    while cache.len() > PREVIEW_BASE_CACHE_CAPACITY {
        cache.remove(0);
    }
}

#[derive(Clone)]
struct PreviewGeometry {
    path: String,
    rotation: i32,
    target_width: u32,
    target_height: u32,
    crop: CropRect,
    straighten: f32,
    perspective: super::perspective::Perspective,
    raw: Option<crate::develop::Scene2Settings>,
    image: super::render::RenderFrame,
    /// Long edge of the decoded base, for the effect scale on a cache hit.
    base_long_edge: u32,
    provenance: crate::thumbnail::SourceProvenance,
    raw_stage_applied: bool,
}

impl PreviewGeometry {
    fn matches(
        &self,
        path: &str,
        rotation: i32,
        target_width: u32,
        target_height: u32,
        crop: CropRect,
        straighten: f32,
        perspective: super::perspective::Perspective,
        raw: Option<crate::develop::Scene2Settings>,
    ) -> bool {
        self.path == path
            && self.rotation == rotation
            && self.target_width == target_width
            && self.target_height == target_height
            && self.crop == crop.normalized()
            && self.straighten == straighten
            && self.perspective == perspective
            && self.raw == raw
    }
}

struct PreviewJob {
    gpu_raw: bool,
    /// The GPU draws this edit, turned by the library rotation, once it is
    /// told what the automatic corrections find (`render::can_measure`).
    measure: Option<(EditRecipe, i32)>,
    generation: u64,
    path: String,
    rotation: i32,
    target_width: u32,
    target_height: u32,
    /// The recipe for the display stages (the editor may have removed the
    /// tone the GPU applies).
    recipe: EditRecipe,
    /// The full recipe's RAW-stage settings (`EditRecipe::scene2_settings`):
    /// they choose the base, whatever `recipe` keeps.
    raw: Option<crate::develop::Scene2Settings>,
    /// 1: the native frame. Larger: a drag draft on a `draft_step` grid
    /// (45.5, owner decision 2), never cached.
    draft_step: u32,
    result_sender: std::sync::mpsc::Sender<anyhow::Result<PreviewResult>>,
}

/// A finished frame for the editor: generation, size, pixels, where they
/// came from, whether the RAW stage is already in them, whether it is a drag
/// draft, and what the automatic corrections found if they were measured.
type PreviewResult = (
    u64,
    u32,
    u32,
    PreviewPixels,
    crate::thumbnail::SourceProvenance,
    bool,
    bool,
    Option<super::render::AutoFindings>,
);

enum PreviewPixels {
    Display(Vec<u8>),
    Camera(Arc<crate::develop::CameraImage>, u16),
}

/// One rendered editor frame.
struct PreviewFrame {
    image: image::RgbaImage,
    provenance: crate::thumbnail::SourceProvenance,
    raw_stage_applied: bool,
    draft: bool,
    auto: super::render::AutoFindings,
}

fn preview_worker_result(
    job: &PreviewJob,
    base_cache: &Arc<Mutex<Vec<PreviewBase>>>,
    geometry_cache: &mut Option<PreviewGeometry>,
) -> anyhow::Result<PreviewResult> {
    if let Some(raw) = job.raw.filter(|_| job.gpu_raw) {
        let path = std::path::Path::new(&job.path);
        if let Ok(frame) = crate::develop::camera_image_for(path, &raw, &|| false) {
            if raw.area.is_some() {
                // Built here, not by the GTK thread when it uploads the map.
                frame.area_map()?;
            }
            frame.prepare_upload();
            let orientation = crate::thumbnail::exif_orientation(&job.path);
            let auto = measure_for_gpu(job, |recipe, rotation| {
                let size = (frame.width, frame.height);
                let turned = super::render::turned_size(size, orientation, rotation);
                super::render::measure_auto(turned, recipe, |places| {
                    let places: Vec<_> = places
                        .iter()
                        .map(|at| super::render::unturned(size, orientation, rotation, *at))
                        .collect();
                    frame.developed_at(&raw, &places)
                })
            })?;
            let (width, height) = if (5..=8).contains(&orientation) {
                (frame.height, frame.width)
            } else {
                (frame.width, frame.height)
            };
            return Ok((
                job.generation,
                width,
                height,
                PreviewPixels::Camera(frame, orientation),
                crate::thumbnail::SourceProvenance::Decoded,
                true,
                false,
                auto,
            ));
        }
    }
    let frame = render_preview_job_sourced(job, base_cache, geometry_cache)?;
    let auto = if job.gpu_raw {
        measure_for_gpu(job, |recipe, rotation| {
            let size = frame.image.dimensions();
            let turned = super::render::turned_size(size, 1, rotation);
            super::render::measure_auto(turned, recipe, |places| {
                let pixel = |at: &(u32, u32)| {
                    let (x, y) = super::render::unturned(size, 1, rotation, *at);
                    frame.image.get_pixel(x, y).0
                };
                Ok(places.iter().map(pixel).collect())
            })
        })?
    } else {
        Some(frame.auto)
    };
    Ok((
        job.generation,
        frame.image.width(),
        frame.image.height(),
        PreviewPixels::Display(frame.image.into_raw()),
        frame.provenance,
        frame.raw_stage_applied,
        frame.draft,
        auto,
    ))
}

/// What `measure` finds for the edit in `job.measure`, if there is one.
fn measure_for_gpu(
    job: &PreviewJob,
    measure: impl Fn(&EditRecipe, i32) -> anyhow::Result<super::render::AutoFindings>,
) -> anyhow::Result<Option<super::render::AutoFindings>> {
    let Some((recipe, rotation)) = &job.measure else {
        return Ok(None);
    };
    let started = std::time::Instant::now();
    let found = measure(recipe, *rotation)?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT auto_measured elapsed_ms={:.1}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    Ok(Some(found))
}

/// The editor's handle on its preview worker; `None` once the editor closed.
type PreviewWorker = Rc<RefCell<Option<std::sync::mpsc::Sender<PreviewJob>>>>;

fn spawn_preview_worker(
    base_cache: Arc<Mutex<Vec<PreviewBase>>>,
) -> std::sync::mpsc::Sender<PreviewJob> {
    let (job_sender, job_receiver) = std::sync::mpsc::channel::<PreviewJob>();
    std::thread::spawn(move || {
        let mut geometry_cache: Option<PreviewGeometry> = None;
        let mut pending: Option<PreviewJob> = None;

        loop {
            let mut job = match pending.take() {
                Some(job) => job,
                None => match job_receiver.recv() {
                    Ok(job) => job,
                    Err(_) => break,
                },
            };

            while let Ok(newer) = job_receiver.try_recv() {
                job = newer;
            }

            let result = preview_worker_result(&job, &base_cache, &mut geometry_cache);

            // If newer slider requests arrived while this frame was rendering,
            // keep only the newest one. The just-completed frame is stale, but
            // its decoded/geometry cache work remains useful to the next job.
            let mut newest = None;
            while let Ok(next) = job_receiver.try_recv() {
                newest = Some(next);
            }
            if let Some(next) = newest {
                pending = Some(next);
                continue;
            }

            let _ = job.result_sender.send(result);
        }
    });
    job_sender
}

#[cfg(test)]
fn render_preview_job(
    job: &PreviewJob,
    base_cache: &Arc<Mutex<Vec<PreviewBase>>>,
    geometry_cache: &mut Option<PreviewGeometry>,
) -> anyhow::Result<image::RgbaImage> {
    render_preview_job_sourced(job, base_cache, geometry_cache).map(|frame| frame.image)
}

/// One editor preview frame plus where its source pixels came from, so the
/// editor can say when it is editing a RAW's camera JPEG (candidate 44).
fn render_preview_job_sourced(
    job: &PreviewJob,
    base_cache: &Arc<Mutex<Vec<PreviewBase>>>,
    geometry_cache: &mut Option<PreviewGeometry>,
) -> anyhow::Result<PreviewFrame> {
    let crop = job.recipe.crop.normalized();
    let straighten = job.recipe.straighten;
    let perspective = job.recipe.perspective;
    let geometry_needed =
        straighten.abs() >= 0.01 || !perspective.is_neutral() || !crop.is_full();

    let geometry_hit = geometry_needed
        && geometry_cache.as_ref().is_some_and(|entry| {
            entry.matches(
                &job.path,
                job.rotation,
                job.target_width,
                job.target_height,
                crop,
                straighten,
                perspective,
                job.raw,
            )
        });


    let render_started = std::time::Instant::now();
    let base_long_edge: u32;
    let provenance;
    let raw_stage_applied;
    // Set when this frame is a drag draft rather than the native frame.
    let mut draft = false;
    let geometry = if geometry_hit {
        let cached = geometry_cache.as_ref().expect("geometry cache matched");
        base_long_edge = cached.base_long_edge;
        provenance = cached.provenance.clone();
        raw_stage_applied = cached.raw_stage_applied;
        cached.image.clone()
    } else {
        let cached = cached_preview_base(
            base_cache,
            &job.path,
            job.rotation,
            job.target_width,
            job.target_height,
            job.raw,
        );
        // A native base for these settings beats a draft; a draft only
        // replaces a develop (the RAW settings moved during a drag).
        let drafted = match (cached.is_none() && job.draft_step > 1, job.raw) {
            (true, Some(settings)) => {
                crate::thumbnail::decode_scene2_draft_float(&job.path, &settings, job.draft_step)?
                    .map(|image| super::render::EditBase {
                        image: super::render::apply_library_rotation(image, job.rotation).into(),
                        provenance: crate::thumbnail::SourceProvenance::Decoded,
                        raw_stage_applied: true,
                    },
                )
            }
            _ => None,
        };
        let (base, cache_status) = if let Some(base) = cached {
            (base, "hit")
        } else if let Some(base) = drafted {
            draft = true;
            (base, "draft")
        } else {
            let base = super::render::decode_edit_base_raw(
                &job.path,
                job.rotation,
                job.raw,
                job.target_width,
                job.target_height,
            )?;
            {
                store_preview_base(
                    base_cache,
                    PreviewBase {
                        path: job.path.clone(),
                        rotation: job.rotation,
                        target_width: job.target_width,
                        target_height: job.target_height,
                        raw: job.raw,
                        image: copy_preview_image(&base.image),
                        provenance: base.provenance.clone(),
                        raw_stage_applied: base.raw_stage_applied,
                    },
                );
            }
            (base, "miss")
        };
        provenance = base.provenance;
        raw_stage_applied = base.raw_stage_applied;
        let base = base.image;
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_EDIT source_base cache={} target={}x{} decoded={}x{} uri={}",
                cache_status,
                job.target_width,
                job.target_height,
                base.width(),
                base.height(),
                crate::thumbnail::viewer_trace_reference(&job.path),
            );
        }

        base_long_edge = base.width().max(base.height());
        if geometry_needed && draft {
            base.geometry(&job.recipe)
        } else if geometry_needed {
            let image = base.geometry(&job.recipe);
            geometry_cache.replace(PreviewGeometry {
                path: job.path.clone(),
                rotation: job.rotation,
                target_width: job.target_width,
                target_height: job.target_height,
                crop,
                straighten,
                perspective,
                raw: job.raw,
                base_long_edge,
                image: copy_preview_image(&image),
                provenance: provenance.clone(),
                raw_stage_applied,
            });
            image
        } else {
            base
        }
    };

    let geometry_dimensions = (geometry.width(), geometry.height());
    let tone_started = std::time::Instant::now();
    // Size sharpen, smooth, grain and Newspaper in source pixels, as the
    // viewer and export do, so the CPU preview matches them.
    let effect_scale = crate::thumbnail::source_long_edge(&job.path)
        .filter(|&source| source > 0 && base_long_edge > 0)
        .map_or(1.0, |source| base_long_edge as f32 / source as f32);
    // The RAW stage is already in a RAW-staged base: never twice.
    let recipe = if raw_stage_applied {
        job.recipe.display_stage()
    } else {
        job.recipe.clone()
    };
    let mut auto = Default::default();
    let rendered = geometry.tone_measured(&recipe, effect_scale, &mut auto);
    let tone_elapsed_ms = tone_started.elapsed().as_secs_f64() * 1000.0;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT adjustment_buffer geometry={}x{} output={}x{} recipe_default={} sharpen={:.3} clarity={:.3} grain={:.3} filter={:?} tone_ms={:.3} job_ms={:.3} uri={}",
            geometry_dimensions.0,
            geometry_dimensions.1,
            rendered.width(),
            rendered.height(),
            job.recipe.is_default(),
            job.recipe.sharpen,
            job.recipe.clarity,
            job.recipe.grain,
            job.recipe.filter,
            tone_elapsed_ms,
            render_started.elapsed().as_secs_f64() * 1000.0,
            crate::thumbnail::viewer_trace_reference(&job.path),
        );
    }


    Ok(PreviewFrame {
        image: rendered.into_rgba8(),
        provenance,
        raw_stage_applied,
        draft,
        auto,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_image_copy_is_identical_across_bands() {
        // Larger than one 1 MiB band with a ragged tail, in both precisions.
        let image = image::RgbaImage::from_fn(613, 509, |x, y| {
            image::Rgba([x as u8, y as u8, (x * y) as u8, (x + y) as u8])
        });
        let float = image::DynamicImage::ImageRgba8(image.clone()).into_rgba32f();
        let copy = |frame: super::super::render::RenderFrame| copy_preview_image(&frame);
        assert_eq!(copy(image.clone().into()).into_rgba8(), image);
        assert_eq!(copy(float.clone().into()).into_rgba32f(), float);
    }

    /// Owner, 2026-12-28: an edited NEF took 2 s to open, a third of it to draw
    /// the first frame on the CPU for these findings.
    fn assert_the_gpu_is_told_what_the_cpu_finds(path: &str, raw_edit: bool) {
        let mut recipe = EditRecipe {
            auto_brightness: true,
            auto_enhance: true,
            filter: super::super::filters::FilterPreset::Clarendon,
            ..EditRecipe::default()
        };
        recipe.crop.left = 0.1;
        for rotation in [0, 90] {
            let (result_sender, _receiver) = std::sync::mpsc::channel();
            let mut job = PreviewJob {
                generation: 1,
                path: path.to_owned(),
                rotation,
                target_width: u32::MAX,
                target_height: u32::MAX,
                recipe: recipe.clone(),
                raw: recipe.scene2_settings(raw_edit),
                gpu_raw: false,
                measure: None,
                draft_step: 1,
                result_sender,
            };
            let auto_of = |job: &PreviewJob| {
                let result =
                    preview_worker_result(job, &Default::default(), &mut None).unwrap();
                assert_eq!(
                    matches!(result.3, PreviewPixels::Camera(..)),
                    raw_edit && job.gpu_raw
                );
                result.7
            };
            let cpu = auto_of(&job);
            assert!(cpu.is_some_and(|auto| auto.brightness.is_some() && auto.enhance.is_some()));
            job.gpu_raw = true;
            job.measure = Some((recipe.clone(), rotation));
            job.rotation = 0;
            job.recipe = super::super::live_gpu::gpu_base_recipe(&recipe);
            assert_eq!(auto_of(&job), cpu, "turned by {rotation}");
            job.measure = None;
            assert_eq!(auto_of(&job), None, "nothing to keep");
        }
    }

    #[test]
    fn the_gpu_is_told_what_the_cpu_finds() {
        let path = std::env::temp_dir().join(format!("pic-measure-{}.png", std::process::id()));
        image::RgbaImage::from_fn(900, 700, |x, y| {
            let level = if y < 300 { 190 + (x % 40) as u8 } else { 25 + (x / 8) as u8 };
            image::Rgba([level, level, level - level / 9, 255])
        })
        .save(&path)
        .unwrap();
        assert_the_gpu_is_told_what_the_cpu_finds(&path.to_string_lossy(), false);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "needs a RAW: PIC_TEST_RAW=/path/to/file"]
    fn the_gpu_is_told_what_the_cpu_finds_in_a_raw() {
        let path = std::env::var("PIC_TEST_RAW").unwrap();
        assert_the_gpu_is_told_what_the_cpu_finds(&path, true);
    }

    #[test]
    fn auto_brightness_changes_decoded_preview_pixels() {
        let path = std::env::temp_dir().join(format!(
            "pic-auto-brightness-preview-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = image::RgbaImage::from_fn(100, 100, |x, _| {
            if x < 15 { image::Rgba([60, 65, 70, 255]) }
            else { image::Rgba([189, 189, 189, 255]) }
        });
        source.save(&path).unwrap();
        let reference = path.to_string_lossy().into_owned();
        let cache = Arc::new(Mutex::new(Vec::new()));
        let mut geometry_cache = None;
        let (result_sender, _result_receiver) = std::sync::mpsc::channel();
        let mut job = PreviewJob {
            generation: 1,
            path: reference,
            rotation: 0,
            target_width: 100,
            target_height: 100,
            recipe: EditRecipe::default(),
            raw: None,
            gpu_raw: false,
            measure: None,
            draft_step: 1,
            result_sender,
        };
        let before = render_preview_job(&job, &cache, &mut geometry_cache).unwrap();
        job.recipe.auto_brightness = true;
        let after = render_preview_job(&job, &cache, &mut geometry_cache).unwrap();
        assert!(after.get_pixel(5, 50)[1] >= before.get_pixel(5, 50)[1] + 20);
        assert_eq!(after.get_pixel(80, 50), before.get_pixel(80, 50));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn auto_enhance_matches_fit_one_to_one_and_jpeg_export_pixels() {
        let path = std::env::temp_dir().join(format!(
            "pic-auto-enhance-parity-{}-{}.jpg",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = image::RgbImage::from_fn(160, 120, |x, y| {
            let value = 20 + ((x * 3 + y * 2) % 42) as u8;
            image::Rgb([value, value.saturating_add(3), value.saturating_add(6)])
        });
        source.save(&path).unwrap();
        let reference = path.to_string_lossy().into_owned();
        let cache = Arc::new(Mutex::new(Vec::new()));
        let mut geometry_cache = None;
        let (sender, _receiver) = std::sync::mpsc::channel();
        let recipe = EditRecipe {
            auto_enhance: true,
            ..EditRecipe::default()
        };
        let mut render_preview = |generation| {
            render_preview_job(
                &PreviewJob {
                    generation,
                    path: reference.clone(),
                    rotation: 0,
                    target_width: 160,
                    target_height: 120,
                    recipe: recipe.clone(),
                    raw: None,
                    gpu_raw: false,
            measure: None,
                    draft_step: 1,
                    result_sender: sender.clone(),
                },
                &cache,
                &mut geometry_cache,
            )
            .unwrap()
        };
        let fit = render_preview(1);
        let one_to_one = render_preview(2);
        let export = super::super::render::render_for_export(
            &reference,
            0,
            &recipe.encode(),
            160,
            120,
            0,
        )
        .unwrap();
        assert_eq!(fit, one_to_one);
        assert_eq!(fit, export);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn edit_preview_at_fit_and_one_to_one_keeps_source_resolution() {
        let source = (3936, 2624);
        assert_eq!(preview_target_dimensions(3936, 2624), source);
        assert_eq!(preview_target_dimensions(0, 0), (u32::MAX, u32::MAX));
    }

    #[test]
    fn cpu_preview_rotates_after_decoding_at_full_source_resolution() {
        const WIDTH: u32 = 1800;
        const HEIGHT: u32 = 1200;
        let path = std::env::temp_dir().join(format!(
            "pic-edit-rotated-preview-{}-{}.jpg",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = image::RgbImage::from_fn(WIDTH, HEIGHT, |x, y| {
            let stripe = ((x / 5 + y / 11) % 2) as u8;
            let value = if stripe == 0 { 48 } else { 205 };
            image::Rgb([value, value, value])
        });
        source.save(&path).unwrap();
        let reference = path.to_string_lossy().into_owned();
        let cache = Arc::new(Mutex::new(Vec::new()));

        for (generation, rotation) in [(1, 90), (2, 270)] {
            let (target_width, target_height) =
                preview_target_dimensions(WIDTH as i64, HEIGHT as i64);
            let (sender, _receiver) = std::sync::mpsc::channel();
            let job = PreviewJob {
                generation,
                path: reference.clone(),
                rotation,
                target_width,
                target_height,
                recipe: EditRecipe::default(),
                raw: None,
                gpu_raw: false,
            measure: None,
                draft_step: 1,
                result_sender: sender,
            };
            let mut geometry_cache = None;
            let rendered = render_preview_job(&job, &cache, &mut geometry_cache).unwrap();
            assert_eq!(
                rendered.dimensions(),
                (HEIGHT, WIDTH),
                "rotation {rotation} must retain every decoded source pixel"
            );
        }

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn one_to_one_preview_keeps_native_dimensions_and_detail_through_edit_and_reset() {
        const WIDTH: u32 = 3936;
        const HEIGHT: u32 = 2624;
        let path = std::env::temp_dir().join(format!(
            "pic-edit-preview-quality-{}-{}.jpg",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = image::RgbImage::from_fn(WIDTH, HEIGHT, |x, y| {
            // A fine repeating edge pattern stands in for eyelashes and hair.
            let stripe = ((x / 5 + y / 11) % 2) as u8;
            let value = if stripe == 0 { 48 } else { 205 };
            image::Rgb([value, value, value])
        });
        source.save(&path).unwrap();
        let reference = path.to_string_lossy().into_owned();
        let cache = Arc::new(Mutex::new(Vec::new()));
        let mut geometry_cache = None;
        let render =
            |generation, recipe: EditRecipe, geometry_cache: &mut Option<PreviewGeometry>| {
                let (sender, _receiver) = std::sync::mpsc::channel();
                let job = PreviewJob {
                    generation,
                    path: reference.clone(),
                    rotation: 0,
                    target_width: WIDTH,
                    target_height: HEIGHT,
                    recipe,
                    raw: None,
                    gpu_raw: false,
            measure: None,
                    draft_step: 1,
                    result_sender: sender,
                };
                render_preview_job(&job, &cache, geometry_cache).unwrap()
            };

        let original = render(1, EditRecipe::default(), &mut geometry_cache);
        let mut edited_recipe = EditRecipe::default();
        edited_recipe.exposure = -0.03;
        let edited = render(2, edited_recipe, &mut geometry_cache);
        let reset = render(3, EditRecipe::default(), &mut geometry_cache);

        for (label, image) in [("zero", &original), ("edited", &edited), ("reset", &reset)] {
            assert_eq!((image.width(), image.height()), (WIDTH, HEIGHT), "{label}");
        }
        assert_eq!(
            original, reset,
            "reset must restore the decoded preview pixels"
        );
        let edge_count = |image: &image::RgbaImage| {
            (0..WIDTH - 1)
                .step_by(2)
                .filter(|&x| {
                    let left = image.get_pixel(x, 100)[0] as i16;
                    let right = image.get_pixel(x + 1, 100)[0] as i16;
                    (left - right).abs() > 35
                })
                .count()
        };
        let baseline_edges = edge_count(&original);
        let edited_edges = edge_count(&edited);
        eprintln!(
            "PIC_EDIT test_detail dimensions={}x{} fine_edges_zero={} fine_edges_exposure={}",
            WIDTH, HEIGHT, baseline_edges, edited_edges
        );
        assert!(baseline_edges > 100, "fixture should contain fine detail");
        assert!(
            edited_edges * 4 >= baseline_edges * 3,
            "minor exposure edit lost fine edges"
        );
        // Unsupported effects must use the same cached full source, too.
        for (generation, sharpen, clarity) in [(4, 0.425, 0.0), (5, 0.0, 0.201)] {
            let mut recipe = EditRecipe::default();
            recipe.sharpen = sharpen;
            recipe.clarity = clarity;
            let adjusted = render(generation, recipe, &mut geometry_cache);
            assert_eq!(adjusted.dimensions(), (WIDTH, HEIGHT));
            assert!(edge_count(&adjusted) >= baseline_edges * 3 / 4);
        }
        assert_eq!(cache.lock().unwrap().len(), 1, "effects must reuse one decoded source");
        std::fs::remove_file(path).unwrap();
    }

    /// 45.5 step c: a RAW slider (Scene2) rebuilds the base from the
    /// developed frame, a drag draft keeps the frame's size, and the native
    /// frame on release is the export's picture: the RAW stage once, then
    /// the display stages without it.
    #[test]
    #[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md); NEVER commit test images"]
    fn a_raw_slider_rebuilds_the_preview_base_and_never_applies_twice() {
        let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
        let reference = fixtures.join("private/DSC_1255.NEF").to_string_lossy().into_owned();
        let cache = Arc::new(Mutex::new(Vec::new()));
        let mut geometry_cache = None;
        let mut render = |generation, recipe: &EditRecipe, draft_step| {
            let (sender, _receiver) = std::sync::mpsc::channel();
            let job = PreviewJob {
                generation,
                path: reference.clone(),
                rotation: 0,
                target_width: u32::MAX,
                target_height: u32::MAX,
                recipe: recipe.clone(),
                raw: recipe.scene2_settings(true),
                gpu_raw: false,
            measure: None,
                draft_step,
                result_sender: sender,
            };
            render_preview_job_sourced(&job, &cache, &mut geometry_cache).unwrap()
        };
        let as_shot = EditRecipe {
            raw_process: crate::develop::RawProcess::Scene2,
            contrast: 0.2,
            ..EditRecipe::default()
        };
        let brighter = EditRecipe {
            exposure: 0.5,
            ..as_shot.clone()
        };
        let first = render(1, &as_shot, 1);
        assert!(first.raw_stage_applied);
        let draft = render(2, &brighter, 4);
        assert!(draft.raw_stage_applied);
        assert_eq!(draft.image.dimensions(), first.image.dimensions());
        assert_ne!(draft.image, first.image, "the draft shows the slider");
        let released = render(3, &brighter, 1);
        let export =
            super::super::render::render_for_export(&reference, 0, &brighter.encode(), 0, 0, 0)
                .unwrap();
        assert_eq!(released.image.dimensions(), export.dimensions());
        assert_eq!(released.image, export, "editor frame and export differ");
    }

    #[test]
    #[ignore = "requires PIC_TEST_EDIT_REFERENCE for a real local or NFS photo"]
    fn real_photo_zero_exposure_reset_keep_editor_preview_resolution() {
        let reference = std::env::var("PIC_TEST_EDIT_REFERENCE")
            .expect("set PIC_TEST_EDIT_REFERENCE to a local path or NFS URI");
        let native = crate::thumbnail::decode_for_viewer(&reference, u32::MAX, u32::MAX).unwrap();
        let source_dimensions = native.dimensions();
        let source_pixels = native.clone();
        assert!(
            source_dimensions.0 > 2000 && source_dimensions.1 > 1000,
            "unexpected source resolution: {source_dimensions:?}"
        );
        let cache = Arc::new(Mutex::new(Vec::new()));
        for (index, rotation) in [0, 90, 270].into_iter().enumerate() {
            let (target_width, target_height) = preview_target_dimensions(
                source_dimensions.0 as i64,
                source_dimensions.1 as i64,
            );
            let mut geometry_cache = None;
            let render =
                |generation, recipe: EditRecipe, geometry_cache: &mut Option<PreviewGeometry>| {
                    let (sender, _receiver) = std::sync::mpsc::channel();
                    let job = PreviewJob {
                        generation,
                        path: reference.clone(),
                        rotation,
                        target_width,
                        target_height,
                        recipe,
                        raw: None,
                        gpu_raw: false,
            measure: None,
                        draft_step: 1,
                        result_sender: sender,
                    };
                    render_preview_job(&job, &cache, geometry_cache).unwrap()
                };

            let generation = (index as u64) * 3;
            let original = render(generation + 1, EditRecipe::default(), &mut geometry_cache);
            let mut recipe = EditRecipe::default();
            recipe.exposure = -0.03;
            let edited = render(generation + 2, recipe, &mut geometry_cache);
            let reset = render(generation + 3, EditRecipe::default(), &mut geometry_cache);
            let expected_original = match rotation {
                90 => image::imageops::rotate90(&source_pixels),
                270 => image::imageops::rotate270(&source_pixels),
                _ => source_pixels.clone(),
            };
            let expected_dimensions = if matches!(rotation, 90 | 270) {
                (source_dimensions.1, source_dimensions.0)
            } else {
                source_dimensions
            };
            assert_eq!(original.dimensions(), expected_dimensions, "rotation {rotation}");
            assert_eq!(
                original, expected_original,
                "neutral CPU preview changed decoded sensor-render pixels at rotation {rotation}"
            );
            assert_eq!(edited.dimensions(), expected_dimensions, "rotation {rotation}");
            assert_eq!(reset.dimensions(), expected_dimensions, "rotation {rotation}");
            assert_eq!(original, reset, "reset after rotation {rotation}");
            eprintln!(
                "PIC_EDIT real_photo rotation={} source={}x{} exposure={}x{} reset=identical",
                rotation,
                source_dimensions.0,
                source_dimensions.1,
                edited.width(),
                edited.height(),
            );
        }
    }
}
