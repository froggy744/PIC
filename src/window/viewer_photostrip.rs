//! The viewer's **photostrip**: ties [`Photostrip`] to the [`Lightbox`] and
//! decides when it shows. The strip lies over the bottom of the viewer's
//! surface and the viewer keeps clear of it with a margin, so the photo
//! fits the space above and the gallery underneath is never resized.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::{glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::Connection;

use crate::lightbox::Lightbox;
use crate::photo_object::PhotoObject;
use crate::photostrip::{self, Photostrip};

/// The strip; a click opens that photo in `lightbox`.
pub(super) fn build(
    lightbox: &Rc<Lightbox>,
    connection: &Rc<RefCell<Connection>>,
) -> Rc<Photostrip> {
    let viewer = Rc::downgrade(lightbox);
    let connection = connection.clone();
    Photostrip::new(
        move |position| {
            if let Some(viewer) = viewer.upgrade() {
                viewer.go_to(position);
                viewer.root.grab_focus();
            }
        },
        move |widget, x, y| show_menu(widget, x, y, &connection),
    )
}

/// Keep `strip` on the viewer's photos. The returned call brings it up to
/// date; the viewer's photo changed handler makes it.
pub(super) fn follow(lightbox: &Rc<Lightbox>, strip: &Rc<Photostrip>) -> Rc<dyn Fn()> {
    let update: Rc<dyn Fn()> = {
        let (viewer, strip) = (Rc::downgrade(lightbox), strip.clone());
        Rc::new(move || {
            if let Some(viewer) = viewer.upgrade() {
                strip.show(viewer.photos(), viewer.position());
            }
        })
    };
    let changed = update.clone();
    lightbox.set_photos_changed_handler(move || changed());
    update
}

/// The returned call follows a new sort or filter: once the gallery has
/// finished its refresh (`refreshing` says no), the open viewer browses the
/// gallery's photos in their new order. Other refreshes do not go through
/// here: a photo opened from a search keeps its results when the search is
/// cleared behind it.
pub(super) fn follow_gallery(
    lightbox: &Rc<Lightbox>,
    open: impl Fn() -> bool + 'static,
    photos: impl Fn() -> Vec<PhotoObject> + 'static,
    refreshing: impl Fn() -> bool + 'static,
) -> Rc<dyn Fn()> {
    let viewer = Rc::downgrade(lightbox);
    let waiting = Rc::new(Cell::new(false));
    let (open, photos, refreshing) = (Rc::new(open), Rc::new(photos), Rc::new(refreshing));
    Rc::new(move || {
        if !open() || waiting.replace(true) {
            return;
        }
        let (viewer, waiting) = (viewer.clone(), waiting.clone());
        let (open, photos, refreshing) = (open.clone(), photos.clone(), refreshing.clone());
        glib::timeout_add_local(Duration::from_millis(25), move || {
            let viewer = viewer.upgrade().filter(|_| open());
            if viewer.is_some() && refreshing() {
                return glib::ControlFlow::Continue;
            }
            waiting.set(false);
            if let Some(viewer) = viewer {
                viewer.replace_photos(photos());
            }
            glib::ControlFlow::Break
        });
    })
}

