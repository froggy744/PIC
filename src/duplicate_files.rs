//! **Duplicate files**: photos that hold exactly the same picture.
//!
//! Stricter than [`crate::similar`] on purpose: a saved version is the
//! photographer's work, a duplicate is the same picture saved again. So a
//! match is proven by reading both files in full. A JPEG exported twice
//! differs only in the time written into it, so a JPEG is compared without
//! its embedded text (EXIF, XMP, IPTC, comments; see [`picture_hash`]); any
//! other file is compared byte for byte.
//!
//! One file listed twice (through a symbolic or hard link) is not a duplicate
//! of itself: deleting "the other one" could delete the only copy.
//!
//! Files on PIC's own network shares (`smb://`, `nfs://`) are compared with
//! each other but never with local files: a backup is meant to match, and a
//! share that is also mounted locally would list one file as two.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use anyhow::{ensure, Result};
use rayon::prelude::*;
use rusqlite::Connection;

use crate::db::Photo;

/// Read from each end of a file before reading it all.
const SAMPLE: usize = 64 * 1024;
/// Read from the end of a JPEG, where there is only picture.
const JPEG_SAMPLE: usize = 4 * 1024;

/// What one file is. An unchanged file keeps its content hash.
#[derive(Clone, PartialEq, Eq, Hash)]
enum FileState {
    Local {
        device: u64,
        inode: u64,
        length: u64,
        modified: (i64, i64),
    },
    /// As the catalogue last saw it; asking the share again is slow.
    Shared {
        path: String,
        length: u64,
        modified: Option<i64>,
    },
}

impl FileState {
    fn of(photo: &Photo) -> Option<Self> {
        if shared(photo) {
            return Some(Self::Shared {
                path: photo.path.clone(),
                length: photo.size_bytes?.try_into().ok()?,
                modified: photo.mtime,
            });
        }
        let metadata = std::fs::metadata(&photo.path).ok()?;
        Some(Self::Local {
            device: metadata.dev(),
            inode: metadata.ino(),
            length: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        })
    }

    fn length(&self) -> u64 {
        match self {
            Self::Local { length, .. } | Self::Shared { length, .. } => *length,
        }
    }

    /// Two entries with the same one are one file.
    fn identity(&self) -> (u64, u64, &str) {
        match self {
            Self::Local { device, inode, .. } => (*device, *inode, ""),
            Self::Shared { path, .. } => (0, 0, path),
        }
    }
}

fn shared(photo: &Photo) -> bool {
    photo.path.contains("://")
}

struct Entry {
    index: usize,
    path: String,
    jpeg: bool,
    state: FileState,
}

/// What [`retain`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The photos with one picture, a set for each picture (two or more).
    pub sets: Vec<Vec<i64>>,
    /// How many photos could not be checked (offline or unreadable).
    pub unchecked: usize,
}

/// Keep only the photos whose picture is in another file among `photos` too.
/// Reads files: call it off the GTK thread.
pub fn retain(photos: &mut Vec<Photo>) -> Found {
    let unchecked = AtomicUsize::new(0);
    let copies = crate::background_compute::run(|| copies(photos, &unchecked));
    let sets = copies
        .iter()
        .map(|set| set.iter().map(|index| photos[*index].id).collect())
        .collect();
    let copies = copies.into_iter().flatten().collect::<HashSet<_>>();
    let mut index = 0;
    photos.retain(|_| {
        index += 1;
        copies.contains(&(index - 1))
    });
    Found {
        sets,
        unchecked: unchecked.into_inner(),
    }
}

/// One file of a set, in the order [`rank`] gives them: the best to keep
/// first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Copy {
    pub id: i64,
    /// Holds something the best one does not: its own edits, or a place in
    /// another album. Never an extra copy.
    pub own_work: bool,
}

