//! Library-wide change (candidate 144): what follows when the library itself
//! changes at once, not named photos ([`super::photo_change`]): photos or
//! everything cleared, a folder removed, other file formats shown. Pure;
//! [`super::library_change_widgets::library_changed`] carries it out.

/// What changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LibraryChange {
    /// Settings > Clear database: the photos are gone, folders and albums
    /// stay.
    PhotosCleared,
    /// Settings > Clear all: photos, albums and folders are gone.
    Cleared,
    /// The user removed an imported folder.
    FolderRemoved,
    /// Old records of moved photos were tidied.
    RecordsTidied,
    /// Other file formats are shown.
    FormatsChanged,
}

/// What follows, besides what every change does: leave a destination that is
/// gone, let go of a shown photo that is gone, read the gallery and the
/// sidebar again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Follow {
    /// The viewer and Compare close: their list may hold photos that are no
    /// longer shown.
    pub(super) close_viewer: bool,
    /// The sidebar's album rows and the Albums page.
    pub(super) albums: bool,
    /// Which folders are watched for changes.
    pub(super) watches: bool,
}

pub(super) fn plan(change: LibraryChange) -> Follow {
    let (close_viewer, albums, watches) = match change {
        LibraryChange::PhotosCleared => (true, true, false),
        LibraryChange::Cleared => (true, true, true),
        LibraryChange::FolderRemoved => (false, true, true),
        LibraryChange::RecordsTidied => (true, true, false),
        LibraryChange::FormatsChanged => (true, true, false),
    };
    Follow {
        close_viewer,
        albums,
        watches,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_follows_each_change() {
        use LibraryChange::*;
        for (change, viewer, watches) in [
            (PhotosCleared, true, false),
            (Cleared, true, true),
            (FolderRemoved, false, true),
            (RecordsTidied, true, false),
            (FormatsChanged, true, false),
        ] {
            let follow = plan(change);
            assert_eq!(follow.close_viewer, viewer, "{change:?}");
            assert_eq!(follow.watches, watches, "{change:?}");
            // Album rows carry photo counts, so no change may skip them.
            assert!(follow.albums, "{change:?}");
        }
    }
}