/// Show the strip with the viewer while it is turned on, except in full
/// screen and Immersive Mode. The returned call applies a change of
/// `immersive`.
pub(super) fn present(
    window: &adw::ApplicationWindow,
    lightbox: &Rc<Lightbox>,
    strip: &Rc<Photostrip>,
    properties_panel: &gtk::Box,
    immersive: &Rc<Cell<bool>>,
) -> Rc<dyn Fn()> {
    let sync: Rc<dyn Fn()> = {
        let window = window.downgrade();
        let viewer = lightbox.root.downgrade();
        let strip = strip.root.downgrade();
        let panel = properties_panel.downgrade();
        let immersive = immersive.clone();
        Rc::new(move || {
            let (Some(window), Some(viewer), Some(strip), Some(panel)) = (
                window.upgrade(),
                viewer.upgrade(),
                strip.upgrade(),
                panel.upgrade(),
            ) else {
                return;
            };
            let wanted = photostrip::enabled() && !window.is_fullscreen() && !immersive.get();
            // Also while the viewer is closed, so it opens at its final size.
            let room = if wanted { photostrip::HEIGHT } else { 0 };
            viewer.set_margin_bottom(room);
            panel.set_margin_bottom(room);
            strip.set_visible(wanted && viewer.is_visible());
        })
    };
    sync();
    {
        let sync = sync.clone();
        lightbox.root.connect_visible_notify(move |_| sync());
    }
    {
        let sync = sync.clone();
        window.connect_fullscreened_notify(move |_| sync());
    }
    {
        let sync = sync.clone();
        photostrip::set_changed_handler(move || sync());
    }
    // The strip fades with the viewer, and like it takes no clicks while
    // the viewer hands off to the editor.
    for property in ["opacity", "can-target"] {
        lightbox
            .root
            .bind_property(property, &strip.root, property)
            .sync_create()
            .build();
    }
    sync
}