/// `sets` with the copy to keep first: the one the photographer worked with
/// (edited, a favourite, rated, in an album), otherwise the oldest file.
pub fn rank(
    connection: &Connection,
    photos: &[Photo],
    sets: &[Vec<i64>],
) -> Result<Vec<Vec<Copy>>> {
    let mut albums = HashMap::<i64, HashSet<i64>>::new();
    let mut statement = connection.prepare("SELECT photo_id, album_id FROM album_photos")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        albums.entry(row.get(0)?).or_default().insert(row.get(1)?);
    }
    let none = HashSet::new();
    let albums = |id: i64| albums.get(&id).unwrap_or(&none);
    let by_id = photos
        .iter()
        .map(|photo| (photo.id, photo))
        .collect::<HashMap<_, _>>();
    let edited = |photo: &Photo| {
        crate::edit::export_batch::recipe_is_edited(&photo.edit_recipe, &photo.path)
    };
    Ok(sets
        .iter()
        .map(|set| {
            let mut set = set
                .iter()
                .filter_map(|id| by_id.get(id).copied())
                .collect::<Vec<_>>();
            set.sort_by_key(|photo| {
                (
                    std::cmp::Reverse((
                        edited(photo),
                        photo.favorite,
                        photo.rating,
                        albums(photo.id).len(),
                    )),
                    photo.mtime.unwrap_or(i64::MAX),
                    // `a.jpg` before `a-2.jpg`.
                    photo.path.len(),
                    &photo.path,
                )
            });
            let kept = set.first().map_or(&none, |photo| albums(photo.id));
            set.iter()
                .map(|photo| Copy {
                    id: photo.id,
                    own_work: edited(photo) || !albums(photo.id).is_subset(kept),
                })
                .collect()
        })
        .collect())
}

/// The copies that can go while every set keeps at least one file that is
/// still `there`: a photo removed since the search must not count as the one
/// that stays.
pub fn extras(sets: &[Vec<Copy>], there: impl Fn(i64) -> bool) -> Vec<i64> {
    sets.iter()
        .flat_map(|set| set.iter().filter(|copy| there(copy.id)).skip(1))
        .filter(|copy| !copy.own_work)
        .map(|copy| copy.id)
        .collect()
}

/// The positions in `photos` that have a copy, a set for each picture.
fn copies(photos: &[Photo], unchecked: &AtomicUsize) -> Vec<Vec<usize>> {
    // Cheapest question first, so nearly every file is ruled out unread: only
    // files of one size, or JPEGs of one shot at one pixel size, can match.
    let reachable = photos.iter().enumerate().filter(|(_, photo)| {
        let reachable = crate::source::folder_available(photo.folder_id);
        if !reachable {
            unchecked.fetch_add(1, Ordering::Relaxed);
        }
        reachable
    });
    let reachable = reachable.collect::<Vec<_>>();
    let same_size = groups(reachable.iter().filter_map(|(index, photo)| {
        let size = photo.size_bytes.filter(|size| *size > 0)?;
        Some(((shared(photo), size), *index))
    }));
    let same_shot = groups(reachable.iter().filter_map(|(index, photo)| {
        let shot = (photo.taken_at.as_ref()?, photo.camera.as_ref()?);
        let pixels = (photo.width?, photo.height?);
        is_jpeg(photo).then_some(((shared(photo), shot, pixels), *index))
    }));
    let mut candidates = same_size
        .into_iter()
        .chain(same_shot)
        .flatten()
        .collect::<Vec<_>>();
    candidates.sort_unstable();
    candidates.dedup();
    let entries = candidates
        .into_par_iter()
        .filter_map(|index| {
            let state = FileState::of(&photos[index]);
            if state.is_none() {
                unchecked.fetch_add(1, Ordering::Relaxed);
            }
            Some(Entry {
                index,
                path: photos[index].path.clone(),
                jpeg: is_jpeg(&photos[index]),
                state: state?,
            })
        })
        .collect::<Vec<_>>();
    let mut seen = HashSet::new();
    let once = entries
        .iter()
        .map(|entry| seen.insert(entry.state.identity()))
        .collect::<Vec<_>>();
    let entries = entries
        .into_iter()
        .zip(once)
        .filter_map(|(entry, once)| once.then_some(entry))
        .collect();
    let sampled = matching(entries, unchecked, sample_hash);
    matching(
        sampled.into_iter().flatten().collect(),
        unchecked,
        content_hash,
    )
    .into_iter()
    .map(|set| set.into_iter().map(|entry| entry.index).collect())
    .collect()
}

fn is_jpeg(photo: &Photo) -> bool {
    crate::image_format::uses(&photo.path, crate::image_format::DecoderKind::TurboJpeg)
}

/// The sets of entries of one kind that share their `hash`. A
/// file that cannot be read matches nothing and is counted.
fn matching(
    entries: Vec<Entry>,
    unchecked: &AtomicUsize,
    hash: impl Fn(&Entry) -> Result<blake3::Hash> + Sync,
) -> Vec<Vec<Entry>> {
    let keys = entries
        .par_iter()
        .map(|entry| match hash(entry) {
            Ok(hash) => {
                let shared = matches!(entry.state, FileState::Shared { .. });
                Some((shared, entry.jpeg, hash))
            }
            Err(_) => {
                unchecked.fetch_add(1, Ordering::Relaxed);
                None
            }
        })
        .collect::<Vec<_>>();
    groups(
        keys.into_iter()
            .zip(entries)
            .filter_map(|(key, entry)| Some((key?, entry))),
    )
}

