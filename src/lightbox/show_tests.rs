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
