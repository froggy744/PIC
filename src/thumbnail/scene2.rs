// Stored thumbnails of Scene2-edited RAW photos (candidate 46, #282).
//
// The gallery's thumbnail of an unedited RAW is the camera JPEG. Once a RAW
// is edited under Scene2, the editor, Fit, 1:1 and export all start from the
// sensor develop with the recipe's RAW stage, so its thumbnail does too: an
// extra entry in the same cache directory, holding the develop with the RAW
// stage only. The display stages (every other slider, crop, rotation) still
// apply on top at thumbnail size, so they never develop.
//
// Filled from the editor's own frame when it is still in memory (right after
// Done: no develop at all), otherwise by one low-priority background worker
// that develops after the visible plain thumbnails are done and keeps no
// frame afterwards. The key carries everything the pixels depend on, so a
// changed file, RAW setting, size or engine version simply misses; cache
// cleanup removes entries no current recipe references.

/// Background develops waiting at most; the newest requests win. As many as
/// the gallery keeps thumbnails in memory: an edit pasted on a folder asks
/// for a screenful and what is warmed ahead of it at once.
const SCENE2_QUEUE_LIMIT: usize = 512;

#[derive(Clone)]
struct Scene2ThumbnailJob {
    path: String,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
    settings: crate::develop::Scene2Settings,
}

#[derive(Default)]
struct Scene2Queue {
    jobs: VecDeque<Scene2ThumbnailJob>,
    queued: HashSet<String>,
    /// Entries whose develop failed: not retried this session.
    failed: HashSet<String>,
    /// Of RAWs that Scene2 does not develop (unsupported layout, camera-JPEG
    /// fallback).
    undevelopable: HashSet<String>,
}

/// What became of stand-ins since the last look, by photo.
#[derive(Default)]
pub struct StandInNews {
    /// The photo's own thumbnail can be had now: load it again.
    pub ended: Vec<PathBuf>,
    /// Its develop was dropped for newer ones. Nothing will follow, so do not
    /// keep the stand-in: the photo asks again when it is next shown.
    pub dropped: Vec<PathBuf>,
}

static STAND_IN_NEWS: Mutex<StandInNews> = Mutex::new(StandInNews {
    ended: Vec::new(),
    dropped: Vec::new(),
});

/// Every surface that keeps stand-ins hears of these and of
/// [`take_priority_completions`], where a stored develop is reported.
pub fn take_stand_in_news() -> StandInNews {
    STAND_IN_NEWS
        .lock()
        .map(|mut news| std::mem::take(&mut *news))
        .unwrap_or_default()
}

/// A stand-in was loaded for `path`, and its develop was stored meanwhile.
pub(crate) fn stand_in_ended(path: &str) {
    if let Ok(mut news) = STAND_IN_NEWS.lock() {
        news.ended.push(PathBuf::from(path));
    }
}

static SCENE2_QUEUE: OnceLock<Arc<(Mutex<Scene2Queue>, Condvar)>> = OnceLock::new();

/// The stored Scene2 thumbnail's file name: the photo, its fingerprint, the
/// RAW-stage settings, the size and the develop engine's versions.
pub fn scene2_cache_file_name(
    path: &str,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
    settings: &crate::develop::Scene2Settings,
    max_edge: u32,
) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"scene2-thumbnail\0");
    hasher.update(path.as_bytes());
    hasher.update(b"\0");
    hasher.update(mtime.unwrap_or_default().to_string().as_bytes());
    hasher.update(b"\0");
    hasher.update(size_bytes.unwrap_or_default().to_string().as_bytes());
    hasher.update(b"\0");
    for value in [
        settings.exposure,
        settings.temperature,
        settings.tint,
        settings.recovery,
    ] {
        hasher.update(&value.to_bits().to_le_bytes());
    }
    // Only when used, so other photos keep their stored thumbnails.
    for value in settings.area.iter().flat_map(|area| area.values()) {
        hasher.update(&value.to_bits().to_le_bytes());
    }
    if settings.noise != 0.0 {
        hasher.update(b"noise");
        hasher.update(&settings.noise.to_bits().to_le_bytes());
    }
    hasher.update(&max_edge.to_le_bytes());
    hasher.update(crate::develop::scene2_thumbnail_version().as_bytes());
    // Lossless: on detailed photos even a quality-98 JPEG moved p99 ΔE00
    // past 3 against the editor frame, the gate this cache is held to.
    format!("{}.png", hasher.finalize().to_hex())
}

