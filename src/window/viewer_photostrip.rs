//! The viewer's **photostrip**: ties [`Photostrip`] to the [`Lightbox`] and
//! decides when it shows. The strip lies over the bottom of the viewer's
//! surface and the viewer keeps clear of it with a margin, so the photo
//! fits the space above and the gallery underneath is never resized.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::Connection;

use super::compare_widgets::CompareWidgets;
use super::edit_photostrip::EditPhotostrip;
use super::front_surface::{Front, FrontSurface};
use crate::grid::{self, Gallery};
use crate::infobar::InfoBar;
use crate::lightbox::Lightbox;
use crate::photo_object::PhotoObject;
use crate::photostrip::{self, Photostrip};
use crate::toolbar_action;

/// The strip; a click opens that photo in `lightbox`, with Ctrl or Shift it
/// picks photos.
pub(super) fn build(
    lightbox: &Rc<Lightbox>,
    connection: &Rc<RefCell<Connection>>,
    picks: &Rc<Picks>,
) -> Rc<Photostrip> {
    let viewer = Rc::downgrade(lightbox);
    let picks = picks.clone();
    new_strip(connection, move |position, held| {
        let Some(viewer) = viewer.upgrade() else {
            return;
        };
        if !picks.click(position, held) {
            picks.end();
            viewer.go_to(position);
        }
        viewer.root.grab_focus();
    })
}

/// Compare's strip, put in place in `compare`; a click shows that photo.
pub(super) fn build_for_compare(
    compare: &Rc<CompareWidgets>,
    connection: &Rc<RefCell<Connection>>,
) -> Rc<Photostrip> {
    let weak = Rc::downgrade(compare);
    let strip = new_strip(connection, move |position, _| {
        if let Some(compare) = weak.upgrade() {
            compare.show_photo_at(position);
        }
    });
    compare.attach_strip(&strip);
    strip
}

pub(super) fn new_strip(
    connection: &Rc<RefCell<Connection>>,
    click: impl Fn(usize, gdk::ModifierType) + 'static,
) -> Rc<Photostrip> {
    let (for_menu, for_size) = (connection.clone(), connection.clone());
    Photostrip::new(
        click,
        move |widget, x, y| show_menu(widget, x, y, &for_menu),
        move || {
            if let Err(error) = photostrip::save_size(&for_size.borrow()) {
                eprintln!("Could not save the photostrip height: {error}");
            }
        },
    )
}

/// Several photos picked in the strip with Ctrl or Shift. They are the
/// gallery's selection, which every command for several photos reads; the
/// InfoBar shows them over the viewer while photos are being picked
/// ([`InfoBar::viewer_picking`]). The open photo is always one of them.
/// Moving to another photo ends it.
pub(super) struct Picks {
    lightbox: Weak<Lightbox>,
    info: Weak<InfoBar>,
    /// Filled by [`Picks::attach`]: the gallery is built after the viewer.
    surfaces: OnceCell<(Weak<Gallery>, Weak<Photostrip>)>,
    /// The photo a Shift+click counts from; `None`: the open photo.
    anchor: Cell<Option<i64>>,
}

impl Picks {
    pub(super) fn new(lightbox: &Rc<Lightbox>, info: &Rc<InfoBar>) -> Rc<Self> {
        Rc::new(Self {
            lightbox: Rc::downgrade(lightbox),
            info: Rc::downgrade(info),
            surfaces: OnceCell::new(),
            anchor: Cell::new(None),
        })
    }

    pub(super) fn attach(&self, gallery: &Rc<Gallery>, strip: &Rc<Photostrip>) {
        let surfaces = (Rc::downgrade(gallery), Rc::downgrade(strip));
        assert!(self.surfaces.set(surfaces).is_ok(), "attached once");
    }

    fn gallery(&self) -> Option<Rc<Gallery>> {
        self.surfaces.get()?.0.upgrade()
    }

    fn picking(&self) -> bool {
        self.info
            .upgrade()
            .is_some_and(|info| info.viewer_picking())
    }

