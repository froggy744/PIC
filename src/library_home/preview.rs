//! The photos on Library Home, sharp for the size they are shown at: first the
//! cached thumbnail, then a preview made in the background.

use super::{db, PreviewImage};
use gtk::gdk_pixbuf::Pixbuf;
use gtk4 as gtk;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Size = (u32, u32);

pub(super) fn physical(width: f64, height: f64, scale: i32) -> Size {
    (
        (width * scale as f64).ceil() as u32,
        (height * scale as f64).ceil() as u32,
    )
}

fn covers(image: Size, target: Size) -> bool {
    image.0 >= target.0 && image.1 >= target.1
}

struct Slot {
    photo: db::Photo,
    pixels: RefCell<Pixbuf>,
    attempted: Cell<Size>,
    busy: Cell<bool>,
    failed_at: Cell<Option<u64>>,
    /// Made from a stand-in: the developed thumbnail replaces it.
    stand_in: bool,
}

impl Slot {
    fn matches(&self, p: &db::Photo) -> bool {
        let old = &self.photo;
        old.id == p.id
            && old.path == p.path
            && old.mtime == p.mtime
            && old.size_bytes == p.size_bytes
            && old.rotation == p.rotation
            && old.edit_recipe == p.edit_recipe
    }

    fn size(&self) -> Size {
        let p = self.pixels.borrow();
        (p.width() as u32, p.height() as u32)
    }

    fn accept(&self, image: image::RgbaImage) -> bool {
        if !covers(image.dimensions(), self.size()) {
            return false;
        }
        self.pixels.replace(pixbuf(
            image.width() as i32,
            image.height() as i32,
            glib::Bytes::from_owned(image.into_raw()),
        ));
        true
    }
}

fn pixbuf(w: i32, h: i32, bytes: glib::Bytes) -> Pixbuf {
    Pixbuf::from_bytes(
        &bytes,
        gtk::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        w,
        h,
        w * 4,
    )
}

/// A place on the page for one photo: the pixels it needs now (0 when it is
/// not on screen) and how it is shown there.
pub(super) struct Spot {
    size: Box<dyn Fn() -> Size>,
    show: Box<dyn Fn(Option<gtk::gdk::Texture>)>,
}

impl Spot {
    pub(super) fn new(
        size: impl Fn() -> Size + 'static,
        show: impl Fn(Option<gtk::gdk::Texture>) + 'static,
    ) -> Self {
        Self {
            size: Box::new(size),
            show: Box::new(show),
        }
    }
}

/// One slot for every spot. Only the currently displayed slots own their
/// results, so a library switch or new edit invalidates pending work.
pub(super) struct Previews {
    spots: Rc<Vec<Spot>>,
    slots: RefCell<Vec<Option<Rc<Slot>>>>,
    running: Rc<Cell<usize>>,
}

impl Previews {
    /// The spots, those to make sharp first in front.
    pub(super) fn new(spots: Vec<Spot>) -> Self {
        Self {
            slots: RefCell::new(spots.iter().map(|_| None).collect()),
            spots: Rc::new(spots),
            running: Rc::default(),
        }
    }

    pub(super) fn set(&self, index: usize, source: Option<(&db::Photo, &PreviewImage)>) {
        let mut slots = self.slots.borrow_mut();
        let entry = &mut slots[index];
        let Some((photo, image)) = source else {
            if entry.take().is_some() {
                (self.spots[index].show)(None);
            }
            return;
        };
        if let Some(slot) = entry
            .as_ref()
            .filter(|s| s.matches(photo) && s.stand_in == image.stand_in)
        {
            if slot.failed_at.take().is_some() {
                slot.attempted.set((0, 0));
            }
            return;
        }
        let pixels = pixbuf(
            image.width,
            image.height,
            glib::Bytes::from(&image.pixels[..]),
        );
        (self.spots[index].show)(Some(gtk::gdk::Texture::for_pixbuf(&pixels)));
        *entry = Some(Rc::new(Slot {
            photo: photo.clone(),
            pixels: RefCell::new(pixels),
            attempted: Cell::default(),
            busy: Cell::default(),
            failed_at: Cell::default(),
            stand_in: image.stand_in,
        }));
    }

    #[cfg(test)]
    pub(super) fn pixels(&self, index: usize) -> Pixbuf {
        let slots = self.slots.borrow();
        let pixels = slots[index].as_ref().unwrap().pixels.borrow().clone();
        pixels
    }

