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

/// Keep only the photos whose picture is in another file among `photos` too.
/// Returns how many photos could not be checked (offline or unreadable).
/// Reads files: call it off the GTK thread.
pub fn retain(photos: &mut Vec<Photo>) -> usize {
    let unchecked = AtomicUsize::new(0);
    let copies = crate::background_compute::run(|| copies(photos, &unchecked));
    let mut index = 0;
    photos.retain(|_| {
        index += 1;
        copies.contains(&(index - 1))
    });
    unchecked.into_inner()
}

/// The positions in `photos` that have a copy.
fn copies(photos: &[Photo], unchecked: &AtomicUsize) -> HashSet<usize> {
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
    let mut candidates = same_size;
    candidates.extend(same_shot);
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
    matching(sampled, unchecked, content_hash)
        .into_iter()
        .map(|entry| entry.index)
        .collect()
}

fn is_jpeg(photo: &Photo) -> bool {
    crate::image_format::uses(&photo.path, crate::image_format::DecoderKind::TurboJpeg)
}

/// The entries that share their `hash` with another one of the same kind. A
/// file that cannot be read matches nothing and is counted.
fn matching(
    entries: Vec<Entry>,
    unchecked: &AtomicUsize,
    hash: impl Fn(&Entry) -> Result<blake3::Hash> + Sync,
) -> Vec<Entry> {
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
    let keep = groups(
        keys.into_iter()
            .enumerate()
            .filter_map(|(position, key)| Some((key?, position))),
    )
    .into_iter()
    .collect::<HashSet<_>>();
    entries
        .into_iter()
        .enumerate()
        .filter(|(position, _)| keep.contains(position))
        .map(|(_, entry)| entry)
        .collect()
}

/// The items whose key occurs more than once.
fn groups<K: Eq + Hash>(items: impl Iterator<Item = (K, usize)>) -> Vec<usize> {
    let mut by_key = HashMap::<K, Vec<usize>>::new();
    for (key, item) in items {
        by_key.entry(key).or_default().push(item);
    }
    by_key
        .into_values()
        .filter(|items| items.len() > 1)
        .flatten()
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
        assert_eq!(retain(&mut photos), 1);
        let names = photos
            .iter()
            .map(|photo| crate::source::filename(&photo.path))
            .collect::<Vec<_>>();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(names, ["a.png", "copy of a.png"]);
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