    /// A click with the keys `held`: picks as in the gallery, Ctrl one photo
    /// more or less, Shift a range. False when it is a plain click, or the
    /// photos are not the gallery's (a file opened from outside).
    pub(super) fn click(&self, position: usize, held: gdk::ModifierType) -> bool {
        let control = held.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = held.contains(gdk::ModifierType::SHIFT_MASK);
        let (Some(viewer), Some(info), Some(gallery)) =
            (self.lightbox.upgrade(), self.info.upgrade(), self.gallery())
        else {
            return false;
        };
        let (photos, open) = (viewer.photos(), viewer.position());
        let known = |position: usize| {
            photos
                .get(position)
                .is_some_and(|photo| gallery.contains_photo(photo.id()))
        };
        if !(control || shift)
            || gallery.collage_selection_mode()
            || !known(open)
            || !known(position)
        {
            return false;
        }
        let picked: HashSet<i64> = if info.viewer_picking() {
            gallery.selected_photo_ids(None).into_iter().collect()
        } else {
            HashSet::new()
        };
        let positions: Vec<u32> = (0..photos.len())
            .filter(|index| *index == open || picked.contains(&photos[*index].id()))
            .map(|index| index as u32)
            .collect();
        let anchor = self
            .anchor
            .get()
            .and_then(|id| photos.iter().position(|photo| photo.id() == id))
            .unwrap_or(open);
        let mut wanted: HashSet<usize> = grid::folder_selection_after_click(
            photos.len() as u32,
            &positions,
            Some(anchor as u32),
            position as u32,
            control,
            shift,
        )
        .into_iter()
        .map(|index| index as usize)
        .collect();
        wanted.insert(open);
        if control {
            self.anchor.set(Some(photos[position].id()));
        }
        let ids: Vec<i64> = wanted.iter().map(|index| photos[*index].id()).collect();
        info.start_viewer_picking();
        gallery.set_selected_photo_ids(&ids);
        self.show();
        true
    }

    /// Back to the open photo alone.
    fn end(&self) {
        if let Some(open) = self.lightbox.upgrade().and_then(|it| it.current_photo()) {
            self.end_on(open.id());
        }
    }

    fn end_on(&self, id: i64) {
        self.anchor.set(None);
        if let (true, Some(gallery)) = (self.picking(), self.gallery()) {
            gallery.set_selected_photo_ids(&[id]);
        }
    }

    /// The viewer shows `photo`; the InfoBar still has the one before it.
    pub(super) fn photo_changed(&self, photo: &PhotoObject) {
        let before = self.info.upgrade().and_then(|info| info.shown_photo());
        if before.is_none_or(|before| before.id() != photo.id()) {
            self.end_on(photo.id());
        }
    }

    /// Mark the picked photos in the strip. Called for every change of the
    /// gallery's selection.
    pub(super) fn show(&self) {
        let Some((gallery, strip)) = self.surfaces.get() else {
            return;
        };
        let (Some(gallery), Some(strip)) = (gallery.upgrade(), strip.upgrade()) else {
            return;
        };
        let ids: HashSet<i64> = if self.picking() {
            gallery.selected_photo_ids(None).into_iter().collect()
        } else {
            HashSet::new()
        };
        // The open photo alone is not a selection.
        strip.show_picked(if ids.len() >= 2 { ids } else { HashSet::new() });
    }

    /// Photos are being picked and `id` is the open one.
    pub(super) fn is_open_photo(&self, id: i64) -> bool {
        self.picking()
            && self
                .lightbox
                .upgrade()
                .and_then(|viewer| viewer.current_photo())
                .is_some_and(|open| open.id() == id)
    }
}