fn scene2_cache_path_in(
    thumbs: &Path,
    path: &str,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
    settings: &crate::develop::Scene2Settings,
    max_edge: u32,
) -> PathBuf {
    let name = scene2_cache_file_name(path, mtime, size_bytes, settings, max_edge);
    shard_dir_in(&thumbs.join("files"), &name).join(name)
}

/// Where the stored Scene2 thumbnail for the current thumbnail size lives.
pub fn scene2_cache_path(
    path: &str,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
    settings: &crate::develop::Scene2Settings,
) -> Result<PathBuf> {
    Ok(scene2_cache_path_in(
        &cache_dir()?,
        path,
        mtime,
        size_bytes,
        settings,
        thumbnail_size(),
    ))
}

/// The RAW-stage settings whose thumbnail the gallery should show for this
/// photo: `Some` only for a RAW with a Scene2 edit. Unedited RAWs and
/// Legacy1 edits keep the camera-JPEG thumbnail.
pub(crate) fn scene2_thumbnail_settings(
    path: &str,
    recipe: &crate::edit::EditRecipe,
) -> Option<crate::develop::Scene2Settings> {
    if recipe.is_default() {
        return None;
    }
    recipe.scene2_settings(is_raw(path))
}

/// What the thumbnail of a photo is made from, and with which recipe. Every
/// surface that draws an edited thumbnail asks here: a Scene2 edit's RAW
/// stage belongs on the sensor data, and blows out the camera JPEG.
pub(crate) enum EditedSource {
    /// The stored develop, which has the RAW stage, and the recipe without it.
    Developed(PathBuf, crate::edit::EditRecipe),
    /// A Scene2 edit whose develop is not stored yet: the regular thumbnail
    /// stands in, with the recipe without its RAW stage, which would blow it
    /// out. Never keep it as the final image.
    StandIn(crate::edit::EditRecipe),
    /// The regular thumbnail with the whole recipe.
    Plain,
}

/// What to do about a develop that is not stored yet.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DevelopMiss {
    /// Nothing: only look.
    Leave,
    /// Queue it in the background. Cheap enough for the GTK thread.
    Queue,
    /// Make it here when the editor's frame is still in memory, else queue
    /// it. For worker threads.
    MakeOrQueue,
}

pub(crate) fn edited_source(
    path: &str,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
    recipe: &crate::edit::EditRecipe,
    miss: DevelopMiss,
) -> EditedSource {
    let Some(settings) = scene2_thumbnail_settings(path, recipe) else {
        return EditedSource::Plain;
    };
    let Ok(destination) = scene2_cache_path(path, mtime, size_bytes, &settings) else {
        return EditedSource::Plain;
    };
    if destination.is_file()
        || (miss == DevelopMiss::MakeOrQueue
            && scene2_thumbnail_ready(path, mtime, size_bytes, &settings).is_some())
    {
        return EditedSource::Developed(destination, recipe.display_stage());
    }
    // A RAW that Scene2 cannot develop: the editor, too, starts from its
    // camera JPEG with the whole recipe.
    // Any other failure keeps the stand-in: the RAW stage would blow it out.
    let undevelopable = SCENE2_QUEUE.get().is_some_and(|queue| {
        queue.0.lock().is_ok_and(|state| {
            let key = destination.to_string_lossy();
            state.undevelopable.contains(key.as_ref())
        })
    });
    if undevelopable {
        return EditedSource::Plain;
    }
    if miss != DevelopMiss::Leave {
        request_scene2_thumbnail(path.to_owned(), mtime, size_bytes, settings);
    }
    EditedSource::StandIn(recipe.display_stage())
}

