//! Photo availability: the one decision behind the gallery badge, the Files
//! checks and the viewer.
//!
//! The facts are gathered elsewhere (folder state in `source`, the original
//! file check in `source::original_probe`, the corrupt-JPEG check in
//! `photo_object`); this module only owns the precedence that turns them
//! into what a photo shows: offline, then missing, then corrupt.

/// What a photo shows about its original.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    /// The original is there and readable.
    Present,
    /// The imported source (drive or share) is not reachable.
    Offline,
    /// The source is reachable but the original file is gone.
    Missing,
    /// The original is there but is not a decodable image.
    Corrupt,
}

impl Availability {
    /// The single precedence: an offline source hides everything else (its
    /// files cannot be checked), a missing file cannot be corrupt.
    pub fn decide(source_reachable: bool, original_missing: bool, corrupt: bool) -> Self {
        if !source_reachable {
            Self::Offline
        } else if original_missing {
            Self::Missing
        } else if corrupt {
            Self::Corrupt
        } else {
            Self::Present
        }
    }

    /// Whether the original can be read for display (Corrupt is readable:
    /// the viewer shows its own corrupt state from the bytes).
    pub fn original_readable(self) -> bool {
        matches!(self, Self::Present | Self::Corrupt)
    }
}

#[cfg(test)]
mod tests {
    use super::Availability::{self, *};

    #[test]
    fn offline_beats_missing_beats_corrupt() {
        // (reachable, missing, corrupt) -> shown
        let table = [
            ((true, false, false), Present),
            ((true, false, true), Corrupt),
            ((true, true, false), Missing),
            ((true, true, true), Missing),
            ((false, false, false), Offline),
            ((false, true, false), Offline),
            ((false, false, true), Offline),
            ((false, true, true), Offline),
        ];
        for ((reachable, missing, corrupt), shown) in table {
            assert_eq!(
                Availability::decide(reachable, missing, corrupt),
                shown,
                "reachable={reachable} missing={missing} corrupt={corrupt}"
            );
        }
    }

    #[test]
    fn only_present_and_corrupt_originals_are_readable() {
        assert!(Present.original_readable());
        assert!(Corrupt.original_readable());
        assert!(!Missing.original_readable());
        assert!(!Offline.original_readable());
    }
}