/// Keep `strip` on the viewer's photos. The returned call brings it up to
/// date; the viewer's photo changed handler makes it.
/// A change of the photos also reaches the editor's strip.
pub(super) fn follow(
    lightbox: &Rc<Lightbox>,
    strip: &Rc<Photostrip>,
    edit_strip: Option<&Rc<EditPhotostrip>>,
) -> Rc<dyn Fn()> {
    let update: Rc<dyn Fn()> = {
        let (viewer, strip) = (Rc::downgrade(lightbox), strip.clone());
        Rc::new(move || {
            if let Some(viewer) = viewer.upgrade() {
                strip.show(viewer.photos(), viewer.position());
            }
        })
    };
    let changed = update.clone();
    let edit_strip = edit_strip.cloned();
    lightbox.set_photos_changed_handler(move || {
        changed();
        if let Some(strip) = &edit_strip {
            strip.refresh();
        }
    });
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

/// The InfoBar's Photostrip button: the shared switch, where there is a
/// strip to show.
pub(super) struct StripButton {
    button: gtk::ToggleButton,
    front: Weak<FrontSurface>,
    edit_strip: Weak<EditPhotostrip>,
}

impl StripButton {
    pub(super) fn new(
        info: &InfoBar,
        front: &Rc<FrontSurface>,
        edit_strip: &Rc<EditPhotostrip>,
        connection: &Rc<RefCell<Connection>>,
    ) -> Self {
        let button = toolbar_action::toggle(
            toolbar_action::icons::PHOTOSTRIP,
            "Photostrip",
            "Photostrip (Shift+T)",
        );
        info.append_bar_action(button.upcast_ref(), "Photostrip");
        let connection = connection.clone();
        button.connect_clicked(move |button| {
            if button.is_active() != photostrip::enabled() {
                photostrip::toggle(&connection.borrow());
            }
        });
        Self {
            button,
            front: Rc::downgrade(front),
            edit_strip: Rc::downgrade(edit_strip),
        }
    }

    /// `room`: not in full screen or Immersive Mode, which have no strip.
    fn sync(&self, room: bool) {
        let front = self.front.upgrade().map(|front| front.current());
        let editing = front == Some(Front::Editor);
        self.button
            .set_visible(editing || matches!(front, Some(Front::Lightbox | Front::Compare)));
        let has_list = || self.edit_strip.upgrade().is_some_and(|it| it.has_list());
        self.button.set_sensitive(room && (!editing || has_list()));
        self.button.set_active(photostrip::enabled());
    }
}

/// Show the strip with the viewer, Compare's with Compare and the editor's
/// with the editor, while it is turned on, except in full screen and Immersive Mode. The returned call applies a change of
/// `immersive`.
pub(super) fn present(
    window: &adw::ApplicationWindow,
    lightbox: &Rc<Lightbox>,
    strip: &Rc<Photostrip>,
    compare_strip: Option<&Rc<Photostrip>>,
    edit_strip: Option<&Rc<EditPhotostrip>>,
    properties_panel: &gtk::Box,
    immersive: &Rc<Cell<bool>>,
    button: Option<StripButton>,
) -> Rc<dyn Fn()> {
    // The viewer and its Properties panel keep clear of the strip, also while
    // it slides.
    let wanted = Rc::new(Cell::new(false));
    let make_room: Rc<dyn Fn()> = {
        let viewer = lightbox.root.downgrade();
        let panel = properties_panel.downgrade();
        let strip = Rc::downgrade(strip);
        let wanted = wanted.clone();
        Rc::new(move || {
            let (Some(viewer), Some(panel), Some(strip)) =
                (viewer.upgrade(), panel.upgrade(), strip.upgrade())
            else {
                return;
            };
            // Also while the viewer is closed, so it opens at its final size.
            let full = if wanted.get() {
                photostrip::height()
            } else {
                0
            };
            let room = strip.sliding_height().unwrap_or(full);
            viewer.set_margin_bottom(room);
            panel.set_margin_bottom(room);
        })
    };
    strip.set_slid_handler({
        let make_room = make_room.clone();
        move || make_room()
    });
    let was_enabled = Cell::new(photostrip::enabled());
    let sync: Rc<dyn Fn()> = {
        let window = window.downgrade();
        let viewer = lightbox.root.downgrade();
        let strip = Rc::downgrade(strip);
        let compare_strip = compare_strip.map(Rc::downgrade);
        let edit_strip = edit_strip.map(Rc::downgrade);
        let immersive = immersive.clone();
        Rc::new(move || {
            let (Some(window), Some(viewer), Some(strip)) =
                (window.upgrade(), viewer.upgrade(), strip.upgrade())
            else {
                return;
            };
            let on = photostrip::enabled() && !window.is_fullscreen() && !immersive.get();
            wanted.set(on);
            // Only the switch slides the strip: opening a photo, full screen
            // and Immersive Mode change the whole view at once.
            let animated = was_enabled.replace(photostrip::enabled()) != photostrip::enabled();
            strip.fit_height();
            strip.reveal(on && viewer.is_visible(), animated);
            make_room();
            // In Compare's own layout, which makes the room.
            if let Some(strip) = compare_strip.as_ref().and_then(Weak::upgrade) {
                strip.fit_height();
                strip.reveal(on, animated);
            }
            if let Some(strip) = edit_strip.as_ref().and_then(Weak::upgrade) {
                strip.sync(on, animated);
            }
            if let Some(button) = &button {
                button.sync(!window.is_fullscreen() && !immersive.get());
            }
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

    fn find_class(root: &gtk::Widget, class: &str) -> Option<gtk::Widget> {
        if root.has_css_class(class) {
            return Some(root.clone());
        }
        let mut child = root.first_child();
        while let Some(widget) = child {
            if let Some(found) = find_class(&widget, class) {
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
                    (800, 1200)
                } else {
                    (1200, 800)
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
        let info = Rc::new(InfoBar::new());
        let picks = Picks::new(&lightbox, &info);
        let strip = build(&lightbox, &connection, &picks);
        let update = follow(&lightbox, &strip, None);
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
        let sync = present(
            &window, &lightbox, &strip, None, None, &panel, &immersive, None,
        );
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
        assert_eq!(bounds.height(), photostrip::height() as f32);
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

        // Settings > Interface > Corner style shapes the thumbnails, live:
        // how much of photo 29's top left corner shows. This theme rounds
        // its thumbnails by 12px, Balanced by 6px.
        theme.load_from_path("themes/lars/theme.css");
        let corner = |style: crate::settings::CornerStyle| {
            style.apply(&window);
            settle();
            let shot = screenshot(&window, &format!("strip-corner-{style:?}"));
            let at = track.compute_bounds(&window).unwrap();
            // The capture has the window's border too, scaled to its size.
            let whole = gtk::WidgetPaintable::new(Some(&window));
            let in_shot = |at: f64, size: i32, whole: i32| {
                let border = f64::from(whole - size) / 2.0;
                ((at + border) * f64::from(size) / f64::from(whole)).round() as usize
            };
            let x = f64::from(at.x()) + start - 6.0 - 96.0;
            let x = in_shot(x, window.width(), whole.intrinsic_width());
            let y = f64::from(at.y()) + 8.0;
            let y = in_shot(y, window.height(), whole.intrinsic_height());
            (0..64)
                .map(|index| pixel(&shot, x + index % 8, y + index / 8))
                .filter(|shown| {
                    let expected = [200u8, 116, 60];
                    (0..3).all(|channel| shown[channel].abs_diff(expected[channel]) < 8)
                })
                .count()
        };
        let square = corner(crate::settings::CornerStyle::Square);
        let balanced = corner(crate::settings::CornerStyle::Balanced);
        let rounded = corner(crate::settings::CornerStyle::Rounded);
        assert!(square >= 49, "square corners stay whole: {square}");
        assert!(
            rounded < balanced && balanced < square,
            "rounded {rounded}, balanced {balanced}, square {square}"
        );

        // The wheel scrolls the strip and leaves the photo alone.
        let before = adjustment.value();
        let wheel: gtk::EventControllerScroll =
            controller(&strip.root, |wheel: &gtk::EventControllerScroll| {
                wheel.propagation_phase() == gtk::PropagationPhase::Capture
                    && wheel.flags() == gtk::EventControllerScrollFlags::BOTH_AXES
            });
        assert!(wheel.emit_by_name::<bool>("scroll", &[&0.0f64, &1.0f64]));
        assert!(wheel.emit_by_name::<bool>("scroll", &[&0.0f64, &1.0f64]));
        settle();
        let notches = adjustment.value() - before;
        assert!((notches - 256.0).abs() < 1.0, "both notches: {notches}");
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
        let from = strip.outline_at();
        lightbox.navigate_photo(1);
        assert!(
            spin(
                || strip.outline_at() > from + 1.0 && strip.outline_at() < from + 90.0,
                Duration::from_secs(2)
            ),
            "the outline glides to the next photo"
        );
        settle();
        assert_eq!(lightbox.position(), 31);
        assert!((f64::from(strip.outline_at()) - (start + 102.0)).abs() < 1.0);
        let middle = start + 102.0 + 21.5 - half;
        assert!(spin(
            || (adjustment.value() - middle).abs() < 0.5,
            Duration::from_secs(2)
        ));
        let click: gtk::GestureClick = controller(&track, |_| true);
        let last = adjustment.upper() - 20.0;
        click.emit_by_name::<()>("released", &[&1i32, &last, &40.0f64]);
        let arrives = |end: f64| spin(|| adjustment.value() == end, Duration::from_secs(2));
        assert!(arrives(adjustment.upper() - adjustment.page_size()));
        settle();
        assert_eq!(lightbox.position(), 59, "a click opens its photo");
        screenshot(&window, "strip-last");
        lightbox.go_to(0);
        assert!(arrives(0.0));
        settle();

        // The current photo is deleted: the next one takes its place.
        lightbox.remove_photos(&HashSet::from([1]));
        settle();
        assert_eq!(lightbox.current_photo().unwrap().id(), 2);
        assert_eq!(track.photo_count(), 59);
        // Then one that is not on screen in the viewer.
        lightbox.remove_photos(&HashSet::from([40]));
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
        // The switch slides it, and the photo's room goes with it.
        settle();
        let full = photostrip::height();
        let shown = || {
            let bounds = strip.root.compute_bounds(&surface);
            bounds.map_or(0, |bounds| bounds.height() as i32)
        };
        let slides_to = |end: i32| {
            photostrip::toggle(&connection.borrow());
            let between = Cell::new(0);
            let done = spin(
                || {
                    let (room, shown) = (lightbox.root.margin_bottom(), shown());
                    // The strip's height follows in the frame's layout.
                    let step = room > 1 && room < full && shown < full;
                    between.set(between.get() + i32::from(step));
                    room == end && strip.root.is_visible() == (end > 0)
                },
                Duration::from_secs(3),
            );
            assert!(done, "the slide ends at {end}");
            assert!(between.get() > 2, "in steps: {}", between.get());
        };
        // Making room at Fit is no zoom: the navigator and the panning hand
        // stay away.
        let popped = Rc::new(Cell::new(0));
        let navigator = find_class(lightbox.root.upcast_ref(), crate::navigator::CSS_CLASS);
        let navigator = navigator.unwrap();
        navigator.connect_visible_notify({
            let popped = popped.clone();
            move |_| popped.set(popped.get() + 1)
        });
        let canvas: gtk::ScrolledWindow = find(lightbox.root.upcast_ref()).unwrap();
        canvas.connect_cursor_notify({
            let popped = popped.clone();
            move |canvas| popped.set(popped.get() + i32::from(canvas.cursor().is_some()))
        });
        slides_to(0);
        assert!(!photostrip::saved(&connection.borrow()), "remembered");
        slides_to(full);
        settle();
        assert_eq!(popped.get(), 0, "nothing pops up over the photo");
        // At 1:1 both are there.
        lightbox.set_one_to_one(true);
        assert!(spin(
            || navigator.is_visible() && canvas.cursor().is_some(),
            Duration::from_secs(5)
        ));
        lightbox.set_one_to_one(false);
        assert!(spin(
            || !navigator.is_visible() && canvas.cursor().is_none(),
            Duration::from_secs(5)
        ));
        assert_eq!(shown(), full);
        // Turned back on halfway: it returns from there.
        photostrip::toggle(&connection.borrow());
        spin(
            || lightbox.root.margin_bottom() < full * 3 / 4,
            Duration::from_secs(3),
        );
        photostrip::toggle(&connection.borrow());
        assert!(lightbox.root.margin_bottom() < full, "no jump");
        settle();
        assert_eq!(lightbox.root.margin_bottom(), full);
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

    /// The user's own gestures, with a real pointer and keyboard: Ctrl and
    /// Shift clicks pick photos, marks go to all of them, and the top edge
    /// drags to a new height.
    #[test]
    #[ignore = "moves the pointer: needs xdotool, a private Xvfb display and PIC_PRIVATE_DISPLAY=1"]
    fn ctrl_and_shift_clicks_pick_photos_and_the_edge_drags() {
        assert!(
            std::env::var("PIC_PRIVATE_DISPLAY").is_ok_and(|value| value == "1")
                && std::env::var_os("WAYLAND_DISPLAY").is_none(),
            "never on the real desktop: this test moves the pointer"
        );
        let xdotool = |arguments: &str| {
            let mut child = std::process::Command::new("xdotool")
                .args(arguments.split_whitespace())
                .spawn()
                .expect("xdotool is installed");
            while child.try_wait().unwrap().is_none() {
                spin(|| false, Duration::from_millis(10));
            }
            settle();
        };
        adw::init().unwrap();
        let display = gdk::Display::default().unwrap();
        crate::css::install_foundation(&display);
        crate::register_bundled_icons();
        gtk::IconTheme::for_display(&display).add_resource_path("/picrs/icons");
        let directory = std::env::temp_dir().join(format!("pic-picks-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let connection = Rc::new(RefCell::new(
            crate::db::open(&directory.join("library.db")).unwrap(),
        ));
        for id in 1..=12u8 {
            let path = directory.join(format!("{id}.jpg"));
            image::RgbImage::from_pixel(600, 400, image::Rgb([200, id * 15, 60]))
                .save(&path)
                .unwrap();
            connection
                .borrow()
                .execute(
                    "INSERT INTO photos (id, path, width, height, mtime, size_bytes)
                     VALUES (?1, ?2, 600, 400, 1, 1)",
                    rusqlite::params![id, path.to_string_lossy()],
                )
                .unwrap();
        }
        let rows: Vec<Photo> = (1..=12)
            .map(|id| crate::db::photo(&connection.borrow(), id).unwrap().unwrap())
            .collect();
        let gallery = Rc::new(Gallery::new(
            &rows,
            148,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        ));
        assert!(spin(
            || gallery.photo_objects().len() == 12,
            Duration::from_secs(5)
        ));
        let lightbox = Rc::new(Lightbox::new());
        let info = Rc::new(InfoBar::new());
        // Wired as in the window.
        let picks = Picks::new(&lightbox, &info);
        let strip = build(&lightbox, &connection, &picks);
        picks.attach(&gallery, &strip);
        gallery.connect_selection_preview_changed(48, {
            let (info, picks) = (info.clone(), picks.clone());
            move |count, photos| {
                info.show_gallery_selection(count, &photos);
                picks.show();
            }
        });
        let update = follow(&lightbox, &strip, None);
        lightbox.set_photo_changed_handler({
            let (info, picks) = (info.clone(), picks.clone());
            move |photo| {
                update();
                picks.photo_changed(&photo);
                info.show_lightbox_photo(&photo);
            }
        });
        let surface = gtk::Overlay::new();
        let stack = gtk::Stack::new();
        stack.add_named(
            &gtk::Box::new(gtk::Orientation::Vertical, 0),
            Some("photos"),
        );
        surface.set_child(Some(&stack));
        surface.add_overlay(&lightbox.root);
        surface.add_overlay(&strip.root);
        surface.set_vexpand(true);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&surface);
        column.append(&info.root);
        let window = adw::ApplicationWindow::builder()
            .default_width(1400)
            .default_height(800)
            .decorated(false)
            .content(&column)
            .build();
        crate::settings::CornerStyle::Balanced.apply(&window);
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let _sync = present(
            &window,
            &lightbox,
            &strip,
            None,
            None,
            &panel,
            &Rc::new(Cell::new(false)),
            None,
        );
        window.present();
        lightbox.open(gallery.photo_objects(), 4);
        settle();
        let front = super::super::FrontSurface::new(
            &stack,
            &lightbox,
            Rc::new(Cell::new(false)),
            Rc::new(RefCell::new(None)),
        );
        let context = super::super::PhotoActionContext {
            gallery: Rc::new(RefCell::new(Rc::downgrade(&gallery))),
            info: info.clone(),
            lightbox: Rc::downgrade(&lightbox),
            front: Rc::downgrade(&front),
            ..super::super::PhotoActionContext::for_tests(&connection)
        };
        let rate = |stars| {
            super::super::photo_mark_commands::run(
                &context,
                super::super::photo_marks::MarkIntent::SetRating(stars),
                &info.current_photo().unwrap(),
            );
            settle();
        };
        let rated = |stars: i32| -> Vec<i64> {
            (1..=12)
                .filter(|id| {
                    let photo = crate::db::photo(&connection.borrow(), *id);
                    photo.unwrap().unwrap().rating == stars
                })
                .collect()
        };
        let track: crate::photostrip::Track = find(strip.root.upcast_ref()).unwrap();
        // Photo ids are positions + 1 in the gallery's order.
        let ids: Vec<i64> = lightbox.photos().iter().map(PhotoObject::id).collect();
        let picked = |positions: &[usize]| {
            let mut wanted: Vec<i64> = positions.iter().map(|at| ids[*at]).collect();
            wanted.sort_unstable();
            wanted
        };
        // The window has an invisible border on the screen.
        let (left, above) = window.surface_transform();
        let at = |index: usize| {
            let bounds = track.compute_bounds(&window).unwrap();
            let (x, width) = track.cell(index);
            format!(
                "mousemove {} {}",
                (left + f64::from(bounds.x()) + x + width / 2.0) as i32,
                (above + f64::from(bounds.y() + bounds.height() / 2.0)) as i32
            )
        };

        // Without picking, a mark is for the open photo alone.
        rate(2);
        assert_eq!(rated(2), picked(&[4]));
        xdotool(&format!("{} keydown ctrl click 1 keyup ctrl", at(6)));
        assert_eq!(lightbox.position(), 4, "the open photo stays open");
        assert_eq!(track.picked(), picked(&[4, 6]));
        xdotool(&format!("{} keydown shift click 1 keyup shift", at(9)));
        assert_eq!(track.picked(), picked(&[4, 6, 7, 8, 9]));
        xdotool(&format!("{} keydown ctrl click 1 keyup ctrl", at(8)));
        assert_eq!(track.picked(), picked(&[4, 6, 7, 9]));
        xdotool(&format!("{} keydown ctrl click 1 keyup ctrl", at(4)));
        assert_eq!(track.picked(), picked(&[4, 6, 7, 9]), "the open one stays");
        assert_eq!(
            info.current_photo().unwrap().id(),
            ids[4],
            "commands still start from the open photo"
        );
        screenshot(&window, "strip-picked");
        rate(5);
        assert_eq!(rated(5), picked(&[4, 6, 7, 9]));

        // Drag the top edge up: a higher strip, sharper thumbnails.
        let edge = strip.root.compute_bounds(&window).unwrap();
        let (x, y) = (700, (above + f64::from(edge.y())) as i32 + 4);
        let mut drag = format!("mousemove {x} {y} mousedown 1 sleep 0.05");
        for step in 1..=9 {
            drag += &format!(" mousemove {x} {} sleep 0.03", y - 4 * step);
        }
        xdotool(&(drag + " mouseup 1"));
        assert_eq!(photostrip::saved_size(&connection.borrow()), 100);
        let taller = strip.root.compute_bounds(&window).unwrap();
        assert_eq!((taller.height(), photostrip::height()), (117.0, 117));
        let viewer = lightbox.root.compute_bounds(&window).unwrap();
        let top = strip.root.compute_bounds(&window).unwrap().y();
        assert!(viewer.y() + viewer.height() <= top, "the photo has room");
        assert!(
            spin(|| track.loaded_for(4) == Some(112), Duration::from_secs(10)),
            "reloaded sharper: {:?}",
            track.loaded_for(4)
        );
        assert_eq!(track.picked(), picked(&[4, 6, 7, 9]), "still picked");
        screenshot(&window, "strip-taller");

        // A plain click opens its photo and ends the picking.
        xdotool(&format!("{} click 1", at(7)));
        assert_eq!(lightbox.position(), 7);
        assert!(track.picked().is_empty());
        assert!(!info.viewer_picking());
        rate(1);
        assert_eq!(rated(1), picked(&[7]));
        assert_eq!(rated(5), picked(&[4, 6, 9]));
        lightbox.close();
        window.close();
        let _ = std::fs::remove_dir_all(&directory);
    }
}