/// Fit's picture of an edited RAW from its camera JPEG, without developing.
pub(crate) struct RecolouredJpeg {
    pub(crate) image: image::RgbaImage,
    /// What is left to apply.
    pub(crate) recipe: crate::edit::EditRecipe,
    /// The small develop is not stored yet, so the RAW sliders do not show.
    /// It is queued; never keep this picture.
    pub(crate) stand_in: bool,
}

/// Whether a [`RecolouredJpeg::stand_in`] can now be replaced.
pub(crate) fn recolour_is_ready(path: &str, mtime: i64, size_bytes: i64, recipe: &str) -> bool {
    let recipe = crate::edit::EditRecipe::decode(recipe);
    !matches!(
        edited_source(path, Some(mtime), Some(size_bytes), &recipe, DevelopMiss::Leave),
        EditedSource::StandIn(_)
    )
}

/// What [`fresh_colours`] asks the develop for. It renders at least eight
/// times as many pixels across: a sixteenth of a 24 MP frame.
const FRESH_COLOURS_EDGE: u32 = 160;

/// What the stored develop will show, while it is missing and the editor's
/// frame is still in memory: right after an edit. The viewer waits for this,
/// and storing the real one takes two seconds with an area tone.
fn fresh_colours(
    path: &str,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
    settings: &crate::develop::Scene2Settings,
) -> Option<image::RgbImage> {
    if scene2_cache_path(path, mtime, size_bytes, settings).ok()?.is_file() {
        return None;
    }
    let small =
        crate::develop::scene2_proxy_float(Path::new(path), settings, FRESH_COLOURS_EDGE).ok()??;
    let small = apply_orientation(DynamicImage::ImageRgba32F(small), exif_orientation(path));
    let small = resize_with_max(small.to_rgb8(), thumbnail_size()).ok()?;
    request_scene2_thumbnail(path.to_owned(), mtime, size_bytes, *settings);
    Some(small)
}

/// `camera` in the colours of the photo's develop. For worker threads.
pub(crate) fn recolour_camera_jpeg(
    camera: image::RgbaImage,
    path: &str,
    mtime: i64,
    size_bytes: i64,
    recipe: crate::edit::EditRecipe,
) -> RecolouredJpeg {
    let started = std::time::Instant::now();
    let miss = DevelopMiss::MakeOrQueue;
    let (file_time, file_size) = (Some(mtime), Some(size_bytes));
    let fresh = scene2_thumbnail_settings(path, &recipe)
        .and_then(|settings| fresh_colours(path, file_time, file_size, &settings));
    let (image, recipe, stand_in) = if let Some(develop) = fresh {
        let image = recolour::recolour(camera.clone(), &develop).unwrap_or(camera);
        (image, recipe.display_stage(), false)
    } else {
        match edited_source(path, file_time, file_size, &recipe, miss) {
            EditedSource::Developed(file, display) => {
                let develop = image::open(file).ok().map(DynamicImage::into_rgb8);
                let image = develop
                    .and_then(|develop| recolour::recolour(camera.clone(), &develop))
                    .unwrap_or(camera);
                (image, display, false)
            }
            EditedSource::StandIn(display) => (camera, display, true),
            EditedSource::Plain => (camera, recipe, false),
        }
    };
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=recolour stand_in={stand_in} output={}x{} elapsed_ms={}",
            image.width(),
            image.height(),
            started.elapsed().as_millis()
        );
    }
    RecolouredJpeg {
        image,
        recipe,
        stand_in,
    }
}

static MAKING: (Mutex<BTreeSet<PathBuf>>, Condvar) = (Mutex::new(BTreeSet::new()), Condvar::new());

/// The one maker of a stored thumbnail, until dropped.
struct Making(PathBuf);

impl Making {
    /// Waits while another thread makes the same one.
    fn start(destination: &Path) -> Self {
        let mut making = MAKING.0.lock().unwrap_or_else(|e| e.into_inner());
        while making.contains(destination) {
            making = MAKING.1.wait(making).unwrap_or_else(|e| e.into_inner());
        }
        making.insert(destination.to_path_buf());
        Self(destination.to_path_buf())
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        let mut making = MAKING.0.lock().unwrap_or_else(|e| e.into_inner());
        making.remove(&self.0);
        MAKING.1.notify_all();
    }
}

