//! Files choice: one of the toolbar's file filters (Online, Offline, Missing,
//! Corrupt, Duplicates). Unlike a star rating it is not stored and SQL cannot
//! express it; it is checked on the loaded photos.
//!
//! The deep part is the table ([`FilesChoice::row`]) and the check
//! ([`FilesChoice::keeps`]): every fact about a choice lives here, and the
//! toolbar menu, the filter panel's Files menu, the photo list, Smart Album
//! capture and the availability refresh all read it. A new choice is one
//! variant, one row and one check arm; the compiler finds the rest.

use crate::source::original_probe::{OriginalBatch, OriginalProbe};

/// One Files choice. See the module comment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilesChoice {
    /// The photo's imported source (its folder) is reachable.
    Online,
    /// The photo's imported source is not reachable.
    Offline,
    /// The original file is gone while its imported source is reachable
    /// (the gallery's Missing badge; an offline source is Offline instead).
    Missing,
    /// A local JPEG the decoder confirms broken (the gallery's corrupt badge).
    Corrupt,
    /// Another file in the list holds the same picture.
    Duplicates,
}

/// Everything the UI and the Smart Album notice know about one choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilesChoiceRow {
    /// The saved spelling (the toolbar setting, the panel chip).
    pub key: &'static str,
    /// The toolbar menu's label.
    pub toolbar_label: &'static str,
    /// The filter panel's label, also used by the Smart Album "left out" notice.
    pub name: &'static str,
    /// The toolbar button's tooltip while this choice is active.
    pub tooltip: &'static str,
    /// The toolbar button's icon while this choice is active.
    pub icon: &'static str,
    /// Whether a source availability change must rebuild the photo list.
    pub follows_availability: bool,
}

impl FilesChoice {
    /// Every choice, in the filter panel's order.
    pub const ALL: [Self; 5] = [
        Self::Online,
        Self::Offline,
        Self::Missing,
        Self::Corrupt,
        Self::Duplicates,
    ];

    /// Every choice, in the toolbar menu's order (as the menu has always
    /// listed them; the test keeps it a reordering of [`Self::ALL`]).
    pub const TOOLBAR_ORDER: [Self; 5] = [
        Self::Corrupt,
        Self::Offline,
        Self::Missing,
        Self::Online,
        Self::Duplicates,
    ];

    /// The table: one row per choice.
    pub const fn row(self) -> FilesChoiceRow {
        match self {
            Self::Online => FilesChoiceRow {
                key: "online",
                toolbar_label: "Online",
                name: "Online",
                tooltip: "Filter: Online photos",
                icon: crate::toolbar_action::icons::RATED,
                follows_availability: true,
            },
            Self::Offline => FilesChoiceRow {
                key: "offline",
                toolbar_label: "Offline",
                name: "Offline",
                tooltip: "Filter: Offline photos",
                icon: crate::toolbar_action::icons::RATED,
                follows_availability: true,
            },
            Self::Missing => FilesChoiceRow {
                key: "missing",
                toolbar_label: "Missing",
                name: "Missing",
                tooltip: "Filter: Missing originals",
                icon: crate::toolbar_action::icons::MISSING,
                follows_availability: true,
            },
            Self::Corrupt => FilesChoiceRow {
                key: "corrupt",
                toolbar_label: "Corrupt",
                name: "Corrupt photos",
                tooltip: "Filter: Corrupt photos",
                icon: crate::toolbar_action::icons::CORRUPT,
                follows_availability: false,
            },
            Self::Duplicates => FilesChoiceRow {
                key: "duplicates",
                toolbar_label: "Duplicates",
                name: "Duplicate files",
                tooltip: "Filter: Duplicates (the same picture saved again)",
                icon: crate::toolbar_action::icons::DUPLICATES,
                follows_availability: false,
            },
        }
    }

