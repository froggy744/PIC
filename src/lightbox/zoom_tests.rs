//! The viewer's zoom through its own inputs: keys, slider, 1:1 and stepping.

use super::*;

pub(super) fn spin_until(label: &str, condition: impl Fn() -> bool) {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() && Instant::now() < deadline {
        while context.pending() {
            context.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(condition(), "timed out waiting for {label}");
}

pub(super) fn write_photo(directory: &std::path::Path, id: i64, width: u32, height: u32) -> PhotoObject {
    let path = directory.join(format!("{id}.png"));
    image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x % 255) as u8, (y % 255) as u8, id as u8])
    })
    .save(&path)
    .unwrap();
    glib::Object::builder()
        .property("id", id)
        .property("path", path.to_str().unwrap())
        .property("width", i64::from(width))
        .property("height", i64::from(height))
        .property("mtime", 1_i64)
        .property("original-available", true)
        .build()
}

fn press(lightbox: &Lightbox, key: gtk::gdk::Key, held: gtk::gdk::ModifierType) {
    let controllers = lightbox.root.observe_controllers();
    let keys = (0..controllers.n_items())
        .filter_map(|at| controllers.item(at))
        .find_map(|item| item.downcast::<gtk::EventControllerKey>().ok())
        .expect("the viewer has a key controller");
    use glib::translate::IntoGlib;
    let _: bool = keys.emit_by_name("key-pressed", &[&key.into_glib(), &0_u32, &held]);
}

#[test]
#[ignore = "requires a GTK display; run individually"]
fn zoom_keys_follow_the_rules_of_the_wheel_and_slider() {
    use gtk::gdk::{Key, ModifierType};
    gtk::init().unwrap();
    let directory = std::env::temp_dir().join(format!("pic-viewer-zoom-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let photos = vec![
        write_photo(&directory, 1, 1600, 1200),
        write_photo(&directory, 2, 1600, 1200),
    ];
    let lightbox = Lightbox::new();
    let window = gtk::Window::builder()
        .default_width(480)
        .default_height(360)
        .child(&lightbox.root)
        .build();
    let slider = Rc::new(Cell::new(f64::NAN));
    let button = Rc::new(Cell::new(false));
    lightbox.set_zoom_sync_handler({
        let slider = slider.clone();
        move |scale| slider.set(scale)
    });
    lightbox.set_one_to_one_sync_handler({
        let button = button.clone();
        move |on| button.set(on)
    });
    window.present();
    lightbox.open(photos, 0);
    let pixels = || picture_intrinsic_dimensions(&lightbox.pane.picture).0;
    spin_until("the photo at Fit", || {
        pixels() > 1 && lightbox.root.width() > 1
    });
    let fit_pixels = pixels();
    let fit_size = lightbox.pane.picture.size_request();

    press(&lightbox, Key::plus, ModifierType::SHIFT_MASK);
    press(&lightbox, Key::plus, ModifierType::SHIFT_MASK);
    let expected = lightbox.current_fit_scale() * 1.15 * 1.15;
    assert!(
        (slider.get() - expected).abs() < 0.001,
        "the slider follows the keys: {} instead of {expected}",
        slider.get()
    );
    spin_until("sharp pixels for the new size", || pixels() > fit_pixels);

    for _ in 0..4 {
        press(&lightbox, Key::minus, ModifierType::SHIFT_MASK);
    }
    assert_eq!(slider.get(), 0.0, "back at Fit");
    assert_eq!(
        lightbox.pane.picture.size_request(),
        fit_size,
        "never smaller than Fit"
    );

    lightbox.set_one_to_one(true);
    assert!(button.get());
    press(&lightbox, Key::_0, ModifierType::CONTROL_MASK);
    assert!(!lightbox.is_one_to_one());
    assert!(!button.get(), "the 1:1 button goes off with it");
    assert_eq!(slider.get(), 0.0);

    lightbox.set_manual_zoom_scale(1.5);
    assert_eq!(slider.get(), 1.5);
    lightbox.go_to(1);
    assert_eq!(slider.get(), 0.0, "the next photo starts at Fit");
    window.close();
    std::fs::remove_dir_all(directory).unwrap();
}
