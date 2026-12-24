//! The opening animation when something else happens before it ends.

use super::zoom_tests::{spin_until, write_photo};
use super::*;

#[test]
#[ignore = "requires a GTK display; run individually"]
fn stepping_during_the_opening_animation_shows_the_photo() {
    gtk::init().unwrap();
    let directory = std::env::temp_dir().join(format!("pic-viewer-open-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let photos = (1..=2)
        .map(|id| write_photo(&directory, id, 1600, 1200))
        .collect();
    let lightbox = Lightbox::new();
    let tile = gtk::Picture::new();
    tile.set_paintable(Some(&gtk::gdk::MemoryTexture::new(
        2,
        2,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(vec![200; 16]),
        8,
    )));
    let host = gtk::Overlay::new();
    host.set_child(Some(&tile));
    host.add_overlay(&lightbox.root);
    let window = gtk::Window::builder()
        .default_width(640)
        .default_height(480)
        .child(&host)
        .build();
    window.settings().set_gtk_enable_animations(true);
    window.present();
    spin_until("the tile", || tile.width() > 1);

    let photos: Vec<PhotoObject> = photos;
    let source = || Some((tile.clone().upcast(), tile.paintable().unwrap()));
    lightbox.open_from_source(photos.clone(), 0, source());
    let animating = || {
        std::iter::successors(lightbox.root.first_child(), |child| child.next_sibling())
            .any(|child| child.widget_name() == "lightbox-open-transition")
    };
    spin_until("the animation", animating);
    lightbox.go_to(1);
    spin_until("the end of the animation", || !animating());
    assert_eq!(lightbox.pane.picture.opacity(), 1.0, "the photo is visible");
    assert_eq!(lightbox.backdrop.opacity(), 1.0, "and so is its backdrop");
    lightbox.close();

    // Before the first frame, so before there is an animation.
    lightbox.open_from_source(photos, 0, source());
    lightbox.go_to(1);
    assert_eq!(lightbox.pane.picture.opacity(), 1.0);
    spin_until("the photo laid out for the window", || {
        lightbox.pane.picture.width_request() > 300
    });
    window.close();
    std::fs::remove_dir_all(directory).unwrap();
}
