//! File work: what a scan of a local folder still has to do for one listed
//! file. Decides only; the scan reads and writes.

/// What the library knows of a listed file, and what the listing says.
#[derive(Clone, Copy, Debug)]
pub(super) struct Listed {
    /// The file is in the library with this modified time and size.
    pub unchanged: bool,
    /// The library's row has everything a scan reads from a file.
    pub metadata_complete: bool,
    /// A scan makes this format's thumbnail, and the cache has none.
    pub thumbnail_missing: bool,
    /// A scan can make a thumbnail of this file at all.
    pub thumbnail_possible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileWork {
    Nothing,
    /// The row is right: the file's metadata is not read again.
    Thumbnail,
    Metadata,
    MetadataAndThumbnail,
}

pub(super) fn file_work(listed: Listed) -> FileWork {
    let thumbnail = listed.thumbnail_possible && (!listed.unchanged || listed.thumbnail_missing);
    let metadata = !listed.unchanged || !listed.metadata_complete;
    match (metadata, thumbnail) {
        (false, false) => FileWork::Nothing,
        (false, true) => FileWork::Thumbnail,
        (true, false) => FileWork::Metadata,
        (true, true) => FileWork::MetadataAndThumbnail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_read_only_for_a_new_changed_or_incomplete_photo() {
        // unchanged, complete, thumbnail missing, thumbnail possible
        for (facts, work) in [
            ([true, true, false, true], FileWork::Nothing),
            ([true, true, true, true], FileWork::Thumbnail),
            ([true, true, true, false], FileWork::Nothing),
            ([true, false, false, true], FileWork::Metadata),
            ([true, false, true, true], FileWork::MetadataAndThumbnail),
            ([false, true, false, true], FileWork::MetadataAndThumbnail),
            ([false, false, false, false], FileWork::Metadata),
        ] {
            let [unchanged, metadata_complete, thumbnail_missing, thumbnail_possible] = facts;
            let listed = Listed {
                unchanged,
                metadata_complete,
                thumbnail_missing,
                thumbnail_possible,
            };
            assert_eq!(file_work(listed), work, "{listed:?}");
        }
    }
}