/// The stored thumbnail, creating it from a frame already in memory when
/// there is one. `None`: not stored yet and no frame to make it from.
pub(crate) fn scene2_thumbnail_ready(
    path: &str,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
    settings: &crate::develop::Scene2Settings,
) -> Option<PathBuf> {
    let destination = scene2_cache_path(path, mtime, size_bytes, settings).ok()?;
    if destination.is_file() {
        return Some(destination);
    }
    // Right after an edit the gallery, the photostrip and the viewer all ask
    // for the same one: the first makes it, the others wait for it.
    let _making = Making::start(&destination);
    if destination.is_file() {
        return Some(destination);
    }
    match create_scene2_thumbnail(path, settings, &destination, true) {
        Ok(true) => Some(destination),
        _ => None,
    }
}

/// Develop and store the thumbnail. `Ok(false)`: nothing written (no frame
/// in memory with `cached_only`, or a RAW Scene2 does not develop).
fn create_scene2_thumbnail(
    path: &str,
    settings: &crate::develop::Scene2Settings,
    destination: &Path,
    cached_only: bool,
) -> Result<bool> {
    let _cache_guard = cache_generation_guard()?;
    let started = std::time::Instant::now();
    let max_edge = thumbnail_size();
    let developed = match crate::develop::scene2_thumbnail_float(
        Path::new(path),
        settings,
        max_edge,
        cached_only,
        &|| false,
    ) {
        Ok(Some(image)) => image,
        Ok(None) => return Ok(false),
        Err(error)
            if error
                .downcast_ref::<crate::develop::UnsupportedLayout>()
                .is_some() =>
        {
            return Ok(false)
        }
        Err(error) if raw_source::RawFailure::classify(&error).falls_back_to_camera_jpeg(true) => {
            return Ok(false)
        }
        Err(error) => return Err(error),
    };
    let oriented = apply_orientation(
        DynamicImage::ImageRgba32F(developed),
        exif_orientation(path),
    );
    let resized = resize_with_max(oriented.to_rgb8(), max_edge)?;
    let mut encoded = Cursor::new(Vec::new());
    resized.write_to(&mut encoded, image::ImageFormat::Png)?;
    let encoded = encoded.into_inner();
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    // Beside the destination, then renamed: a reader never sees half a file.
    let temporary = destination.with_extension("thumb-tmp");
    if let Err(error) =
        fs::write(&temporary, encoded).and_then(|_| fs::rename(&temporary, destination))
    {
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_THUMBNAIL scene2_write cached_only={cached_only} output={}x{} elapsed_ms={} uri={path}",
            resized.width(),
            resized.height(),
            started.elapsed().as_millis()
        );
    }
    Ok(true)
}

/// Queue a background develop of the stored thumbnail; the tile refreshes
/// when it lands (through the priority completions).
pub(crate) fn request_scene2_thumbnail(
    path: String,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
    settings: crate::develop::Scene2Settings,
) {
    let queue = SCENE2_QUEUE.get_or_init(|| {
        let queue = Arc::new((Mutex::new(Scene2Queue::default()), Condvar::new()));
        let worker = Arc::clone(&queue);
        let _ = std::thread::Builder::new()
            .name("pic-scene2-thumbnails".into())
            .spawn(move || scene2_thumbnail_worker(&worker));
        queue
    });
    let Ok(destination) = scene2_cache_path(&path, mtime, size_bytes, &settings) else {
        return;
    };
    let key = destination.to_string_lossy().into_owned();
    let Ok(mut state) = queue.0.lock() else {
        return;
    };
    if state.failed.contains(&key)
        || state.undevelopable.contains(&key)
        || !state.queued.insert(key)
    {
        return;
    }
    state.jobs.push_front(Scene2ThumbnailJob {
        path,
        mtime,
        size_bytes,
        settings,
    });
    while state.jobs.len() > SCENE2_QUEUE_LIMIT {
        if let Some(dropped) = state.jobs.pop_back() {
            if let Ok(destination) = scene2_cache_path(
                &dropped.path,
                dropped.mtime,
                dropped.size_bytes,
                &dropped.settings,
            ) {
                state.queued.remove(destination.to_string_lossy().as_ref());
            }
            if let Ok(mut news) = STAND_IN_NEWS.lock() {
                news.dropped.push(PathBuf::from(dropped.path));
            }
        }
    }
    queue.1.notify_one();
}

