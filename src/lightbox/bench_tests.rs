//! Lightbox large-image benchmark. Ignored; run one scenario per process,
//! under Xvfb with the AGENTS.md display-test command. It only uses the
//! public lightbox API so the same file runs on older commits for comparison.
//!
//! PIC_BENCH_LIGHTBOX_SCENARIO  cold_fit | fit_100 | fit_100_fit_100 |
//!                              toggle_repeat | png_jpeg_raw | png_cached |
//!                              rapid | sustained | held | close_decoding
//! PIC_BENCH_LIGHTBOX_PNG       large PNG
//! PIC_BENCH_LIGHTBOX_JPEG      JPEG
//! PIC_BENCH_LIGHTBOX_RAW       RAW
//! PIC_BENCH_LIGHTBOX_SET       '|'-separated photos for rapid navigation
//! PIC_BENCH_LIGHTBOX_HELD      '|'-separated photos stepped through with a held
//!                              arrow key; PIC_BENCH_LIGHTBOX_RECIPE edits them,
//!                              PIC_BENCH_LIGHTBOX_AHEAD=off loads none ahead
//! PIC_BENCH_LIGHTBOX_SUSTAINED '|'-separated large photos for sustained navigation
//!
//! `scripts/bench-lightbox-large-images.sh` runs every scenario five times and
//! prints only the summary.

use super::*;
use std::time::{Duration, Instant};

fn bench_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

fn bench_photo(path: &str, id: i64) -> PhotoObject {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).unwrap();
    let (width, height) = image::image_dimensions(path).unwrap_or((4000, 3000));
    glib::Object::builder()
        .property("id", id)
        .property("path", path)
        .property("width", width as i64)
        .property("height", height as i64)
        .property("mtime", meta.mtime())
        .property("size-bytes", meta.size() as i64)
        .property("original-available", true)
        .build()
}

fn proc_mb(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|line| line.starts_with(field))
        .and_then(|line| line.split_whitespace().nth(1)?.parse::<u64>().ok())
        .unwrap_or(0)
        / 1024
}

fn reset_peak() {
    // "5" resets VmHWM (peak RSS) to the current RSS.
    let _ = std::fs::write("/proc/self/clear_refs", "5");
}

