//! **Similar photos**: the other versions of one photo, then its look-alikes.
//!
//! A photographer keeps several files of one shot: the RAW, the camera JPEG,
//! `DSC_0044_edit.jpg`, `DSC_0044-2.jpg`. [`find`] gathers them, closest
//! first:
//!
//! 1. The photo itself.
//! 2. Its versions: same camera, same capture second and the same camera
//!    file number. All three are needed. Burst frames share the second, and
//!    two cameras (or one that wrapped round) share file numbers. No pixels
//!    are compared, so a heavy crop or black and white edit still counts.
//! 3. Look-alikes: any other photo whose cached thumbnail has nearly the same
//!    [`Fingerprint`]. This finds versions that were renamed or lost their
//!    metadata, and near-identical frames.
//!
//! Only thumbnails already in the cache are compared: originals are never
//! read, so offline photos are found too, and a photo that has no thumbnail
//! yet can only be found as a version.
//!
//! The gallery shows the result as a search ([`query`]), so selection,
//! Compare, ratings and Escape work as in any search.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use rayon::prelude::*;
use rusqlite::Connection;

const PREFIX: &str = "Similar to ";
/// Comes before the photo's id: a name alone may belong to several photos.
const ID: &str = " #";

/// Cells per side of a fingerprint.
const SIDE: u32 = 16;
const WORDS: usize = (SIDE * SIDE * 2 / 64) as usize;

/// Most bits (of 512) two look-alikes differ in, 20%. Measured on 1,246
/// pairs of real versions, strong tone edits included: 99.9% differ less.
/// Unrelated photos nearly never do (about 1 pair in 28,000).
const LOOK_ALIKE: u32 = 102;

/// The search that shows the photos similar to `id`; `name` is for the reader.
pub fn query(id: i64, name: &str) -> String {
    format!("{PREFIX}{name}{ID}{id}")
}

/// The photo a search written by [`query`] asks about; `None` for any other
/// search text.
pub fn queried_photo(search: &str) -> Option<i64> {
    search.strip_prefix(PREFIX)?.rsplit_once(ID)?.1.parse().ok()
}

/// Which way the brightness goes between neighbouring cells, sideways and
/// downwards. Tone and colour edits change the brightness but rarely its
/// direction, which is why this is compared and not the pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fingerprint([u64; WORDS]);

impl Fingerprint {
    /// `None` for a nearly even picture (a blank page, a black frame): its
    /// directions are noise and would match every other one.
    fn of(image: &image::GrayImage) -> Option<Self> {
        let cells = image::imageops::resize(
            image,
            SIDE + 1,
            SIDE + 1,
            image::imageops::FilterType::Triangle,
        );
        let darkest = cells.pixels().map(|pixel| pixel[0]).min()?;
        let brightest = cells.pixels().map(|pixel| pixel[0]).max()?;
        if brightest - darkest < 8 {
            return None;
        }
        let mut words = [0; WORDS];
        let mut bit = 0;
        for (right, down) in [(1, 0), (0, 1)] {
            for y in 0..SIDE {
                for x in 0..SIDE {
                    if cells.get_pixel(x + right, y + down)[0] > cells.get_pixel(x, y)[0] {
                        words[bit / 64] |= 1 << (bit % 64);
                    }
                    bit += 1;
                }
            }
        }
        Some(Self(words))
    }

    fn distance(&self, other: &Self) -> u32 {
        self.0
            .iter()
            .zip(&other.0)
            .map(|(left, right)| (left ^ right).count_ones())
            .sum()
    }
}

struct Candidate {
    id: i64,
    path: String,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
    taken_at: Option<String>,
    camera: Option<String>,
}

impl Candidate {
    fn is_version_of(&self, other: &Self) -> bool {
        let known = |value: &Option<String>| value.as_ref().is_some_and(|text| !text.is_empty());
        known(&self.camera)
            && known(&self.taken_at)
            && self.camera == other.camera
            && self.taken_at == other.taken_at
            && shot_name(&self.path) == shot_name(&other.path)
    }
}

/// The part of a file name the camera gave: up to its first number of three
/// digits or more, lower case (`DSC_0044_edit-2.jpg` is `dsc_0044`). A name
/// without one is taken whole.
fn shot_name(path: &str) -> String {
    let name = crate::source::filename(path);
    let stem = Path::new(&name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mut digits = 0;
    for (index, character) in stem.char_indices() {
        if character.is_ascii_digit() {
            digits += 1;
        } else if digits >= 3 {
            return stem[..index].to_owned();
        } else {
            digits = 0;
        }
    }
    stem
}

/// What [`find`] found, each list closest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Similar {
    /// The photo asked about, then its other versions.
    pub versions: Vec<i64>,
    pub look_alikes: Vec<i64>,
    /// The photo asked about has no thumbnail yet, so no look-alikes could be
    /// searched for. Versions are found without one.
    pub no_thumbnail: bool,
    /// Other photos not compared because they have no thumbnail yet.
    pub uncompared: usize,
}

