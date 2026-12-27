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
    /// The photos shown are read again after a [`StreamEvent::PhotosChanged`],
    /// which already dealt with a stream that is not on screen.
    ChangeRefreshed,
    /// Photos changed in the library.
    PhotosChanged {
        ids: &'a HashSet<i64>,
        effect: StreamEffect,
        /// Reads a photo's saved row.
        record: &'a dyn Fn(i64) -> Option<Photo>,
    },
}

/// What a change to some photos can do to the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StreamEffect {
    /// The same photos in the same order.
    Values,
    /// These photos left it; nothing else moved.
    Gone,
    /// Photos can join, leave or move.
    Order,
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
    ///
    /// Returns the photos of a stream dropped only because their order may be
    /// another one now: they can be put in order again without a reload.
    pub(super) fn after(&self, event: &StreamEvent, shown: bool) -> Vec<PhotoObject> {
        let (keep, reorder) = match event {
            StreamEvent::Browsed => (true, false),
            StreamEvent::Reloaded => (false, false),
            StreamEvent::ChangeRefreshed => (!shown, false),
            StreamEvent::PhotosChanged { .. } if shown => (true, false),
            // One being prepared may hold the old values.
            StreamEvent::PhotosChanged { .. } if !self.is_kept() => (false, false),
            StreamEvent::PhotosChanged { ids, effect, .. }
                if *effect == StreamEffect::Gone && !self.in_pair_folder(ids) =>
            {
                self.remove(ids);
                (true, false)
            }
            StreamEvent::PhotosChanged {
                ids,
                effect,
                record,
            } => {
                let updated = ids.len() <= UPDATE_LIMIT && self.update(ids, record);
                let ordered = *effect == StreamEffect::Values;
                (updated && ordered, updated && !ordered)
            }
        };
        let photos = if reorder {
            self.photos_where(|_| true)
        } else {
            Vec::new()
        };
        if !keep {
            self.set(None);
        }
        photos
    }

    /// Whether one of these photos is in a folder with RAW+JPEG pairs, where
    /// losing one can bring its hidden partner into the stream.
    fn in_pair_folder(&self, ids: &HashSet<i64>) -> bool {
        self.kept.borrow().as_ref().is_some_and(|kept| {
            !kept.pair_folders.is_empty()
                && kept.photos.iter().any(|photo| {
                    ids.contains(&photo.id_direct())
                        && kept.pair_folders.contains(&photo.folder_id())
                })
        })
    }

    fn remove(&self, ids: &HashSet<i64>) {
        let mut kept = self.kept.borrow_mut();
        let Some(kept) = kept.as_mut() else { return };
        let mut removed = 0;
        kept.ranges.retain_mut(|range| {
            let start = range.start - removed;
            removed += kept.photos[range.start..range.end]
                .iter()
                .filter(|photo| ids.contains(&photo.id_direct()))
                .count();
            (range.start, range.end) = (start, range.end - removed);
            range.start < range.end
        });
        kept.photos
            .retain(|photo| !ids.contains(&photo.id_direct()));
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
        use StreamEffect::*;
        let many = (2..=UPDATE_LIMIT as i64 + 2).collect::<Vec<_>>();
        // Changed photos, effect, shown; then: kept, to put in order again,
        // the kept photo 2's rating.
        let cases: [(&[i64], StreamEffect, bool, bool, bool, i32); 7] = [
            (&[2], Values, false, true, false, 4),
            (&[2], Order, false, false, true, 4),
            // No longer in the library.
            (&[1], Values, false, false, false, 0),
            (&many, Values, false, false, false, 0),
            (&many, Order, false, false, false, 0),
            // Not in the stream (a hidden format): nothing to update.
            (&[9], Values, false, true, false, 0),
            // The gallery's own objects were already updated.
            (&[2], Order, true, true, false, 0),
        ];
        for (index, (ids, effect, shown, kept, reorder, rating)) in cases.into_iter().enumerate() {
            let objects = [photo(1, 0), photo(2, 0)].map(|photo| PhotoObject::from_photo(&photo));
            let stream = KeptFolderStream::default();
            stream.keep(stream_of(&objects));
            let photos = stream.after(
                &StreamEvent::PhotosChanged {
                    ids: &ids.iter().copied().collect(),
                    effect,
                    record: &|id| (id == 2).then(|| photo(2, 4)),
                },
                shown,
            );
            assert_eq!(stream.is_kept(), kept, "case {index}");
            assert_eq!(!photos.is_empty(), reorder, "case {index}");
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

    #[test]
    fn photos_leave_the_kept_stream_with_their_empty_sections() {
        let gone = |pair_folders: &[i64]| {
            let stream = KeptFolderStream::default();
            let section = |start, end, folder_id| GroupRange {
                start,
                end,
                label: String::new(),
                folder_id,
            };
            let photos = [1, 2, 3, 4, 5].map(|id| {
                let mut photo = photo(id, 0);
                photo.folder_id = Some(if id < 3 { 1 } else { id });
                PhotoObject::from_photo(&photo)
            });
            stream.keep(Kept {
                photos: photos.to_vec(),
                ranges: vec![
                    section(0, 2, 1),
                    section(2, 3, 3),
                    section(3, 4, 4),
                    section(4, 5, 5),
                ],
                pair_folders: pair_folders.iter().copied().collect(),
            });
            let reorder = stream.after(
                &StreamEvent::PhotosChanged {
                    ids: &HashSet::from([1, 3]),
                    effect: StreamEffect::Gone,
                    record: &|id| Some(photo(id, 0)),
                },
                false,
            );
            (stream, reorder.len())
        };

        let (stream, reorder) = gone(&[5]);
        let kept = stream.stream().unwrap();
        assert_eq!(reorder, 0);
        assert_eq!(
            kept.photos
                .iter()
                .map(|photo| photo.id())
                .collect::<Vec<_>>(),
            [2, 4, 5]
        );
        assert_eq!(
            kept.ranges
                .iter()
                .map(|r| (r.start, r.end, r.folder_id))
                .collect::<Vec<_>>(),
            [(0, 1, 1), (1, 2, 4), (2, 3, 5)],
        );
        // A hidden RAW or JPEG partner may have to appear: ask the library.
        let (stream, reorder) = gone(&[1]);
        assert!(!stream.is_kept() && reorder == 5);
    }
}