/// The items whose key occurs more than once, by key.
fn groups<K: Eq + Hash, T>(items: impl Iterator<Item = (K, T)>) -> Vec<Vec<T>> {
    let mut by_key = HashMap::<K, Vec<T>>::new();
    for (key, item) in items {
        by_key.entry(key).or_default().push(item);
    }
    by_key
        .into_values()
        .filter(|items| items.len() > 1)
        .collect()
}

fn sample_hash(entry: &Entry) -> Result<blake3::Hash> {
    let end = |length: usize| {
        let offset = entry.state.length().saturating_sub(length as u64);
        crate::source::read_range(&entry.path, offset, length)
    };
    if entry.jpeg {
        return Ok(blake3::hash(&end(JPEG_SAMPLE)?));
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(&crate::source::read_range(&entry.path, 0, SAMPLE)?);
    hasher.update(&end(SAMPLE)?);
    Ok(hasher.finalize())
}

/// How much of a large file is read at once.
const PART: usize = 8 * 1024 * 1024;

/// The whole file's hash, remembered for the session while it is unchanged.
fn content_hash(entry: &Entry) -> Result<blake3::Hash> {
    static KNOWN: Mutex<Option<HashMap<FileState, blake3::Hash>>> = Mutex::new(None);
    let lock = || {
        KNOWN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    };
    if let Some(hash) = lock().as_ref().and_then(|known| known.get(&entry.state)) {
        return Ok(*hash);
    }
    if entry.state.length() > PART as u64 && !entry.jpeg {
        let hash = hash_in_parts(&entry.path, entry.state.length())?;
        lock()
            .get_or_insert_with(HashMap::new)
            .insert(entry.state.clone(), hash);
        return Ok(hash);
    }
    let bytes = crate::source::read(&entry.path)?;
    ensure!(
        bytes.len() as u64 == entry.state.length(),
        "the file changed while it was read"
    );
    let hash = entry
        .jpeg
        .then(|| picture_hash(&bytes))
        .flatten()
        .unwrap_or_else(|| blake3::hash(&bytes));
    lock()
        .get_or_insert_with(HashMap::new)
        .insert(entry.state.clone(), hash);
    Ok(hash)
}

/// A large file's hash, a part at a time: a video can be larger than the
/// memory.
fn hash_in_parts(path: &str, length: u64) -> Result<blake3::Hash> {
    let mut hasher = blake3::Hasher::new();
    let mut at = 0;
    while at < length {
        let bytes = crate::source::read_range(path, at, PART.min((length - at) as usize))?;
        ensure!(!bytes.is_empty(), "the file changed while it was read");
        at += bytes.len() as u64;
        hasher.update(&bytes);
    }
    Ok(hasher.finalize())
}

/// A JPEG's hash without its embedded text: every segment and all picture
/// data except the application segments that only describe the picture. What
/// changes how it looks is kept: the colour profile, Adobe's colour transform
/// and the orientation. `None` when the segments cannot be followed.
fn picture_hash(bytes: &[u8]) -> Option<blake3::Hash> {
    const START_OF_SCAN: u8 = 0xda;
    let mut hasher = blake3::Hasher::new();
    let mut position = 2;
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    loop {
        let [0xff, marker, high, low] = *bytes.get(position..position + 4)? else {
            return None;
        };
        if marker == START_OF_SCAN {
            hasher.update(&bytes[position..]);
            break;
        }
        let end = position + 2 + usize::from(u16::from_be_bytes([high, low]));
        let segment = bytes.get(position..end)?;
        let describes = match marker {
            0xe2 => !segment[4..].starts_with(b"ICC_PROFILE"),
            0xee => false,
            0xe0..=0xef | 0xfe => true,
            _ => false,
        };
        if !describes {
            hasher.update(segment);
        }
        position = end;
    }
    let orientation = exif::Reader::new()
        .read_from_container(&mut std::io::Cursor::new(bytes))
        .ok()
        .and_then(|data| {
            data.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?
                .value
                .get_uint(0)
        })
        .unwrap_or(1);
    hasher.update(&orientation.to_le_bytes());
    Some(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_file_with_the_same_content_is_a_duplicate() {
        let folder = std::env::temp_dir().join(format!("pic-duplicates-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // Larger than both samples, so the middle is only seen in full.
        let content = vec![7_u8; 300 * 1024];
        let mut middle = content.clone();
        middle[150 * 1024] = 8;
        let write = |name: &str, bytes: &[u8]| std::fs::write(folder.join(name), bytes).unwrap();
        write("a.png", &content);
        write("copy of a.png", &content);
        write("damaged a.png", &middle);
        write("other.png", &[1; 10]);
        write("linked.png", &[2; 20]);
        std::os::unix::fs::symlink(folder.join("linked.png"), folder.join("link.png")).unwrap();
        let mut photos = [
            ("a.png", 300 * 1024),
            ("copy of a.png", 300 * 1024),
            ("damaged a.png", 300 * 1024),
            ("gone.png", 300 * 1024),
            ("other.png", 10),
            ("linked.png", 20),
            ("link.png", 20),
        ]
        .map(|(name, size)| Photo {
            path: folder.join(name).to_string_lossy().into_owned(),
            size_bytes: Some(size),
            ..Default::default()
        })
        .to_vec();
        // Only the file that is gone could not be checked.
        for (photo, id) in photos.iter_mut().zip(1..) {
            photo.id = id;
        }
        let found = retain(&mut photos);
        assert_eq!((found.sets, found.unchecked), (vec![vec![1, 2]], 1));
        let names = photos
            .iter()
            .map(|photo| crate::source::filename(&photo.path))
            .collect::<Vec<_>>();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(names, ["a.png", "copy of a.png"]);
    }

    #[test]
    fn extra_copies_leave_the_one_worked_with_and_never_the_last() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE album_photos (album_id INTEGER, photo_id INTEGER);
                 INSERT INTO album_photos VALUES (1, 5), (1, 6), (2, 6), (3, 7);",
            )
            .unwrap();
        let photo = |id, path: &str, mtime| Photo {
            id,
            path: path.into(),
            mtime: Some(mtime),
            ..Default::default()
        };
        let mut photos = vec![
            // The oldest stays, then the shortest name.
            photo(1, "/a-2.jpg", 20),
            photo(2, "/a-3.jpg", 10),
            photo(3, "/a.jpg", 10),
            // The rated one stays though it is newer.
            photo(4, "/b.jpg", 10),
            photo(5, "/b-2.jpg", 20),
            // Album 3 has only the second one: that one stays as well.
            photo(6, "/c.jpg", 10),
            photo(7, "/c-2.jpg", 20),
            // Both edited: two pieces of work.
            photo(8, "/d.jpg", 10),
            photo(9, "/d-2.jpg", 20),
        ];
        photos[4].rating = 3;
        let mut recipe = crate::edit::EditRecipe::default();
        recipe.exposure = 1.0;
        for index in [7, 8] {
            photos[index].edit_recipe = recipe.encode();
        }
        let sets = [vec![1, 2, 3], vec![4, 5], vec![6, 7], vec![8, 9]];
        let sets = rank(&connection, &photos, &sets).unwrap();
        assert_eq!(extras(&sets, |_| true), [2, 1, 4]);
        // The file to keep was deleted meanwhile: the next one stays.
        assert_eq!(extras(&sets, |id| id != 3 && id != 5), [1]);
    }

    #[test]
    fn a_large_file_is_hashed_in_parts_to_the_same_hash() {
        let file = std::env::temp_dir().join(format!("pic-hash-parts-{}", std::process::id()));
        let bytes: Vec<u8> = (0..PART + 1000).map(|at| (at % 251) as u8).collect();
        std::fs::write(&file, &bytes).unwrap();
        let path = file.to_str().unwrap();
        let length = bytes.len() as u64;
        assert_eq!(hash_in_parts(path, length).unwrap(), blake3::hash(&bytes));
        assert!(hash_in_parts(path, length + 1).is_err());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_jpeg_exported_again_is_the_same_picture_and_an_edited_one_is_not() {
        // SOI, an EXIF or other segment, a quantisation table, scan, EOI.
        let jpeg = |marker: u8, text: &[u8], scan: u8| {
            let mut bytes = vec![0xff, 0xd8, 0xff, marker, 0, text.len() as u8 + 2];
            bytes.extend_from_slice(text);
            bytes.extend_from_slice(&[0xff, 0xdb, 0, 3, 9, 0xff, 0xda, 0, 2, scan, 0xff, 0xd9]);
            picture_hash(&bytes).unwrap()
        };
        let first = jpeg(0xe1, b"exported 08:03:34", 5);
        assert_eq!(first, jpeg(0xe1, b"exported again at 08:04:57", 5));
        assert_ne!(first, jpeg(0xe1, b"exported 08:03:34", 6));
        let profile = jpeg(0xe2, b"ICC_PROFILE sRGB", 5);
        assert_ne!(profile, jpeg(0xe2, b"ICC_PROFILE P3", 5));
        assert_eq!(picture_hash(b"not a jpeg"), None);
    }
}