fn scene2_thumbnail_worker(queue: &(Mutex<Scene2Queue>, Condvar)) {
    loop {
        let job = {
            let Ok(mut state) = queue.0.lock() else {
                return;
            };
            loop {
                if let Some(job) = state.jobs.pop_front() {
                    break job;
                }
                state = match queue.1.wait(state) {
                    Ok(state) => state,
                    Err(_) => return,
                };
            }
        };
        // Low priority: plain thumbnails and scrolling go first.
        while priority_pending_count() > 0 || crate::grid::motion::scrolling() {
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        let Ok(destination) =
            scene2_cache_path(&job.path, job.mtime, job.size_bytes, &job.settings)
        else {
            continue;
        };
        let key = destination.to_string_lossy().into_owned();
        let available = crate::source::file_available(&job.path);
        let mut undevelopable = false;
        // The gallery may be making it from the editor's frame.
        let making = Making::start(&destination);
        let written = destination.is_file()
            || available && match create_scene2_thumbnail(&job.path, &job.settings, &destination, false) {
                Ok(written) => {
                    undevelopable = !written;
                    written
                }
                Err(error) => {
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!(
                            "PIC_THUMBNAIL scene2_failed uri={} error={error:#}",
                            job.path
                        );
                    }
                    false
                }
            };
        drop(making);
        if let Ok(mut state) = queue.0.lock() {
            state.queued.remove(&key);
            // An original that is offline now may develop later.
            if undevelopable {
                state.undevelopable.insert(key);
            } else if !written && available {
                state.failed.insert(key);
            }
        }
        if undevelopable {
            stand_in_ended(&job.path);
        }
        if written {
            if let Ok(mut completions) = PRIORITY_COMPLETIONS
                .get_or_init(|| Mutex::new(Vec::new()))
                .lock()
            {
                completions.push(PathBuf::from(&job.path));
            }
        }
    }
}

#[cfg(test)]
mod scene2_thumbnail_tests {
    use super::*;

    #[test]
    #[ignore = "requires PIC_TEST_REMOTE_RAW pointing to an accessible RAW URI"]
    fn remote_scene2_thumbnail_develops() {
        let path = std::env::var("PIC_TEST_REMOTE_RAW").unwrap();
        let settings = crate::develop::Scene2Settings::default();
        let destination = std::env::temp_dir().join(format!("pic-remote-scene2-{}.png", std::process::id()));
        assert!(create_scene2_thumbnail(&path, &settings, &destination, false).unwrap());
        let image = image::open(&destination).unwrap();
        assert!(image.width() > 0 && image.height() > 0);
        fs::remove_file(destination).unwrap();
    }