    /// Called only on mapped Home frames. Coalesce resizes while each slot
    /// has a decode in flight, and never queue a backlog of obsolete sizes.
    pub(super) fn tick(&self) {
        let slots = self.slots.borrow();
        if slots[0].is_some() && (self.spots[0].size)() == (0, 0) {
            // Wait for the first layout before filling both workers with cards.
            return;
        }
        for (i, entry) in slots.iter().enumerate() {
            if self.running.get() >= 2 {
                break;
            }
            let Some(slot) = entry else { continue };
            if slot.busy.get() {
                continue;
            }
            let target = (self.spots[i].size)();
            if let Some(version) = slot.failed_at.get() {
                if crate::source::roots().version() == version {
                    continue;
                }
                slot.failed_at.set(None);
                slot.attempted.set((0, 0));
            }
            if target.0 == 0
                || target.1 == 0
                || covers(slot.attempted.get(), target)
                || covers(slot.size(), target)
            {
                continue;
            }
            if !crate::source::folder_available(slot.photo.folder_id) {
                continue;
            }
            let version = crate::source::roots().version();
            slot.attempted.set(target);
            slot.busy.set(true);
            let running = self.running.clone();
            running.set(running.get() + 1);
            let photo = slot.photo.clone();
            let weak = Rc::downgrade(slot);
            let spots = Rc::downgrade(&self.spots);
            let task = gtk::gio::spawn_blocking(move || sharp_preview(&photo, target.0, target.1));
            glib::spawn_future_local(async move {
                let result = task.await;
                running.set(running.get() - 1);
                let Some(slot) = weak.upgrade() else { return };
                slot.busy.set(false);
                let image = result.ok().flatten();
                let decoded = image.as_ref().map(|im| im.dimensions());
                slot.failed_at.set(image.is_none().then_some(version));
                let accepted = image.is_some_and(|im| slot.accept(im));
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PIC_HOME photo={} slot={i} target={target:?} decoded={decoded:?} displayed={:?} accepted={accepted}",
                        slot.photo.id, slot.size()
                    );
                }
                if accepted {
                    if let Some(spots) = spots.upgrade() {
                        let texture = gtk::gdk::Texture::for_pixbuf(&slot.pixels.borrow());
                        (spots[i].show)(Some(texture));
                    }
                }
            });
        }
    }
}

