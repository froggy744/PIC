//! Scan intake: what a scan takes from a folder listing. One rule for local
//! folders and network shares.
use std::path::Path;

use crate::image_format::{self, DecoderKind};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Intake {
    /// A folder to list as well.
    Folder,
    Photo,
    Skip,
}

pub(super) fn intake(name: &Path, is_dir: bool) -> Intake {
    if !is_dir {
        return if image_format::supported(name) {
            Intake::Photo
        } else {
            Intake::Skip
        };
    }
    // Lightroom stores thousands of Smart Preview DNGs in *.lrdata folders.
    // They are cache artifacts, not user photos; indexing them makes scrolling
    // trigger a slow raw decode (several seconds per item).
    let name = name.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(".lrdata") || name == "previews" || name == "cache" {
        Intake::Skip
    } else {
        Intake::Folder
    }
}

/// One file of a possible RAW+JPEG pair. Two halves in one folder with the
/// same stem, one RAW and one JPEG, are a pair.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PairHalf {
    /// The file name without extension, in lower case.
    pub stem: String,
    /// RAW, or else JPEG.
    pub raw: bool,
}

pub(super) fn pair_half(name: &Path) -> Option<PairHalf> {
    let format = image_format::for_path(name)?;
    let raw = format.decoder == DecoderKind::Raw;
    if !raw && format.id != "jpeg" {
        return None;
    }
    let stem = name.file_stem()?.to_string_lossy().to_ascii_lowercase();
    Some(PairHalf { stem, raw })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scan_takes_photos_and_folders_but_no_lightroom_caches() {
        for (name, is_dir, expected) in [
            ("Holiday", true, Intake::Folder),
            ("Catalog Smart Previews.lrdata", true, Intake::Skip),
            ("Catalog.LRDATA", true, Intake::Skip),
            ("Previews", true, Intake::Skip),
            ("cache", true, Intake::Skip),
            ("cached", true, Intake::Folder),
            ("a.jpg", true, Intake::Folder),
            ("a.jpg", false, Intake::Photo),
            ("A.NEF", false, Intake::Photo),
            ("notes.txt", false, Intake::Skip),
            ("cache", false, Intake::Skip),
        ] {
            assert_eq!(intake(Path::new(name), is_dir), expected, "{name}");
        }
    }

    #[test]
    fn only_raw_and_jpeg_files_can_be_half_of_a_pair() {
        let half = |stem: &str, raw| {
            Some(PairHalf {
                stem: stem.into(),
                raw,
            })
        };
        for (name, expected) in [
            ("IMG_1.NEF", half("img_1", true)),
            ("img_1.JPG", half("img_1", false)),
            ("img_1.edit.jpeg", half("img_1.edit", false)),
            ("img_1.png", None),
            ("img_1", None),
        ] {
            assert_eq!(pair_half(Path::new(name)), expected, "{name}");
        }
    }
}