    /// The viewer keeps the picture these colours make, so it must not differ
    /// from the one the stored develop makes later.
    #[test]
    #[ignore = "needs PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md) and an empty XDG_CACHE_HOME"]
    fn fresh_colours_are_those_of_the_stored_develop() {
        let _open = crate::full_resolution::FullResolutionUse::acquire();
        let fixtures = std::env::var("PIC_RAW_FIXTURES").unwrap();
        for (name, exposure) in [("Z5_DX_lossless", 0.0), ("DSC_1255", 0.7), ("DSC_1284", -0.6)] {
            let path = format!("{fixtures}/private/{name}.NEF");
            let settings = crate::develop::Scene2Settings {
                area: crate::develop::AreaTone::decode("1,1,0.17,0.79,0.16,0.06,0.12"),
                ..settings(exposure)
            };
            crate::develop::camera_image_for(Path::new(&path), &settings, &|| false).unwrap();
            let started = std::time::Instant::now();
            let fresh = fresh_colours(&path, Some(1), Some(1), &settings).unwrap();
            let fresh_ms = started.elapsed().as_millis();
            let started = std::time::Instant::now();
            let stored = std::env::temp_dir().join(format!("pic-fresh-{}.png", std::process::id()));
            assert!(create_scene2_thumbnail(&path, &settings, &stored, true).unwrap());
            let stored_ms = started.elapsed().as_millis();
            let develop = image::open(&stored).unwrap().into_rgb8();
            fs::remove_file(stored).unwrap();
            assert_eq!(fresh.dimensions(), develop.dimensions());
            let camera = decode_for_viewer(&path, 1600, 1000).unwrap();
            let [a, b] = [&fresh, &develop]
                .map(|develop| recolour::recolour(camera.clone(), develop).unwrap());
            let mut apart: Vec<u8> = a.iter().zip(b.iter()).map(|(a, b)| a.abs_diff(*b)).collect();
            apart.sort_unstable();
            let mean = apart.iter().map(|v| f64::from(*v)).sum::<f64>() / apart.len() as f64;
            let p999 = apart[apart.len() * 999 / 1000];
            println!("{name}: {fresh_ms} ms instead of {stored_ms}, mean {mean:.3}, p99.9 {p999}, worst {}", apart[apart.len() - 1]);
            assert!(mean < 0.5 && p999 <= 3, "{name}: mean {mean}, p99.9 {p999}");
        }
    }

    fn settings(exposure: f32) -> crate::develop::Scene2Settings {
        crate::develop::Scene2Settings {
            exposure,
            temperature: 0.0,
            ..Default::default()
        }
    }

    #[test]
    fn the_stored_thumbnail_key_follows_file_settings_and_size() {
        let name = |path: &str, mtime, exposure, size| {
            scene2_cache_file_name(path, Some(mtime), Some(10), &settings(exposure), size)
        };
        let base = name("/p/a.nef", 1, 0.5, 320);
        assert_eq!(base, name("/p/a.nef", 1, 0.5, 320));
        assert_ne!(base, name("/p/b.nef", 1, 0.5, 320), "another photo");
        assert_ne!(base, name("/p/a.nef", 2, 0.5, 320), "the file changed");
        assert_ne!(base, name("/p/a.nef", 1, 0.6, 320), "a RAW setting changed");
        assert_ne!(
            base,
            name("/p/a.nef", 1, 0.5, 640),
            "thumbnail quality changed"
        );
        let area = crate::develop::Scene2Settings {
            area: crate::develop::AreaTone::decode("1,1,0,0.5,0,0,0"),
            ..settings(0.5)
        };
        assert_ne!(
            base,
            scene2_cache_file_name("/p/a.nef", Some(1), Some(10), &area, 320),
            "an area tone was added"
        );
        assert_ne!(
            base,
            cache_file_name("/p/a.nef", Some(1), Some(10)),
            "never the plain entry"
        );
    }

    #[test]
    fn one_thread_at_a_time_makes_a_stored_thumbnail() {
        let (same, other) = (Path::new("/t/making-a.png"), Path::new("/t/making-b.png"));
        let first = Making::start(same);
        drop(Making::start(other)); // another photo does not wait
        let (sent, started) = std::sync::mpsc::channel();
        let second = std::thread::spawn(move || {
            let _making = Making::start(same);
            sent.send(()).unwrap();
        });
        let wait = std::time::Duration::from_millis(100);
        assert!(started.recv_timeout(wait).is_err(), "it did not wait");
        drop(first);
        started.recv_timeout(wait * 50).unwrap();
        second.join().unwrap();
    }

