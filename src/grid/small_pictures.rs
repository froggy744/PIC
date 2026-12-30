//! Small pictures: a tiny copy of every photo in the gallery, kept in memory.
//! A fast scrollbar drag passes several pages each frame, more than any
//! thumbnail can load for, so a tile whose thumbnail is not there yet shows
//! this blurred copy instead of the grey blank picture.
//!
//! Made in the background from PIC's own thumbnail cache, never from an
//! original, with rotation and edits applied. Nothing is written to disk.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use rayon::prelude::*;

use crate::photo_object::PhotoObject;
use crate::thumbnail_display::DisplayRequest;

/// Short edge of a small picture: about 3 KB per photo.
const SHORT_EDGE: u32 = 24;
/// All small pictures together, about 24,000 photos. Photos past it keep the
/// grey blank picture.
const MOST_BYTES: usize = 64 * 1024 * 1024;
/// Photos looked at between two turns of the main loop.
const STEP: usize = 256;
/// The thumbnails of the first screen go first.
const START_AFTER: Duration = Duration::from_millis(400);

#[derive(Clone)]
pub(super) struct SmallPicture {
    width: i32,
    height: i32,
    /// The size it stands for, so the tile crops it as it will the thumbnail.
    shown: (i32, i32),
    pixels: glib::Bytes,
}

impl SmallPicture {
    fn of(image: image::RgbaImage) -> Option<Self> {
        let (width, height) = image.dimensions();
        let short = width.min(height);
        if short == 0 {
            return None;
        }
        let scale = f64::from(SHORT_EDGE.min(short)) / f64::from(short);
        let edge = |full: u32| ((f64::from(full) * scale).round() as u32).max(1);
        let (small_width, small_height) = (edge(width), edge(height));
        let small = image::imageops::thumbnail(&image, small_width, small_height);
        let pixels = image::DynamicImage::ImageRgba8(small)
            .into_rgb8()
            .into_raw();
        let shown = |full: u32| (f64::from(full) * 512.0 / f64::from(short)).round() as i32;
        Some(Self {
            width: small_width as i32,
            height: small_height as i32,
            shown: (shown(width), shown(height)),
            pixels: glib::Bytes::from_owned(pixels),
        })
    }

    pub(super) fn shown_size(&self) -> (i32, i32) {
        self.shown
    }

    pub(super) fn texture(&self) -> gtk::gdk::MemoryTexture {
        gtk::gdk::MemoryTexture::new(
            self.width,
            self.height,
            gtk::gdk::MemoryFormat::R8g8b8,
            &self.pixels,
            self.width as usize * 3,
        )
    }
}

#[derive(Default)]
struct Store {
    by_key: HashMap<String, SmallPicture>,
    bytes: usize,
    /// No thumbnail stored yet: not asked again until the photos change.
    missing: HashSet<String>,
}

impl Store {
    fn insert(&mut self, key: String, small: Option<SmallPicture>) {
        let Some(small) = small else {
            self.missing.insert(key);
            return;
        };
        self.bytes += small.pixels.len();
        if let Some(old) = self.by_key.insert(key, small) {
            self.bytes -= old.pixels.len();
        }
    }