fn show_menu(widget: &gtk::Widget, x: f64, y: f64, connection: &Rc<RefCell<Connection>>) {
    let popover = gtk::Popover::new();
    popover.set_parent(widget);
    popover.set_position(gtk::PositionType::Top);
    popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    let hide = gtk::Button::with_label("Hide Photostrip");
    hide.add_css_class("flat");
    hide.set_tooltip_text(Some("Shift+T"));
    hide.connect_clicked({
        let (popover, connection) = (popover.downgrade(), connection.clone());
        move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            photostrip::toggle(&connection.borrow());
        }
    });
    popover.set_child(Some(&hide));
    popover.connect_closed(|popover| {
        // After the signal: unparenting inside it drops the emitter.
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Photo;
    use gtk::gdk;
    use std::time::Instant;

    fn spin(until: impl Fn() -> bool, limit: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < limit {
            while glib::MainContext::default().pending() {
                glib::MainContext::default().iteration(false);
            }
            if until() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn settle() {
        spin(|| false, Duration::from_millis(500));
    }

    fn find<T: IsA<gtk::Widget>>(root: &gtk::Widget) -> Option<T> {
        if let Some(found) = root.downcast_ref::<T>() {
            return Some(found.clone());
        }
        let mut child = root.first_child();
        while let Some(widget) = child {
            if let Some(found) = find(&widget) {
                return Some(found);
            }
            child = widget.next_sibling();
        }
        None
    }

    /// The first of `widget`'s own controllers of this type that matches.
    fn controller<T: IsA<gtk::EventController> + IsA<glib::Object>>(
        widget: &impl IsA<gtk::Widget>,
        matches: impl Fn(&T) -> bool,
    ) -> T {
        let controllers = widget.observe_controllers();
        (0..controllers.n_items())
            .filter_map(|index| controllers.item(index)?.downcast::<T>().ok())
            .find(matches)
            .expect("the controller is installed")
    }

    fn screenshot(window: &adw::ApplicationWindow, name: &str) -> gdk::Texture {
        let paintable = gtk::WidgetPaintable::new(Some(window));
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(
            &snapshot,
            f64::from(window.width()),
            f64::from(window.height()),
        );
        let node = snapshot.to_node().expect("the window draws something");
        let texture = window.renderer().unwrap().render_texture(
            &node,
            Some(&gtk::graphene::Rect::new(
                0.0,
                0.0,
                window.width() as f32,
                window.height() as f32,
            )),
        );
        if let Some(dir) = std::env::var_os("PIC_TEST_ARTIFACTS") {
            texture
                .save_to_png(std::path::Path::new(&dir).join(format!("{name}.png")))
                .unwrap();
        }
        texture
    }

    fn pixel(texture: &gdk::Texture, x: usize, y: usize) -> [u8; 3] {
        let stride = texture.width() as usize * 4;
        let mut pixels = vec![0; stride * texture.height() as usize];
        texture.download(&mut pixels, stride);
        let at = y * stride + x * 4;
        [pixels[at + 2], pixels[at + 1], pixels[at]]
    }

    /// Run with a private HOME and XDG directories: it writes thumbnails.
    #[test]
    #[ignore = "requires a GTK display; run individually"]
    fn the_strip_follows_the_viewer_and_leaves_room_for_the_photo() {
        adw::init().unwrap();
        let display = gdk::Display::default().unwrap();
        crate::css::install_foundation(&display);
        crate::register_bundled_icons();
        gtk::IconTheme::for_display(&display).add_resource_path("/picrs/icons");
        let directory = std::env::temp_dir().join(format!("pic-photostrip-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let photos: Vec<PhotoObject> = (0..60u8)
            .map(|index| {
                let (width, height) = if index % 3 == 1 {
                    (400, 600)
                } else {
                    (600, 400)
                };
                let path = directory.join(format!("{index}.jpg"));
                image::RgbImage::from_pixel(width, height, image::Rgb([200, index * 4, 60]))
                    .save(&path)
                    .unwrap();
                PhotoObject::from_photo(&Photo {
                    id: i64::from(index) + 1,
                    path: path.to_string_lossy().into_owned(),
                    width: Some(i64::from(width)),
                    height: Some(i64::from(height)),
                    mtime: Some(1),
                    size_bytes: Some(1),
                    rating: i32::from(index % 6),
                    favorite: index % 4 == 0,
                    edit_recipe: if index % 5 == 2 {
                        let mut recipe = crate::edit::EditRecipe::default();
                        recipe.straighten = 2.0;
                        recipe.encode()
                    } else {
                        String::new()
                    },
                    ..Photo::default()
                })
            })
            .collect();

        let connection = crate::db::open(&directory.join("library.db")).unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let lightbox = Rc::new(Lightbox::new());
        let strip = build(&lightbox, &connection);
        let update = follow(&lightbox, &strip);
        lightbox.set_photo_changed_handler(move |_| update());
        let surface = gtk::Overlay::new();
        let gallery = gtk::Box::new(gtk::Orientation::Vertical, 0);
        gallery.set_vexpand(true);
        surface.set_child(Some(&gallery));
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        panel.set_visible(false);
        surface.add_overlay(&lightbox.root);
        surface.add_overlay(&strip.root);
        let window = adw::ApplicationWindow::builder()
            .default_width(1000)
            .default_height(700)
            .content(&surface)
            .build();
        let immersive = Rc::new(Cell::new(false));
        let sync = present(&window, &lightbox, &strip, &panel, &immersive);
        window.present();
        settle();
        assert!(!strip.root.is_visible(), "no strip over the gallery");
        let gallery_height = gallery.height();

        lightbox.open(photos.clone(), 30);
        settle();
        let scroller: gtk::ScrolledWindow = find(strip.root.upcast_ref()).unwrap();
        let adjustment = scroller.hadjustment();
        let track: crate::photostrip::Track = find(strip.root.upcast_ref()).unwrap();
        let bounds = strip.root.compute_bounds(&surface).unwrap();
        let viewer = lightbox.root.compute_bounds(&surface).unwrap();
        assert_eq!(bounds.height(), photostrip::HEIGHT as f32);
        assert_eq!(track.height(), 80);
        assert_eq!(bounds.width(), surface.width() as f32, "the full width");
        assert!(
            viewer.y() + viewer.height() <= bounds.y(),
            "the strip never covers the photo"
        );
        assert_eq!(
            gallery.height(),
            gallery_height,
            "the gallery keeps its size"
        );
        // 20 groups of 96 + 43 + 96 px: photo 30 starts the 11th.
        let start = 8.0 + 10.0 * (96.0 + 43.0 + 96.0 + 18.0);
        let half = adjustment.page_size() / 2.0;
        assert!((adjustment.value() - (start + 48.0 - half)).abs() < 1.0);

        // Thumbnails are generated, then drawn.
        let loaded = spin(
            || track.ready_on_screen() == track.on_screen(),
            Duration::from_secs(15),
        );
        assert!(loaded, "every thumbnail on screen loads");
        assert!(track.thumbnail_count() < 30, "only those near the screen");
        let theme = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().unwrap(),
            &theme,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
        for id in ["PIC-Dark", "gallery-white"] {
            theme.load_from_path(format!("themes/{id}/theme.css"));
            settle();
            assert_eq!(track.height(), 80, "{id}");
            // Photo 30, in the middle: its own colour is on screen,
            // and the accent outline runs above it.
            let shot = screenshot(&window, &format!("strip-{id}"));
            let at = track.compute_bounds(&window).unwrap();
            let x = (f64::from(at.x()) + start) as usize;
            let y = at.y() as usize + 8;
            let photo = pixel(&shot, x + 48, y + 32);
            for (channel, expected) in photo.into_iter().zip([200, 120, 60]) {
                assert!(channel.abs_diff(expected) < 8, "{id}: {photo:?}");
            }
            let accent = track.color();
            let accent = [accent.red(), accent.green(), accent.blue()]
                .map(|channel| (channel * 255.0).round() as u8);
            // The capture is scaled a little: look around the top edge.
            let above: Vec<_> = (y - 10..y + 4).map(|y| pixel(&shot, x + 48, y)).collect();
            assert!(above.contains(&accent), "{id}: no {accent:?} in {above:?}");
        }

        // The wheel scrolls the strip and leaves the photo alone.
        let before = adjustment.value();
        let wheel: gtk::EventControllerScroll =
            controller(&strip.root, |wheel: &gtk::EventControllerScroll| {
                wheel.propagation_phase() == gtk::PropagationPhase::Capture
                    && wheel.flags() == gtk::EventControllerScrollFlags::BOTH_AXES
            });
        assert!(wheel.emit_by_name::<bool>("scroll", &[&0.0f64, &1.0f64]));
        assert!(adjustment.value() > before);
        assert_eq!(lightbox.position(), 30);
        // So does a new rating, which does not move the strip either.
        adjustment.set_value(0.0);
        settle();
        assert_eq!(lightbox.position(), 30);
        photos[2].set_rating(5);
        lightbox.photos_updated();
        settle();
        assert_eq!(adjustment.value(), 0.0, "a new rating does not scroll");

        // A step and a click both move the strip with the photo.
        lightbox.navigate_photo(1);
        settle();
        assert_eq!(lightbox.position(), 31);
        assert!((adjustment.value() - (start + 102.0 + 21.5 - half)).abs() < 1.0);
        let click: gtk::GestureClick = controller(&track, |_| true);
        let last = adjustment.upper() - 20.0;
        click.emit_by_name::<()>("released", &[&1i32, &last, &40.0f64]);
        settle();
        assert_eq!(lightbox.position(), 59, "a click opens its photo");
        assert_eq!(
            adjustment.value(),
            adjustment.upper() - adjustment.page_size()
        );
        screenshot(&window, "strip-last");
        lightbox.go_to(0);
        settle();
        assert_eq!(adjustment.value(), 0.0);

        // The current photo is deleted: the next one takes its place.
        lightbox.remove_photo(1);
        settle();
        assert_eq!(lightbox.current_photo().unwrap().id(), 2);
        assert_eq!(track.photo_count(), 59);
        // Then one that is not on screen in the viewer.
        lightbox.remove_photo(40);
        assert_eq!(track.photo_count(), 58);

        // Immersive Mode, the switch and closing hide it and give the room
        // back to the photo.
        immersive.set(true);
        sync();
        assert!(!strip.root.is_visible());
        assert_eq!(lightbox.root.margin_bottom(), 0);
        immersive.set(false);
        sync();
        assert!(strip.root.is_visible());
        window.fullscreen();
        if spin(|| window.is_fullscreen(), Duration::from_secs(2)) {
            assert!(!strip.root.is_visible(), "hidden in full screen");
            window.unfullscreen();
            assert!(spin(|| !window.is_fullscreen(), Duration::from_secs(2)));
            assert!(strip.root.is_visible());
            println!("full screen checked");
        } else {
            println!("full screen NOT checked: no window manager");
        }
        photostrip::toggle(&connection.borrow());
        assert!(!strip.root.is_visible());
        assert!(!photostrip::saved(&connection.borrow()), "remembered");
        photostrip::toggle(&connection.borrow());
        assert!(strip.root.is_visible());

        // A new sort: the open photo stays, the strip has the new order, but
        // only once the gallery has finished.
        let ids = |lightbox: &Lightbox| -> Vec<i64> {
            lightbox.photos().iter().map(PhotoObject::id).collect()
        };
        lightbox.go_to(20);
        settle();
        let shown = lightbox.current_photo().unwrap();
        let listed = Rc::new(RefCell::new(
            photos.iter().rev().cloned().collect::<Vec<_>>(),
        ));
        let refreshing = Rc::new(Cell::new(true));
        let follow = follow_gallery(
            &lightbox,
            {
                let strip = strip.root.clone();
                move || strip.is_visible()
            },
            {
                let listed = listed.clone();
                move || listed.borrow().clone()
            },
            {
                let refreshing = refreshing.clone();
                move || refreshing.get()
            },
        );
        let old = ids(&lightbox);
        follow();
        settle();
        assert_eq!(ids(&lightbox), old, "the gallery is still refreshing");
        refreshing.set(false);
        settle();
        assert_eq!(ids(&lightbox), (1..=60).rev().collect::<Vec<i64>>());
        assert_eq!(lightbox.current_photo().unwrap(), shown);
        assert_eq!(lightbox.position() as i64, 60 - shown.id());
        assert_eq!(track.photo_count(), 60);
        // A filter without the open photo: the next one after it.
        listed.borrow_mut().retain(|photo| photo.id() < shown.id());
        follow();
        settle();
        assert_eq!(lightbox.current_photo().unwrap().id(), shown.id() - 1);
        assert_eq!(track.photo_count() as i64, shown.id() - 1);

        // The scrollbar: in the padding under the thumbnails, on the strip's
        // own position, gone when every photo fits.
        // Not the scroller's own, which stays hidden.
        let content: gtk::Overlay = find(strip.root.upcast_ref()).unwrap();
        let bar: gtk::Scrollbar = content.last_child().and_downcast().unwrap();
        let at = bar.compute_bounds(&content).unwrap();
        assert_eq!((at.y(), at.height()), (72.0, 8.0));
        assert_eq!(bar.adjustment(), adjustment);
        assert_eq!(bar.opacity(), 1.0);
        // And a filter that leaves nothing closes the viewer.
        listed.borrow_mut().clear();
        follow();
        settle();
        assert!(!strip.root.is_visible());

        // Reopened on one photo, in a narrow window.
        window.set_default_size(420, 500);
        lightbox.open(vec![photos[1].clone()], 0);
        settle();
        assert_eq!(track.photo_count(), 1);
        assert_eq!(adjustment.value(), 0.0);
        let row = track.compute_bounds(&strip.root).unwrap();
        let middle = row.x() + row.width() / 2.0;
        assert!((middle - strip.root.width() as f32 / 2.0).abs() <= 1.0);
        assert!(row.width() < 100.0, "a short row is centred");
        assert_eq!(bar.opacity(), 0.0);
        assert!(!bar.can_target());
        screenshot(&window, "strip-single");
        lightbox.close();
        window.close();
        let _ = std::fs::remove_dir_all(&directory);
    }
}