impl Similar {
    pub fn ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.versions.iter().chain(&self.look_alikes).copied()
    }
}

/// The photo `id`, its versions and its look-alikes. Empty when `id` is not
/// in the library. Reads thumbnails: call it off the GTK thread.
pub fn find(connection: &Connection, id: i64) -> Result<Similar> {
    let mut statement = connection.prepare(
        "SELECT id,path,mtime,size_bytes,taken_at,camera FROM photos
             WHERE trashed=0 AND clip_ms IS NULL",
    )?;
    let candidates = statement
        .query_map([], |row| {
            Ok(Candidate {
                id: row.get(0)?,
                path: row.get(1)?,
                mtime: row.get(2)?,
                size_bytes: row.get(3)?,
                taken_at: row.get(4)?,
                camera: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let started = std::time::Instant::now();
    let fingerprints = fingerprints(&candidates);
    let found = rank(&candidates, &fingerprints, id);
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_SIMILAR photo={id} candidates={} compared={} found={} elapsed_ms={}",
            candidates.len(),
            fingerprints.iter().flatten().flatten().count(),
            found.ids().count(),
            started.elapsed().as_millis()
        );
    }
    Ok(found)
}

fn rank(candidates: &[Candidate], thumbnails: &[Thumbnail], id: i64) -> Similar {
    let Some(asked) = candidates.iter().position(|candidate| candidate.id == id) else {
        return Similar::default();
    };
    let mut uncompared = 0;
    let mut found = candidates
        .iter()
        .zip(thumbnails)
        .filter_map(|(candidate, thumbnail)| {
            let distance = thumbnails[asked]
                .flatten()
                .zip(thumbnail.flatten())
                .map(|(left, right)| left.distance(&right));
            let tier = if candidate.id == id {
                0
            } else if candidate.is_version_of(&candidates[asked]) {
                1
            } else if distance.is_some_and(|distance| distance <= LOOK_ALIKE) {
                2
            } else {
                if thumbnail.is_none() {
                    uncompared += 1;
                }
                return None;
            };
            Some((
                tier,
                distance.unwrap_or(u32::MAX),
                &candidate.path,
                candidate.id,
            ))
        })
        .collect::<Vec<_>>();
    found.sort();
    let tier = |wanted: fn(i32) -> bool| {
        found
            .iter()
            .filter(|(tier, ..)| wanted(*tier))
            .map(|(.., id)| *id)
            .collect()
    };
    Similar {
        versions: tier(|tier| tier < 2),
        look_alikes: tier(|tier| tier == 2),
        no_thumbnail: thumbnails[asked].is_none(),
        uncompared,
    }
}

/// A photo's cached thumbnail, if it has one, and its fingerprint, if it has
/// enough structure for one.
type Thumbnail = Option<Option<Fingerprint>>;

/// The cached thumbnails' fingerprints, one per candidate. Remembered for the
/// session by thumbnail file, whose name changes with the original.
fn fingerprints(candidates: &[Candidate]) -> Vec<Thumbnail> {
    static KNOWN: Mutex<Option<HashMap<PathBuf, Option<Fingerprint>>>> = Mutex::new(None);
    // Held throughout: the grid and the filter panel ask at the same time,
    // and the second should wait for the first one's work, not repeat it.
    let mut known = KNOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    let read = crate::background_compute::run(|| {
        candidates
            .par_iter()
            .map(|candidate| {
                let thumbnail = crate::thumbnail::existing_cache_path_untraced(
                    &candidate.path,
                    candidate.mtime,
                    candidate.size_bytes,
                )
                .ok()
                .flatten()?;
                let print = match known.get(&thumbnail) {
                    Some(print) => *print,
                    None => fingerprint_of_file(&thumbnail),
                };
                Some((thumbnail, print))
            })
            .collect::<Vec<_>>()
    });
    read.into_iter()
        .map(|entry| {
            let (thumbnail, print) = entry?;
            known.insert(thumbnail, print);
            Some(print)
        })
        .collect()
}

fn fingerprint_of_file(thumbnail: &Path) -> Option<Fingerprint> {
    let bytes = std::fs::read(thumbnail).ok()?;
    // Decoded small: four pixels a cell are plenty.
    let image =
        crate::thumbnail::decode_jpeg_turbo_rgba_with_target(&bytes, SIDE * 4, SIDE * 4).ok()?;
    Fingerprint::of(&image::DynamicImage::ImageRgba8(image).to_luma8())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with structure in both directions; `seed` changes the scene.
    fn scene(seed: f32) -> image::GrayImage {
        image::GrayImage::from_fn(160, 107, |x, y| {
            let (x, y) = (x as f32 / 160.0, y as f32 / 107.0);
            let value =
                (x * 9.0 * seed).sin() + (y * 7.0 + seed * 3.0).cos() + (x * y * 11.0).sin();
            image::Luma([(127.0 + value * 40.0) as u8])
        })
    }

    fn print(image: &image::GrayImage) -> Option<Fingerprint> {
        Fingerprint::of(image)
    }

    fn photo(id: i64, path: &str, taken_at: &str, camera: &str) -> Candidate {
        Candidate {
            id,
            path: path.into(),
            mtime: Some(1),
            size_bytes: Some(1),
            taken_at: Some(taken_at.into()),
            camera: Some(camera.into()),
        }
    }

    #[test]
    fn the_search_text_names_the_photo_and_other_searches_do_not() {
        assert_eq!(queried_photo(&query(42, "DSC_0044 a.NEF")), Some(42));
        for text in [
            "",
            "Similar to",
            "Similar to a.jpg",
            "Similar to a.jpg #",
            "Similar to #cat",
            "a.jpg #42",
            "DSC_0044",
        ] {
            assert_eq!(queried_photo(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_shot_name_drops_what_was_added_when_saving_a_version() {
        for (path, name) in [
            ("/p/DSC_0044.NEF", "dsc_0044"),
            ("/p/DSC_0044_edit.jpg", "dsc_0044"),
            ("/p/DSC_0044-2.jpg", "dsc_0044"),
            ("/p/DSC_00445.jpg", "dsc_00445"),
            ("/p/lion 2 final.jpg", "lion 2 final"),
        ] {
            assert_eq!(shot_name(path), name, "{path}");
        }
    }

    #[test]
    fn versions_need_the_same_camera_second_and_number_and_come_before_look_alikes() {
        let (z5, z5ii) = ("NIKON Z 5", "NIKON Z5_2");
        let candidates = [
            photo(1, "/raw/DSC_0044.NEF", "2026-12-05 16-34-36", z5),
            // A crop: its picture is another one, the shot is the same.
            photo(2, "/out/DSC_0044_crop.jpg", "2026-12-05 16-34-36", z5),
            // The next frame of a burst, the other camera, a later shot.
            photo(3, "/raw/DSC_0045.NEF", "2026-12-05 16-34-36", z5),
            photo(4, "/raw/DSC_0044.JPG", "2026-12-05 16-34-36", z5ii),
            photo(5, "/old/DSC_0044.JPG", "2025-01-01 10-00-00", z5),
            // Renamed and stripped of its metadata: found by its picture.
            photo(6, "/web/lion.jpg", "", ""),
        ];
        let (shot, other) = (print(&scene(1.0)), print(&scene(2.3)));
        let prints = [shot, other, other, other, None, shot];
        let prints = prints.map(Some);
        let found = rank(&candidates, &prints, 1);
        assert_eq!((found.versions, found.look_alikes), (vec![1, 2], vec![6]));
        // Photo 5's thumbnail has no structure: compared, nothing missing.
        assert_eq!((found.no_thumbnail, found.uncompared), (false, 0));
        // Without thumbnails the versions are still found.
        let found = rank(&candidates, &[None; 6], 1);
        assert_eq!((found.versions, found.look_alikes), (vec![1, 2], vec![]));
        assert!(found.no_thumbnail);
        assert_eq!(rank(&candidates, &prints, 99), Similar::default());
    }

    #[test]
    fn a_tone_edit_looks_alike_and_another_scene_does_not() {
        let original = scene(1.0);
        let mut edited = original.clone();
        for pixel in edited.pixels_mut() {
            let value = f32::from(pixel[0]) / 255.0;
            pixel[0] = (value.powf(0.6) * 200.0 + 30.0) as u8;
        }
        let original = print(&original).unwrap();
        assert!(original.distance(&print(&edited).unwrap()) <= LOOK_ALIKE);
        assert!(original.distance(&print(&scene(2.3)).unwrap()) > LOOK_ALIKE);
        assert_eq!(
            print(&image::GrayImage::from_pixel(90, 60, image::Luma([4]))),
            None
        );
    }
}
