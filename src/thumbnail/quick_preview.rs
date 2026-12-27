//! Quick preview: the small picture a camera stores at the start of a JPEG,
//! shown until the photo's own thumbnail is made.
//!
//! Making a thumbnail reads the whole original, and a network drive gives
//! about 15 of those a second however many are asked for at once: seconds for
//! a screen of photos seen for the first time. The start of the file alone
//! comes some six times faster. The generation workers therefore serve the
//! waiting quick previews first, so both never compete for the drive.
//!
//! A quick preview only ever lives in memory, as a stand-in that any real
//! thumbnail replaces.

use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::thumbnail_display::DisplayRequest;

/// An EXIF block ends within 64 KiB of its start, right behind the headers.
const HEAD_BYTES: usize = 68 * 1024;
const MOST_WAITING: usize = 256;
/// The gallery asks again every second until the real thumbnail is there.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Waiting {
    requests: VecDeque<DisplayRequest>,
    served: Option<HashMap<String, Instant>>,
}

static WAITING: Mutex<Waiting> = Mutex::new(Waiting {
    requests: VecDeque::new(),
    served: None,
});

impl Waiting {
    fn offer(&mut self, request: &DisplayRequest, now: Instant) -> bool {
        let served = self.served.get_or_insert_default();
        served.retain(|_, at| now.duration_since(*at) < ASK_AGAIN_AFTER);
        if served.contains_key(&request.key)
            || self.requests.iter().any(|other| other.key == request.key)
        {
            return false;
        }
        self.requests.push_back(request.clone());
        if self.requests.len() > MOST_WAITING {
            self.requests.pop_front();
        }
        true
    }

    /// The first request in viewport order. Those of photos that left the
    /// viewport are dropped, and may be offered again when they return.
    fn next(
        &mut self,
        viewport: Option<&HashMap<String, usize>>,
        now: Instant,
    ) -> Option<DisplayRequest> {
        let place = |request: &DisplayRequest| match viewport {
            Some(viewport) => viewport.get(&request.source_path).copied(),
            None => Some(0),
        };
        self.requests.retain(|request| place(request).is_some());
        let first = (0..self.requests.len()).min_by_key(|index| place(&self.requests[*index]))?;
        let request = self.requests.remove(first)?;
        self.served
            .get_or_insert_default()
            .insert(request.key.clone(), now);
        Some(request)
    }
}

/// Only photos whose original is slow to read, and shown as the camera made
/// them: an edit is made for the size of the real thumbnail.
fn worthwhile(request: &DisplayRequest) -> bool {
    super::private_network_preview(&request.source_path)
        && super::is_jpeg(&request.source_path)
        && crate::edit::EditRecipe::decode(&request.edit_recipe).is_default()
}

/// Queue a quick preview for a visible photo without a thumbnail. Returns
/// whether the workers have something new to do.
pub(super) fn offer(request: &DisplayRequest) -> bool {
    worthwhile(request)
        && WAITING
            .lock()
            .is_ok_and(|mut waiting| waiting.offer(request, Instant::now()))
}

pub(super) fn next(viewport: Option<&HashMap<String, usize>>) -> Option<DisplayRequest> {
    WAITING.lock().ok()?.next(viewport, Instant::now())
}

/// Read, decode and hand over the quick preview, if the photo has one.
pub(super) fn serve(request: &DisplayRequest) {
    if std::path::Path::new(&request.cached_path).is_file() {
        return;
    }
    let started = Instant::now();
    let image = crate::source::read_range(&request.source_path, 0, HEAD_BYTES)
        .ok()
        .and_then(|head| from_head(&head, request));
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_THUMBNAIL quick_preview found={} elapsed_ms={} uri={}",
            image.is_some(),
            started.elapsed().as_millis(),
            request.source_path
        );
    }
    if let Some(image) = image {
        crate::thumbnail_display::deliver_quick_preview(request, image);
    }
}

fn from_head(head: &[u8], request: &DisplayRequest) -> Option<image::RgbaImage> {
    let exif = exif::Reader::new()
        .read_from_container(&mut Cursor::new(head))
        .ok()?;
    let (_, jpeg) = pictures(exif.buf())
        .filter_map(|jpeg| Some((super::jpeg_dimensions(jpeg).ok()?, jpeg)))
        .filter(|(size, _)| same_shape(*size, (request.source_width, request.source_height)))
        .max_by_key(|((width, height), _)| width * height)?;
    let image = match request.target_short_edge {
        Some(target) => super::decode_jpeg_turbo_rgba_with_target(jpeg, target, target).ok()?,
        None => image::load_from_memory(jpeg).ok()?.to_rgba8(),
    };
    let orientation = exif
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        .unwrap_or(1) as u16;
    let image = super::apply_orientation(image.into(), orientation).to_rgba8();
    Some(crate::edit::render::apply_library_rotation(
        image,
        request.rotation,
    ))
}

/// Every complete JPEG inside an EXIF block. The standard slot often has the
/// smallest, padded with black bars to 160x120; Nikon keeps a larger one of
/// the photo's own shape among its private data.
fn pictures(exif: &[u8]) -> impl Iterator<Item = &[u8]> {
    let find = |from: usize, marker: &[u8]| {
        let found = exif
            .get(from..)?
            .windows(marker.len())
            .position(|bytes| bytes == marker)?;
        Some(from + found)
    };
    let mut from = 0;
    std::iter::from_fn(move || {
        let start = find(from, b"\xff\xd8\xff")?;
        let end = find(start, b"\xff\xd9")? + 2;
        from = end;
        Some(&exif[start..end])
    })
}

