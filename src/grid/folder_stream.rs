//! Kept Folder stream: the fully built Folder stream (photo objects and
//! folder sections) kept while other photos are shown, so returning to a
//! folder needs no rebuild of the whole library.
//!
//! Callers say what happened ([`StreamEvent`]); the one rule for keeping,
//! updating or dropping the stream is here.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use super::GroupRange;
use crate::db::Photo;
use crate::photo_object::PhotoObject;

/// More changed photos than this are not read again one by one; the stream is
/// rebuilt on the next visit.
const UPDATE_LIMIT: usize = 500;

/// What happened since the stream was built.
pub(crate) enum StreamEvent<'a> {
    /// Other photos are shown (a view switch or a typed search). No photo,
    /// filter or order changed.
    Browsed,
    /// Photos, filters, order or folders may differ: nothing kept is sure to
    /// be right.
    Reloaded,
    /// Photos changed in the library.
    PhotosChanged {
        ids: &'a HashSet<i64>,
        /// The change can add, remove or reorder photos in the stream.
        moved: bool,
        /// Reads a photo's saved row.
        record: &'a dyn Fn(i64) -> Option<Photo>,
    },
}

#[derive(Clone)]
pub(super) struct Kept {
    pub photos: Vec<PhotoObject>,
    pub ranges: Vec<GroupRange>,
    /// Folders whose headers offer the RAW+JPEG toggle.
    pub pair_folders: HashSet<i64>,
}

#[derive(Default)]
pub(super) struct KeptFolderStream {
    kept: RefCell<Option<Kept>>,
    epoch: Cell<u64>,
}

impl KeptFolderStream {
    /// Remember the stream just built.
    pub(super) fn keep(&self, stream: Kept) {
        self.set(Some(stream));
    }

    fn set(&self, stream: Option<Kept>) {
        self.epoch.set(self.epoch.get().wrapping_add(1));
        self.kept.replace(stream);
    }

    pub(super) fn is_kept(&self) -> bool {
        self.kept.borrow().is_some()
    }

    /// Changes whenever a stream is kept or one could no longer be right: a
    /// stream prepared since an older epoch must not be kept.
    pub(super) fn epoch(&self) -> u64 {
        self.epoch.get()
    }

    /// The photos and folder sections to show again.
    pub(super) fn stream(&self) -> Option<Kept> {
        self.kept.borrow().clone()
    }

    /// The kept photos `wanted` picks; none when nothing is kept.
    pub(super) fn photos_where(&self, wanted: impl Fn(&PhotoObject) -> bool) -> Vec<PhotoObject> {
        self.kept.borrow().as_ref().map_or_else(Vec::new, |kept| {
            kept.photos
                .iter()
                .filter(|photo| wanted(photo))
                .cloned()
                .collect()
        })
    }

    /// Keep, update or drop the stream. `shown`: the gallery shows the stream
    /// itself, so its objects already have a changed photo's new values.
    pub(super) fn after(&self, event: &StreamEvent, shown: bool) {
        let keep = match event {
            StreamEvent::Browsed => true,
            StreamEvent::Reloaded => false,
            StreamEvent::PhotosChanged { .. } if shown => true,
            StreamEvent::PhotosChanged { ids, moved, record } => {
                !moved && ids.len() <= UPDATE_LIMIT && self.update(ids, record)
            }
        };
        if !keep {
            self.set(None);
        }
    }

    /// Give the kept objects their saved values: they need not be the objects
    /// shown now. False when one is no longer in the library.
    fn update(&self, ids: &HashSet<i64>, record: &dyn Fn(i64) -> Option<Photo>) -> bool {
        self.photos_where(|photo| ids.contains(&photo.id_direct()))
            .iter()
            .all(|photo| {
                record(photo.id_direct())
                    .map(|record| photo.set_from_photo(&record))
                    .is_some()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(id: i64, rating: i32) -> Photo {
        let mut photo = Photo::default();
        photo.id = id;
        photo.path = format!("/p/{id}.jpg");
        photo.rating = rating;
        photo
    }

    fn stream_of(photos: &[PhotoObject]) -> Kept {
        Kept {
            photos: photos.to_vec(),
            ranges: Vec::new(),
            pair_folders: HashSet::new(),
        }
    }

    #[test]
    fn what_happened_decides_whether_the_stream_is_kept_updated_or_dropped() {
        let many = (2..=UPDATE_LIMIT as i64 + 2).collect::<Vec<_>>();
        // Changed photos, moved, shown; then: kept, the kept photo 2's rating.
        let cases: [(&[i64], bool, bool, bool, i32); 6] = [
            (&[2], false, false, true, 4),
            (&[2], true, false, false, 0),
            // Gone from the library.
            (&[1], false, false, false, 0),
            (&many, false, false, false, 0),
            // Not in the stream (a hidden format): nothing to update.
            (&[9], false, false, true, 0),
            // The gallery's own objects were already updated.
            (&[2], true, true, true, 0),
        ];
        for (index, (ids, moved, shown, kept, rating)) in cases.into_iter().enumerate() {
            let objects = [photo(1, 0), photo(2, 0)].map(|photo| PhotoObject::from_photo(&photo));
            let stream = KeptFolderStream::default();
            stream.keep(stream_of(&objects));
            stream.after(
                &StreamEvent::PhotosChanged {
                    ids: &ids.iter().copied().collect(),
                    moved,
                    record: &|id| (id == 2).then(|| photo(2, 4)),
                },
                shown,
            );
            assert_eq!(stream.is_kept(), kept, "case {index}");
            assert_eq!(objects[1].rating(), rating, "case {index}");
        }

        let stream = KeptFolderStream::default();
        stream.keep(stream_of(&[]));
        let epoch = stream.epoch();
        stream.after(&StreamEvent::Browsed, false);
        assert!(stream.is_kept() && stream.epoch() == epoch);
        stream.after(&StreamEvent::Reloaded, true);
        assert!(!stream.is_kept() && stream.epoch() != epoch);
    }
}