fn sharp_preview(photo: &db::Photo, box_width: u32, box_height: u32) -> Option<image::RgbaImage> {
    use crate::edit::render;
    let recipe = crate::edit::EditRecipe::decode(&photo.edit_recipe);
    // The source below is a RAW's camera JPEG. An edit that belongs on the
    // sensor data keeps its developed thumbnail instead.
    if !matches!(
        crate::thumbnail::edited_source(
            &photo.path,
            photo.mtime,
            photo.size_bytes,
            &recipe,
            crate::thumbnail::DevelopMiss::Leave,
        ),
        crate::thumbnail::EditedSource::Plain
    ) {
        return None;
    }
    let crop = recipe.crop.normalized();
    let target = ((box_width as f32 / (crop.right - crop.left))
        .max(box_height as f32 / (crop.bottom - crop.top)))
    .ceil() as u32;
    let decoded = crate::thumbnail::home_source(&photo.path, target)
        .map_err(|err| {
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!("PIC_HOME photo={} fallback={}", photo.id, err.root_cause());
            }
        })
        .ok()?;
    let image = render::apply_library_rotation(decoded.into_rgba8(), photo.rotation);
    let (w, h) = render::estimated_output_dimensions(image.width(), image.height(), &recipe);
    let scale = ((box_width + 2) as f64 / w as f64).max((box_height + 2) as f64 / h as f64);
    let image = if scale < 0.95 {
        image::imageops::resize(
            &image,
            (image.width() as f64 * scale).ceil() as u32,
            (image.height() as f64 * scale).ceil() as u32,
            image::imageops::FilterType::CatmullRom,
        )
    } else {
        image
    };
    if recipe.is_default() {
        return Some(image);
    }
    let size = crate::edit::render::RenderSize {
        source_long_edge: photo
            .width
            .unwrap_or(0)
            .max(photo.height.unwrap_or(0))
            .max(0) as u32,
        max_edge: 0,
    };
    crate::edit::render::render_sized(
        image,
        0,
        &recipe,
        size,
        &mut crate::edit::render::NoObserver,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::prelude::*;
    #[test]
    fn resize_and_refresh_preserve_detail_and_drop_replaced_work() {
        assert_eq!(physical(486.25, 254., 2), (973, 508));
        let shown = Rc::new(Cell::new(0));
        let spot = Spot::new(|| (0, 0), {
            let shown = shown.clone();
            move |photo| shown.set(photo.map_or(0, |_| shown.get() + 1))
        });
        let previews = Previews::new(vec![spot]);
        let mut photo = db::Photo {
            path: "smb://offline/share/example.jpg".into(),
            ..Default::default()
        };
        let cached = PreviewImage {
            width: 4,
            height: 2,
            pixels: vec![120; 32],
            stand_in: true,
        };
        previews.set(0, Some((&photo, &cached)));
        let old = {
            let slots = previews.slots.borrow();
            let slot = slots[0].as_ref().unwrap();
            assert!(slot.accept(image::RgbaImage::new(1200, 600)));
            assert!(!slot.accept(image::RgbaImage::new(800, 400)));
            slot.failed_at.set(Some(1));
            slot.attempted.set((1500, 750));
            Rc::downgrade(slot)
        };
        previews.set(0, Some((&photo, &cached)));
        assert_eq!(old.upgrade().unwrap().attempted.get(), (0, 0));
        assert_eq!(previews.pixels(0).width(), 1200);
        assert_eq!(shown.get(), 1, "the same photo is not shown again");
        // The develop landed: it replaces the stand-in, sharpened or not.
        let developed = PreviewImage {
            pixels: vec![60; 32],
            stand_in: false,
            ..cached
        };
        previews.set(0, Some((&photo, &developed)));
        assert!(old.upgrade().is_none());
        assert_eq!(previews.pixels(0).read_pixel_bytes()[0], 60);
        let cached = developed;
        photo.rotation = 90;
        previews.set(0, Some((&photo, &cached)));
        assert_eq!(previews.pixels(0).width(), 4);
        previews.set(0, None);
        assert_eq!(shown.get(), 0);
    }

    #[test]
    fn cropped_jpeg_uri_retains_detail_at_device_size() {
        let path = std::env::temp_dir().join(format!("pic-preview-{}.jpg", std::process::id()));
        image::RgbImage::from_fn(2400, 1200, |x, _| {
            image::Rgb([if x % 16 < 8 { 0 } else { 255 }; 3])
        })
        .save(&path)
        .unwrap();
        let mut recipe = crate::edit::EditRecipe::default();
        recipe.crop.left = 0.375;
        recipe.crop.right = 0.625;
        let photo = db::Photo {
            path: gtk::gio::File::for_path(&path).uri().into(),
            edit_recipe: recipe.encode(),
            ..Default::default()
        };
        let image = sharp_preview(&photo, 500, 300).unwrap();
        assert!(covers(image.dimensions(), (500, 300)));
        assert!(image.width() < image.height());
        let row = image.rows().next().unwrap();
        assert!(row.clone().any(|p| p[0] < 30) && row.clone().any(|p| p[0] > 225));
        std::fs::remove_file(path).unwrap();
        assert!(sharp_preview(&photo, 500, 300).is_none());
    }

    #[test]
    fn sharp_previews_cover_the_panel_and_handle_missing_files() {
        let dir = std::env::temp_dir().join(format!("pic-hero-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wide.png");
        image::RgbaImage::from_pixel(3000, 2000, image::Rgba([10, 20, 30, 255]))
            .save(&path)
            .unwrap();
        let photo = crate::db::Photo {
            id: 1,
            path: path.to_string_lossy().into_owned(),
            width: Some(3000),
            height: Some(2000),
            ..Default::default()
        };
        // Reduced to just cover the panel, far above a 640 px thumbnail.
        let image = sharp_preview(&photo, 1200, 700).unwrap();
        assert!(
            image.width() >= 1200 && image.height() >= 700,
            "{:?}",
            image.dimensions()
        );
        assert!(image.width() < 1500, "{:?}", image.dimensions());
        // A quarter turn covers the panel the other way round.
        let turned = sharp_preview(
            &crate::db::Photo {
                rotation: 90,
                ..photo.clone()
            },
            600,
            900,
        )
        .unwrap();
        assert!(
            turned.width() >= 600 && turned.height() >= 900,
            "{:?}",
            turned.dimensions()
        );
        for path in ["/nowhere/missing.jpg", "/tmp/a.NEF"] {
            let other = crate::db::Photo {
                path: path.into(),
                ..photo.clone()
            };
            assert!(sharp_preview(&other, 1200, 700).is_none(), "{path}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