    #[test]
    fn only_scene2_edits_of_raw_photos_get_a_stored_thumbnail() {
        let edited = crate::edit::EditRecipe {
            exposure: 0.5,
            ..Default::default()
        };
        assert!(scene2_thumbnail_settings("/p/a.nef", &edited).is_some());
        assert!(scene2_thumbnail_settings("/p/a.nef", &Default::default()).is_none());
        assert!(scene2_thumbnail_settings("/p/a.jpg", &edited).is_none());
        assert!(scene2_thumbnail_settings("smb://host/a.nef", &edited).is_some());
        assert!(scene2_thumbnail_settings("nfs://host/share/a.dng", &edited).is_some());
        let legacy = crate::edit::EditRecipe {
            raw_process: crate::develop::RawProcess::Legacy1,
            ..edited
        };
        assert!(scene2_thumbnail_settings("/p/a.nef", &legacy).is_none());
    }

    #[test]
    fn a_raw_edit_stands_in_until_its_develop_is_stored_and_then_loses_the_raw_stage() {
        let path = format!("/nowhere/edited-source-{}.nef", std::process::id());
        let recipe = crate::edit::EditRecipe {
            exposure: 1.5,
            contrast: 0.2,
            ..Default::default()
        };
        let source =
            |path: &str| edited_source(path, Some(1), Some(2), &recipe, DevelopMiss::Leave);
        assert!(matches!(source("/p/a.jpg"), EditedSource::Plain));
        let EditedSource::StandIn(meanwhile) = source(&path) else {
            panic!("nothing is stored yet");
        };
        assert_eq!((meanwhile.exposure, meanwhile.contrast), (0.0, 0.2));

        let settings = scene2_thumbnail_settings(&path, &recipe).unwrap();
        let stored = scene2_cache_path(&path, Some(1), Some(2), &settings).unwrap();
        fs::create_dir_all(stored.parent().unwrap()).unwrap();
        image::RgbImage::from_pixel(6, 4, image::Rgb([90, 90, 90]))
            .save(&stored)
            .unwrap();
        let developed = source(&path);
        fs::remove_file(&stored).unwrap();
        let EditedSource::Developed(file, display) = developed else {
            panic!("the stored develop is used");
        };
        assert_eq!(file, stored);
        assert_eq!((display.exposure, display.contrast), (0.0, 0.2));
    }

    #[test]
    fn a_stand_in_never_waits_for_a_develop_that_will_not_come() {
        // Hold the worker, as scrolling does.
        crate::grid::motion::scroll_moved(true);
        take_stand_in_news();
        let recipe = crate::edit::EditRecipe {
            exposure: 1.5,
            ..Default::default()
        };
        let path = |i: usize| format!("/nowhere/paste-{}-{i}.nef", std::process::id());
        let source = |i: usize, miss| edited_source(&path(i), Some(1), Some(2), &recipe, miss);
        let asked = SCENE2_QUEUE_LIMIT + 10;
        for i in 0..asked {
            assert!(matches!(source(i, DevelopMiss::Queue), EditedSource::StandIn(_)));
        }
        let queue = SCENE2_QUEUE.get().unwrap();
        let waiting = queue.0.lock().unwrap().jobs.len();
        let dropped = take_stand_in_news().dropped;
        // The worker may have taken any one of them before it paused.
        assert_eq!(waiting, SCENE2_QUEUE_LIMIT);
        assert!((9..=10).contains(&dropped.len()), "{dropped:?}");
        let oldest: Vec<PathBuf> = (0..=10).map(|i| PathBuf::from(path(i))).collect();
        assert!(
            dropped.iter().all(|path| oldest.contains(path)),
            "{dropped:?}"
        );

        let settings = scene2_thumbnail_settings(&path(asked), &recipe).unwrap();
        let key = scene2_cache_path(&path(asked), Some(1), Some(2), &settings).unwrap();
        let key = key.to_string_lossy().into_owned();
        queue.0.lock().unwrap().failed.insert(key.clone());
        assert!(
            matches!(source(asked, DevelopMiss::Leave), EditedSource::StandIn(_)),
            "a read error must not put the RAW stage on the camera JPEG"
        );
        queue.0.lock().unwrap().undevelopable.insert(key);
        assert!(matches!(source(asked, DevelopMiss::Leave), EditedSource::Plain));

        queue.0.lock().unwrap().jobs.clear();
        crate::grid::motion::scroll_settled();
    }
}