    /// The saved spelling.
    pub const fn key(self) -> &'static str {
        self.row().key
    }

    /// The choice saved as `key`, if `key` names one.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == key)
    }

    /// Whether `photo` stays in the list under this choice. Runs on the
    /// photo list's worker thread: Missing and Corrupt touch the disk
    /// (Missing for at most the original probe's stall limit).
    #[cfg(test)]
    pub fn keeps(self, photo: &super::Photo) -> bool {
        self.keeps_with(photo, &mut OriginalProbe::shared().batch())
    }

    /// Keep the photos this choice keeps. Missing reads each folder's file
    /// list once (`OriginalBatch`) instead of checking every file.
    /// Returns the sets of copies and how many photos could not be checked
    /// (Duplicates only; an availability is an answer in itself).
    pub fn retain(self, photos: &mut Vec<super::Photo>) -> crate::duplicate_files::Found {
        let started = std::time::Instant::now();
        let before = photos.len();
        let found = if self == Self::Duplicates {
            crate::duplicate_files::retain(photos)
        } else {
            let mut batch = OriginalProbe::shared().batch();
            photos.retain(|photo| self.keeps_with(photo, &mut batch));
            Default::default()
        };
        crate::source::original_probe::trace(|| {
            format!(
                "files_check choice={} photos={before} kept={} elapsed_ms={}",
                self.key(),
                photos.len(),
                started.elapsed().as_millis()
            )
        });
        found
    }

    fn keeps_with(self, photo: &super::Photo, batch: &mut OriginalBatch) -> bool {
        use crate::source::availability::Availability;
        match self {
            Self::Online => crate::source::folder_available(photo.folder_id),
            Self::Offline => !crate::source::folder_available(photo.folder_id),
            // The Missing badge's rule (`grid/tile.rs`): only a photo whose
            // imported source is reachable can be missing; an offline one
            // keeps "!" and its original is never probed. The check goes
            // through the shared original probe, so a hung share gives no
            // answer (not Missing) instead of holding up the photo list.
            // Missing beats Corrupt (`source::availability`), so its corrupt
            // fact is not read.
            Self::Missing => {
                let reachable = crate::source::folder_available(photo.folder_id);
                let missing = reachable
                    && !photo.path.is_empty()
                    && batch.check(&photo.path, photo.folder_id.unwrap_or_default()) == Some(false);
                Availability::decide(reachable, missing, false) == Availability::Missing
            }
            // The corrupt check opens the file, so a missing or offline
            // original is never counted as corrupt; it is not probed again.
            Self::Corrupt => {
                Availability::decide(
                    crate::source::folder_available(photo.folder_id),
                    false,
                    crate::photo_object::confirmed_corrupt_local_jpeg(
                        &photo.path,
                        photo.width,
                        photo.height,
                    ),
                ) == Availability::Corrupt
            }
            // A question about the whole list, not one photo: see `retain`.
            Self::Duplicates => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use FilesChoice::*;

    #[test]
    fn every_files_choice_has_one_row_with_its_key_labels_icon_and_refresh() {
        assert_eq!(
            FilesChoice::ALL,
            [Online, Offline, Missing, Corrupt, Duplicates]
        );
        // The toolbar's own order still offers every choice exactly once.
        let mut toolbar = FilesChoice::TOOLBAR_ORDER.to_vec();
        toolbar.sort_by_key(|choice| FilesChoice::ALL.iter().position(|c| c == choice));
        assert_eq!(toolbar, FilesChoice::ALL);
        for (choice, key, toolbar_label, name, tooltip, icon, follows_availability) in [
            (
                Online,
                "online",
                "Online",
                "Online",
                "Filter: Online photos",
                "starred-symbolic",
                true,
            ),
            (
                Offline,
                "offline",
                "Offline",
                "Offline",
                "Filter: Offline photos",
                "starred-symbolic",
                true,
            ),
            (
                Missing,
                "missing",
                "Missing",
                "Missing",
                "Filter: Missing originals",
                "pic-photo-missing-symbolic",
                true,
            ),
            (
                Corrupt,
                "corrupt",
                "Corrupt",
                "Corrupt photos",
                "Filter: Corrupt photos",
                "dialog-warning-symbolic",
                false,
            ),
            (
                Duplicates,
                "duplicates",
                "Duplicates",
                "Duplicate files",
                "Filter: Duplicates (the same picture saved again)",
                "edit-copy-symbolic",
                false,
            ),
        ] {
            let row = choice.row();
            assert_eq!(row.key, key, "{choice:?}");
            assert_eq!(row.toolbar_label, toolbar_label, "{choice:?}");
            assert_eq!(row.name, name, "{choice:?}");
            assert_eq!(row.tooltip, tooltip, "{choice:?}");
            assert_eq!(row.icon, icon, "{choice:?}");
            assert_eq!(row.follows_availability, follows_availability, "{choice:?}");
            assert_eq!(FilesChoice::from_key(key), Some(choice));
        }
        assert_eq!(FilesChoice::from_key("3"), None);
        assert_eq!(FilesChoice::from_key(""), None);
    }

    #[test]
    fn missing_asks_the_shared_original_probe_and_skips_a_stalled_folder() {
        // A folder id no other test uses; its source counts as reachable.
        let folder = 9_049_001;
        let gone =
            std::env::temp_dir().join(format!("pic-missing-probe-{}/gone.jpg", std::process::id()));
        let photo = super::super::Photo {
            path: gone.to_string_lossy().into_owned(),
            folder_id: Some(folder),
            ..Default::default()
        };
        assert!(Missing.keeps(&photo));
        // A share that hung for the badge probe is not checked by the filter
        // either: no answer means not shown as Missing.
        crate::source::original_probe::OriginalProbe::shared().mark_stalled(folder);
        assert!(!Missing.keeps(&photo));
    }
}