fn pump(duration: Duration) {
    let context = glib::MainContext::default();
    let until = Instant::now() + duration;
    while Instant::now() < until {
        while context.pending() {
            context.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn shown(lightbox: &Lightbox) -> Option<gtk::gdk::Texture> {
    lightbox
        .pane
        .picture
        .paintable()
        .and_then(|paintable| paintable.downcast::<gtk::gdk::Texture>().ok())
}

/// Milliseconds until the picture shows a texture other than `previous`
/// that satisfies `accept`.
fn wait_texture(
    lightbox: &Lightbox,
    previous: Option<&gtk::gdk::Texture>,
    accept: impl Fn(&gtk::gdk::Texture) -> bool,
) -> (u128, gtk::gdk::Texture) {
    let context = glib::MainContext::default();
    let started = Instant::now();
    loop {
        while context.pending() {
            context.iteration(false);
        }
        if let Some(texture) = shown(lightbox) {
            if previous.is_none_or(|previous| previous != &texture) && accept(&texture) {
                return (started.elapsed().as_millis(), texture);
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "timed out waiting for texture"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Instant of the last painted frame of `window` (the texture is presented).
fn paint_watch(window: &gtk::Window) -> Rc<Cell<Option<Instant>>> {
    let painted = Rc::new(Cell::new(None));
    let clock = window.frame_clock().expect("window frame clock");
    let painted_for_clock = painted.clone();
    clock.connect_after_paint(move |_| painted_for_clock.set(Some(Instant::now())));
    painted
}

/// Milliseconds from `started` until a frame was painted after `shown_at`.
fn wait_present(
    lightbox: &Lightbox,
    painted: &Cell<Option<Instant>>,
    started: Instant,
    shown_at: Instant,
) -> u128 {
    let context = glib::MainContext::default();
    lightbox.pane.picture.queue_draw();
    loop {
        while context.pending() {
            context.iteration(false);
        }
        if let Some(at) = painted.get().filter(|at| *at > shown_at) {
            return at.duration_since(started).as_millis();
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "frame never painted"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// One navigation step, dwelling `dwell`: time until the next photo's texture
/// is set and until the first frame painted with it (None: not presented
/// before the next step, i.e. skipped by rapid navigation).
fn navigate_step(
    lightbox: &Lightbox,
    painted: &Cell<Option<Instant>>,
    direction: i32,
    dwell: Duration,
) -> (Option<u128>, Option<u128>) {
    let context = glib::MainContext::default();
    let before = shown(lightbox);
    let started = Instant::now();
    lightbox.navigate_photo(direction);
    let (mut display, mut present, mut shown_at) = (None, None, None);
    while started.elapsed() < dwell {
        while context.pending() {
            context.iteration(false);
        }
        if display.is_none() && shown(lightbox) != before {
            display = Some(started.elapsed().as_millis());
            shown_at = Some(Instant::now());
            lightbox.pane.picture.queue_draw();
        } else if let (Some(shown_at), None) = (shown_at, present) {
            if let Some(at) = painted.get().filter(|at| *at > shown_at) {
                present = Some(at.duration_since(started).as_millis());
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    (display, present)
}

fn process_threads() -> (usize, usize) {
    let mut total = 0;
    let mut dropping = 0;
    for task in std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
    {
        total += 1;
        let comm = std::fs::read_to_string(task.path().join("comm")).unwrap_or_default();
        if comm.starts_with("viewer-retain") {
            dropping += 1;
        }
    }
    (total, dropping)
}

fn ms_text(ms: Option<u128>) -> String {
    ms.map_or("-".to_string(), |ms| ms.to_string())
}

fn report(scenario: &str, step: &str, ms: Option<u128>) {
    // Let prefetch and late workers finish so memory is the settled value.
    pump(Duration::from_millis(1200));
    println!(
        "BENCH scenario={scenario} step={step} ms={} rss_mb={} peak_mb={}",
        ms.map_or("-".to_string(), |ms| ms.to_string()),
        proc_mb("VmRSS:"),
        proc_mb("VmHWM:"),
    );
}

/// A RAW the user rests on is developed before Edit asks for it, and its 1:1
/// pixels are made; one only passed by is not, and reopening the same photo
/// develops it again.
#[test]
#[ignore = "needs a GTK display and PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md)"]
fn a_raw_rested_on_is_developed_ahead() {
    gtk::init().unwrap();
    let fixtures = bench_env("PIC_RAW_FIXTURES");
    let paths = ["Z5_DX_lossless.NEF", "DSC_1255.NEF", "DSC_1284.NEF"]
        .map(|name| format!("{fixtures}/private/{name}"));
    let photos: Vec<_> = (1..).zip(&paths).map(|(id, path)| bench_photo(path, id)).collect();
    let lightbox = Lightbox::new();
    let window = gtk::Window::builder()
        .default_width(1600)
        .default_height(900)
        .child(&lightbox.root)
        .build();
    window.present();
    pump(Duration::from_millis(300));
    let kept = || crate::develop::kept_develop_paths();
    let has = |path: &str| kept().iter().any(|kept| kept.as_path() == std::path::Path::new(path));
    let wait_for = |path: &str| {
        let started = Instant::now();
        while !has(path) {
            assert!(started.elapsed() < Duration::from_secs(20), "{path} not developed");
            pump(Duration::from_millis(20));
        }
        println!("BENCH develop_ahead_ms={}", started.elapsed().as_millis());
    };

    lightbox.open(photos.clone(), 0);
    pump(Duration::from_millis(300));
    lightbox.navigate_photo(1);
    pump(Duration::from_millis(200));
    lightbox.navigate_photo(1);
    wait_for(&paths[2]);
    assert!(!has(&paths[0]) && !has(&paths[1]), "passed by: {:?}", kept());

    // What Edit asks for is there.
    let settings = crate::edit::EditRecipe::decode_for_photo("", true)
        .scene2_settings(true)
        .unwrap();
    let started = Instant::now();
    crate::develop::camera_image_for(std::path::Path::new(&paths[2]), &settings, &|| false)
        .unwrap();
    println!("BENCH edit_frame_ms={}", started.elapsed().as_millis());
    assert!(started.elapsed() < Duration::from_millis(100));

    // So are the pixels of 1:1, which then shows at once.
    let started = Instant::now();
    while lightbox.pane.textures.native(&photos[2]).is_none() {
        assert!(started.elapsed() < Duration::from_secs(20), "no 1:1 pixels");
        pump(Duration::from_millis(20));
    }
    println!("BENCH native_ahead_ms={}", started.elapsed().as_millis());
    let fit = picture_intrinsic_dimensions(&lightbox.pane.picture);
    lightbox.set_one_to_one(true);
    let native = picture_intrinsic_dimensions(&lightbox.pane.picture);
    assert!(native.0 > fit.0 * 2, "1:1 shows {native:?} after Fit {fit:?}");
    lightbox.set_one_to_one(false);
    lightbox.navigate_photo(-1);
    assert!(lightbox.pane.textures.native_pixels().is_none(), "kept after leaving");
    lightbox.navigate_photo(1);

    lightbox.close();
    let closing = Instant::now();
    while !kept().is_empty() {
        assert!(closing.elapsed() < Duration::from_secs(10), "frame not released");
        pump(Duration::from_millis(20));
    }
    lightbox.open(photos, 2);
    wait_for(&paths[2]);
}

#[test]
#[ignore = "benchmark: needs a GTK display and PIC_BENCH_LIGHTBOX_* files"]
fn bench_lightbox_large_images() {
    gtk::init().unwrap();
    let scenario = bench_env("PIC_BENCH_LIGHTBOX_SCENARIO");
    let png = || bench_photo(&bench_env("PIC_BENCH_LIGHTBOX_PNG"), 1);
    let jpeg = || bench_photo(&bench_env("PIC_BENCH_LIGHTBOX_JPEG"), 2);
    let raw = || bench_photo(&bench_env("PIC_BENCH_LIGHTBOX_RAW"), 3);

    let lightbox = Lightbox::new();
    let window = gtk::Window::builder()
        .default_width(1600)
        .default_height(900)
        .child(&lightbox.root)
        .build();
    window.present();
    pump(Duration::from_millis(500));
    let painted = paint_watch(&window);
    reset_peak();
    println!(
        "BENCH scenario={scenario} step=baseline rss_mb={}",
        proc_mb("VmRSS:")
    );

    let native =
        |width: i64| move |texture: &gtk::gdk::Texture| i64::from(texture.width()) == width;
    let fit = |width: i64| move |texture: &gtk::gdk::Texture| i64::from(texture.width()) < width;

    match scenario.as_str() {
        "cold_fit" => {
            let photo = png();
            lightbox.open(vec![photo.clone()], 0);
            let (ms, _) = wait_texture(&lightbox, None, fit(photo.width()));
            report(&scenario, "fit", Some(ms));
        }
        "fit_100" | "fit_100_fit_100" => {
            let photo = png();
            lightbox.open(vec![photo.clone()], 0);
            let (ms, fitted) = wait_texture(&lightbox, None, fit(photo.width()));
            report(&scenario, "fit", Some(ms));
            lightbox.set_one_to_one(true);
            let (ms, full) = wait_texture(&lightbox, Some(&fitted), native(photo.width()));
            report(&scenario, "100", Some(ms));
            if scenario == "fit_100_fit_100" {
                lightbox.set_one_to_one(false);
                let (ms, fitted) = wait_texture(&lightbox, Some(&full), fit(photo.width()));
                report(&scenario, "fit_again", Some(ms));
                lightbox.set_one_to_one(true);
                let (ms, _) = wait_texture(&lightbox, Some(&fitted), native(photo.width()));
                report(&scenario, "100_again", Some(ms));
            }
        }
        "toggle_repeat" => {
            let photo = png();
            lightbox.open(vec![photo.clone()], 0);
            let (_, mut current) = wait_texture(&lightbox, None, fit(photo.width()));
            pump(Duration::from_millis(1200));
            for round in 0..10 {
                for one_to_one in [true, false] {
                    let started = Instant::now();
                    lightbox.set_one_to_one(one_to_one);
                    let (display, texture) = if one_to_one {
                        wait_texture(&lightbox, Some(&current), native(photo.width()))
                    } else {
                        wait_texture(&lightbox, Some(&current), fit(photo.width()))
                    };
                    let present = wait_present(&lightbox, &painted, started, Instant::now());
                    current = texture;
                    println!(
                        "BENCH scenario={scenario} kind=toggle round={round} to={} display_ms={display} present_ms={present}",
                        if one_to_one { "100" } else { "fit" },
                    );
                    pump(Duration::from_millis(150));
                }
            }
            report(&scenario, "toggles", None);
        }
        "png_jpeg_raw" => {
            lightbox.open(vec![png(), jpeg(), raw()], 0);
            let (ms, first) = wait_texture(&lightbox, None, |_| true);
            report(&scenario, "png", Some(ms));
            lightbox.navigate_photo(1);
            let (ms, second) = wait_texture(&lightbox, Some(&first), |_| true);
            report(&scenario, "jpeg", Some(ms));
            lightbox.navigate_photo(1);
            let (ms, _) = wait_texture(&lightbox, Some(&second), |_| true);
            report(&scenario, "raw", Some(ms));
        }
        "png_cached" => {
            lightbox.open(vec![jpeg(), png()], 0);
            let (ms, first) = wait_texture(&lightbox, None, |_| true);
            report(&scenario, "jpeg", Some(ms));
            lightbox.navigate_photo(1);
            let (ms, second) = wait_texture(&lightbox, Some(&first), |_| true);
            report(&scenario, "png", Some(ms));
            lightbox.navigate_photo(-1);
            let (ms, _) = wait_texture(&lightbox, Some(&second), |_| true);
            report(&scenario, "cached_jpeg", Some(ms));
        }
        "rapid" | "sustained" => {
            let list = if scenario == "rapid" {
                "PIC_BENCH_LIGHTBOX_SET"
            } else {
                "PIC_BENCH_LIGHTBOX_SUSTAINED"
            };
            let photos: Vec<PhotoObject> = bench_env(list)
                .split('|')
                .enumerate()
                .map(|(index, path)| bench_photo(path, 10 + index as i64))
                .collect();
            let count = photos.len();
            lightbox.open(photos, 0);
            wait_texture(&lightbox, None, |_| true);
            // Rapid: one sweep forward. Sustained: forward and back twice.
            let sweeps: &[i32] = if scenario == "rapid" {
                &[1]
            } else {
                &[1, -1, 1, -1]
            };
            let started = Instant::now();
            let (mut max_rss, mut max_threads, mut max_dropping) = (0, 0, 0);
            let mut step = 0;
            for (sweep, direction) in sweeps.iter().enumerate() {
                // Step about as fast as a person tapping the arrow key:
                // prefetch starts 250 ms after a photo settles, so it runs
                // concurrently with the next navigation.
                for _ in 1..count {
                    let (display, present) =
                        navigate_step(&lightbox, &painted, *direction, Duration::from_millis(400));
                    let (threads, dropping) = process_threads();
                    max_rss = max_rss.max(proc_mb("VmRSS:"));
                    max_threads = max_threads.max(threads);
                    max_dropping = max_dropping.max(dropping);
                    println!(
                        "BENCH scenario={scenario} kind=nav step={step} display_ms={} present_ms={}",
                        ms_text(display),
                        ms_text(present),
                    );
                    step += 1;
                }
                println!(
                    "BENCH scenario={scenario} kind=sweep sweep={sweep} rss_mb={} peak_mb={}",
                    proc_mb("VmRSS:"),
                    proc_mb("VmHWM:"),
                );
            }
            // The foreground generation returns to 0 once the last photo shows.
            let context = glib::MainContext::default();
            while viewer_foreground_pending() {
                while context.pending() {
                    context.iteration(false);
                }
                assert!(started.elapsed() < Duration::from_secs(300));
                std::thread::sleep(Duration::from_millis(1));
            }
            println!(
                "BENCH scenario={scenario} kind=threads max_threads={max_threads} max_drop_threads={max_dropping} max_rss_mb={max_rss}"
            );
            report(&scenario, "all", Some(started.elapsed().as_millis()));
        }
        "held" => {
            let recipe = std::env::var("PIC_BENCH_LIGHTBOX_RECIPE").unwrap_or_default();
            let ahead = std::env::var("PIC_BENCH_LIGHTBOX_AHEAD").as_deref() != Ok("off");
            let photos: Vec<PhotoObject> = bench_env("PIC_BENCH_LIGHTBOX_HELD")
                .split('|')
                .enumerate()
                .map(|(index, path)| {
                    let photo = bench_photo(path, 10 + index as i64);
                    photo.set_edit_recipe(recipe.clone());
                    photo
                })
                .collect();
            let count = photos.len();
            lightbox.open(photos, 0);
            wait_texture(&lightbox, None, |_| true);
            pump(Duration::from_millis(600));
            let context = glib::MainContext::default();
            let started = Instant::now();
            let mut times = Vec::new();
            for _ in 1..count {
                let before = shown(&lightbox);
                let step = Instant::now();
                lightbox.navigate_photo(1);
                if !ahead {
                    cancel_lightbox_prefetch();
                }
                let mut display = None;
                // The arrow key repeats every 30 ms at best.
                while display.is_none() || step.elapsed() < Duration::from_millis(30) {
                    while context.pending() {
                        context.iteration(false);
                    }
                    if display.is_none() && shown(&lightbox) != before {
                        display = Some(step.elapsed().as_millis());
                    }
                    assert!(
                        step.elapsed() < Duration::from_secs(30),
                        "photo never shown"
                    );
                    std::thread::sleep(Duration::from_millis(1));
                }
                times.extend(display);
            }
            let per_second = times.len() as f64 / started.elapsed().as_secs_f64();
            times.sort_unstable();
            println!(
                "BENCH scenario=held ahead={ahead} steps={} per_second={per_second:.1} median_ms={} max_ms={} rss_mb={} peak_mb={}",
                times.len(),
                times[times.len() / 2],
                times[times.len() - 1],
                proc_mb("VmRSS:"),
                proc_mb("VmHWM:"),
            );
        }
        "close_decoding" => {
            lightbox.open(vec![png()], 0);
            pump(Duration::from_millis(150));
            lightbox.close();
            report(&scenario, "closed", None);
        }
        other => panic!("unknown scenario {other}"),
    }
    lightbox.close();
    report(&scenario, "after_close", None);
    let (threads, dropping) = process_threads();
    println!("BENCH scenario={scenario} kind=threads_after_close threads={threads} drop_threads={dropping}");
    window.close();
}