    fn keep_only(&mut self, keys: &HashSet<String>) {
        self.by_key.retain(|key, _| keys.contains(key));
        self.bytes = self.by_key.values().map(|small| small.pixels.len()).sum();
    }
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::default();
    static FILLING: Cell<bool> = const { Cell::new(false) };
    static AGAIN: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn get(key: &str) -> Option<SmallPicture> {
    STORE.with_borrow(|store| store.by_key.get(key).cloned())
}

/// The gallery's photos changed: thumbnails may have been made meanwhile.
pub(super) fn photos_changed(photos: &Rc<RefCell<Vec<PhotoObject>>>) {
    STORE.with_borrow_mut(|store| store.missing.clear());
    fill(photos);
}

/// Make the small pictures `photos` still lack, in the background.
pub(super) fn fill(photos: &Rc<RefCell<Vec<PhotoObject>>>) {
    AGAIN.set(true);
    if FILLING.replace(true) {
        return;
    }
    let photos = photos.clone();
    glib::spawn_future_local(async move {
        glib::timeout_future(START_AFTER).await;
        while AGAIN.replace(false) {
            fill_once(&photos).await;
        }
        FILLING.set(false);
    });
}

async fn fill_once(photos: &RefCell<Vec<PhotoObject>>) {
    let started = std::time::Instant::now();
    if STORE.with_borrow(|store| store.bytes >= MOST_BYTES) {
        let keys = photos
            .borrow()
            .iter()
            .filter_map(PhotoObject::presentation_key)
            .collect();
        STORE.with_borrow_mut(|store| store.keep_only(&keys));
    }
    let (mut next, mut made) = (0, 0);
    while !AGAIN.get() && STORE.with_borrow(|store| store.bytes < MOST_BYTES) {
        let requests: Vec<DisplayRequest> = {
            let photos = photos.borrow();
            if next >= photos.len() {
                break;
            }
            let step = &photos[next..photos.len().min(next + STEP)];
            next += STEP;
            step.iter().filter_map(wanted).collect()
        };
        if requests.is_empty() {
            glib::timeout_future(Duration::ZERO).await;
            continue;
        }
        made += requests.len();
        let small = gtk::gio::spawn_blocking(move || {
            crate::background_compute::run(|| {
                requests
                    .into_par_iter()
                    .map(|request| {
                        let small = crate::thumbnail_display::cached_image(&request)
                            .and_then(SmallPicture::of);
                        (request.key, small)
                    })
                    .collect::<Vec<_>>()
            })
        })
        .await;
        let Ok(small) = small else {
            return;
        };
        STORE.with_borrow_mut(|store| {
            for (key, small) in small {
                store.insert(key, small);
            }
        });
    }
    if made > 0 && std::env::var_os("PICASA_TRACE").is_some() {
        let (kept, bytes) = STORE.with_borrow(|store| (store.by_key.len(), store.bytes));
        eprintln!(
            "PIC_THUMBNAIL small_pictures made={made} kept={kept} kb={} elapsed_ms={}",
            bytes / 1024,
            started.elapsed().as_millis()
        );
    }
}

/// The request for a photo that has no small picture yet.
fn wanted(photo: &PhotoObject) -> Option<DisplayRequest> {
    let key = photo.presentation_key()?;
    let known =
        STORE.with_borrow(|store| store.by_key.contains_key(&key) || store.missing.contains(&key));
    if known || photo.corrupt() {
        return None;
    }
    let mut request = super::photo_presentation_request(photo, false)?;
    request.target_short_edge = Some(SHORT_EDGE);
    Some(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_picture_keeps_the_shape_and_colour_of_its_photo() {
        let red = image::Rgba([200, 30, 10, 255]);
        let photo = image::RgbaImage::from_pixel(96, 64, red);
        let small = SmallPicture::of(photo).unwrap();
        assert_eq!((small.width, small.height), (36, 24));
        assert_eq!(small.shown_size(), (768, 512));
        assert_eq!(small.pixels.len(), 36 * 24 * 3);
        assert_eq!(&small.pixels[..3], &[200, 30, 10]);
        assert!(SmallPicture::of(image::RgbaImage::new(0, 0)).is_none());

        // The memory count follows replaced and dropped pictures.
        let mut store = Store::default();
        store.insert("a".into(), Some(small.clone()));
        store.insert("a".into(), Some(small.clone()));
        store.insert("b".into(), Some(small));
        store.insert("c".into(), None);
        assert_eq!(store.bytes, 2 * 36 * 24 * 3);
        assert!(store.missing.contains("c"));
        store.keep_only(&HashSet::from(["b".to_owned()]));
        assert_eq!((store.by_key.len(), store.bytes), (1, 36 * 24 * 3));
    }
}