/// Whether both are the same rectangle, lying or standing. False for a photo
/// of unknown size.
fn same_shape(preview: (u32, u32), photo: (i64, i64)) -> bool {
    let shape = |width: f64, height: f64| width.max(height) / width.min(height);
    let preview = shape(f64::from(preview.0), f64::from(preview.1));
    let photo = shape(photo.0 as f64, photo.1 as f64);
    (photo / preview - 1.0).abs() < 0.04
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(path: &str) -> DisplayRequest {
        crate::thumbnail_display::request_for(
            format!("/absent{path}"),
            format!("nfs://nas{path}"),
            1,
            1,
            0,
            String::new(),
            4000,
            3000,
            true,
        )
    }

    fn preview(size: (u32, u32)) -> Vec<u8> {
        let mut preview = Vec::new();
        image::RgbImage::from_fn(size.0, size.1, |x, _| {
            image::Rgb(if x < size.0 / 2 {
                [250, 0, 0]
            } else {
                [0, 0, 250]
            })
        })
        .write_to(&mut Cursor::new(&mut preview), image::ImageFormat::Jpeg)
        .unwrap();
        preview
    }

    /// The start of a JPEG with these previews in its EXIF block.
    fn head(sizes: &[(u32, u32)], orientation: u16) -> Vec<u8> {
        let entry = |tag: u16, kind: u16, value: u32| {
            let mut entry = Vec::new();
            entry.extend(tag.to_le_bytes());
            entry.extend(kind.to_le_bytes());
            entry.extend(1_u32.to_le_bytes());
            entry.extend(value.to_le_bytes());
            entry
        };
        let mut tiff = b"II\x2a\0\x08\0\0\0\x01\0".to_vec();
        tiff.extend(entry(0x112, 3, orientation.into()));
        tiff.extend(0_u32.to_le_bytes());
        for size in sizes {
            tiff.extend(preview(*size));
        }
        let mut head = b"\xff\xd8\xff\xe1".to_vec();
        head.extend(((tiff.len() + 8) as u16).to_be_bytes());
        head.extend(b"Exif\0\0");
        head.extend(tiff);
        head
    }

    #[test]
    fn a_quick_preview_stands_as_the_photo_does() {
        let upright = from_head(&head(&[(160, 120)], 1), &request("/a.jpg")).unwrap();
        assert_eq!(upright.dimensions(), (160, 120));
        assert!(upright.get_pixel(5, 60)[0] > 200, "red is on the left");
        // Orientation 6: the left side of the stored picture is its top.
        let turned = from_head(&head(&[(160, 120)], 6), &request("/a.jpg")).unwrap();
        assert_eq!(turned.dimensions(), (120, 160));
        assert!(turned.get_pixel(60, 5)[0] > 200, "red is at the top");
        let mut rotated = request("/a.jpg");
        rotated.rotation = 90;
        let rotated = from_head(&head(&[(160, 120)], 1), &rotated).unwrap();
        assert_eq!(rotated.dimensions(), (120, 160));
    }

    #[test]
    fn the_largest_preview_of_the_photos_shape_is_taken() {
        let mut nikon = request("/nikon.jpg");
        (nikon.source_width, nikon.source_height) = (3008, 2000);
        let head = head(&[(240, 160), (564, 372), (640, 480), (160, 120)], 1);
        assert_eq!(from_head(&head, &nikon).unwrap().dimensions(), (564, 372));
    }

    #[test]
    fn a_preview_of_another_shape_or_a_cut_one_is_not_shown() {
        let mut wide = request("/wide.jpg");
        wide.source_height = 2250;
        assert!(from_head(&head(&[(160, 120)], 1), &wide).is_none());
        let mut unknown = request("/unknown.jpg");
        (unknown.source_width, unknown.source_height) = (0, 0);
        assert!(from_head(&head(&[(160, 120)], 1), &unknown).is_none());
        let whole = head(&[(160, 120)], 1);
        assert!(from_head(&whole[..whole.len() / 2], &request("/cut.jpg")).is_none());
        assert!(from_head(b"\xff\xd8\xff\xd9", &request("/none.jpg")).is_none());
    }

    #[test]
    fn previews_come_in_viewport_order_and_once() {
        let now = Instant::now();
        let mut waiting = Waiting::default();
        for path in ["/passed.jpg", "/second.jpg", "/first.jpg"] {
            assert!(waiting.offer(&request(path), now));
        }
        assert!(!waiting.offer(&request("/first.jpg"), now), "waits already");
        let viewport = HashMap::from([
            ("nfs://nas/first.jpg".to_owned(), 0),
            ("nfs://nas/second.jpg".to_owned(), 1),
        ]);
        let mut served = || Some(waiting.next(Some(&viewport), now)?.source_path);
        assert_eq!(served().as_deref(), Some("nfs://nas/first.jpg"));
        assert_eq!(served().as_deref(), Some("nfs://nas/second.jpg"));
        assert_eq!(served(), None);
        assert!(!waiting.offer(&request("/first.jpg"), now), "just served");
        assert!(waiting.offer(&request("/first.jpg"), now + ASK_AGAIN_AFTER));
        assert!(waiting.offer(&request("/passed.jpg"), now), "never served");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn only_unedited_network_jpegs_get_a_quick_preview() {
        assert!(worthwhile(&request("/a.jpg")));
        assert!(!worthwhile(&request("/a.nef")));
        let mut local = request("/a.jpg");
        local.source_path = "/photos/a.jpg".into();
        assert!(!worthwhile(&local));
        let mut edited = request("/a.jpg");
        let recipe = crate::edit::EditRecipe {
            exposure: 0.5,
            ..Default::default()
        };
        edited.edit_recipe = recipe.encode();
        assert!(!worthwhile(&edited));
    }
}
