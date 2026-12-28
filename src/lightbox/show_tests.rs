//! Showing a photo: stepping, refreshing and resizing while it loads.

use super::zoom_tests::{spin_until, write_photo};
use super::*;

/// The viewer in half of a window; `set_margin_end(0)` gives it the rest.
fn viewer_in_half_a_window(directory: &std::path::Path) -> (Lightbox, gtk::Window) {
    std::fs::create_dir_all(directory).unwrap();
    let lightbox = Lightbox::new();
    lightbox.root.set_margin_end(480);
    let window = gtk::Window::builder()
        .default_width(960)
        .default_height(720)
        .child(&lightbox.root)
        .build();
    window.present();
    let photos = (1..=4)
        .map(|id| write_photo(directory, id, 1600, 1200))
        .collect();
    lightbox.open(photos, 0);
    spin_until("the first photo", || {
        picture_intrinsic_dimensions(&lightbox.pane.picture).0 > 1
    });
    (lightbox, window)
}

fn scroll_down(lightbox: &Lightbox) {
    let controllers = lightbox.root.observe_controllers();
    let wheel = (0..controllers.n_items())
        .filter_map(|at| controllers.item(at))
        .find_map(|item| item.downcast::<gtk::EventControllerScroll>().ok())
        .expect("the viewer listens to the wheel");
    let _: bool = wheel.emit_by_name("scroll", &[&0.0_f64, &1.0_f64]);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn a_larger_window_gets_sharper_pixels() {
    gtk::init().unwrap();
    let directory = std::env::temp_dir().join(format!("pic-viewer-grow-{}", std::process::id()));
    let (lightbox, window) = viewer_in_half_a_window(&directory);
    let pixels = || picture_intrinsic_dimensions(&lightbox.pane.picture).0;
    let small = pixels();
    lightbox.root.set_margin_end(0);
    spin_until("pixels for the larger window", || pixels() > small);
    assert_eq!(lightbox.current_manual_zoom_scale(), 0.0, "still at Fit");
    window.close();
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn a_refresh_while_loading_does_not_end_the_stepping() {
    gtk::init().unwrap();
    let directory = std::env::temp_dir().join(format!("pic-viewer-step-{}", std::process::id()));
    let (lightbox, window) = viewer_in_half_a_window(&directory);

    // An edit or a rating lands while the wheel still has a step to go.
    scroll_down(&lightbox);
    scroll_down(&lightbox);
    assert_eq!(
        lightbox.position(),
        1,
        "the second step waits for the photo"
    );
    lightbox.refresh_current();
    spin_until("the waiting step", || lightbox.position() == 2);

    lightbox.navigate_photo(1);
    lightbox.refresh_current();
    spin_until("the arrow keys to work again", || {
        lightbox.navigate_photo(-1);
        lightbox.position() < 3
    });
    window.close();
    std::fs::remove_dir_all(directory).unwrap();
}

/// Fit shows an edited RAW from its camera JPEG. Developing one takes
/// seconds, and the wheel waits for the photo.
#[test]
#[ignore = "requires a GTK display and PIC_RAW_FIXTURES; run individually"]
fn the_wheel_does_not_wait_for_an_edited_raw() {
    gtk::init().unwrap();
    let directory = std::env::temp_dir().join(format!("pic-viewer-raw-{}", std::process::id()));
    let (lightbox, window) = viewer_in_half_a_window(&directory);
    let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
    let edit = crate::edit::EditRecipe {
        exposure: 0.5,
        ..Default::default()
    };
    let raw: PhotoObject = glib::Object::builder()
        .property("id", 9_i64)
        .property("path", fixtures.join("Nikon_D850.NEF").to_str().unwrap())
        .property("width", 8256_i64)
        .property("height", 5504_i64)
        .property("mtime", 1_i64)
        .property("edit-recipe", edit.encode())
        .property("original-available", true)
        .build();
    let mut photos = lightbox.pane.photos.borrow().clone();
    photos.insert(1, raw);
    lightbox.open(photos, 0);
    spin_until("the first photo again", || !lightbox.pane.loading.get());

    let started = Instant::now();
    scroll_down(&lightbox);
    assert_eq!(lightbox.position(), 1);
    scroll_down(&lightbox);
    spin_until("the step past the RAW", || lightbox.position() == 2);
    let waited = started.elapsed();
    assert!(waited < Duration::from_secs(1), "waited {waited:?}");
    window.close();
    std::fs::remove_dir_all(directory).unwrap();
}

/// Until the small develop is stored, an edited RAW shows without its RAW
/// sliders. Its colours then come without the user doing anything.
#[test]
#[ignore = "requires a GTK display, PIC_RAW_FIXTURES and an empty XDG_CACHE_HOME; run individually"]
fn an_edited_raw_gets_its_colours_by_itself() {
    gtk::init().unwrap();
    let directory = std::env::temp_dir().join(format!("pic-raw-colours-{}", std::process::id()));
    let (lightbox, window) = viewer_in_half_a_window(&directory);
    let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
    let edit = crate::edit::EditRecipe {
        exposure: -2.0,
        ..Default::default()
    };
    let raw: PhotoObject = glib::Object::builder()
        .property("id", 9_i64)
        .property("path", fixtures.join("Nikon_D850.NEF").to_str().unwrap())
        .property("width", 8256_i64)
        .property("height", 5504_i64)
        .property("mtime", 1_i64)
        .property("edit-recipe", edit.encode())
        .property("original-available", true)
        .build();
    let brightness = || {
        let paintable = lightbox.pane.picture.paintable().unwrap();
        let texture = paintable.downcast::<gtk::gdk::Texture>().unwrap();
        let stride = texture.width() as usize * 4;
        let mut pixels = vec![0; stride * texture.height() as usize];
        texture.download(&mut pixels, stride);
        pixels.iter().map(|value| u64::from(*value)).sum::<u64>() / pixels.len() as u64
    };
    lightbox.open(vec![raw], 0);
    spin_until("the camera JPEG", || {
        lightbox.pane.picture.paintable().is_some() && !lightbox.pane.loading.get()
    });
    let before = brightness();
    for _ in 0..4 {
        if brightness() + 10 < before {
            break;
        }
        let seen = lightbox.pane.load_generation.get();
        let waiting = Instant::now();
        while lightbox.pane.load_generation.get() == seen
            && waiting.elapsed() < Duration::from_secs(4)
        {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
        spin_until("the photo again", || !lightbox.pane.loading.get());
    }
    let after = brightness();
    assert!(after + 10 < before, "from {before} to {after}");
    window.close();
    std::fs::remove_dir_all(directory).unwrap();
}
