//! Failure actions: what a file row in Activity or an Operation Report offers
//! (Locate, Open folder, Retry, Copy) and what each does.
//!
//! [`offer`] is the one decision, made from the operation kind, the file's
//! outcome and its path. [`FailureActions`] runs the actions and draws their
//! buttons for both the Activity popover and the report window, so the two
//! cannot drift apart.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk4 as gtk;

use super::activity::{ActivityState, OperationKind};
use crate::operation_outcome::FileOutcome;

pub(super) type PathAction = Rc<dyn Fn(PathBuf)>;

/// How a failed file is tried again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Retry {
    /// Queue the photo's priority preview again.
    Thumbnail,
    /// Rescan the file's catalogued folder (or the folder itself).
    ScanFolder,
}

/// The actions one file row offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Offer {
    /// The path is a catalogued photo that Locate can find.
    pub locate: bool,
    /// The containing folder, as a local path or a network URI.
    pub open_folder: Option<String>,
    pub retry: Option<Retry>,
    /// What Copy puts on the clipboard, and its tooltip.
    pub copy: (String, &'static str),
}

/// Only scans and previews can be repeated for one file; other operations
/// (export, card import, edits, marks, metadata) are started again by the
/// user, so their failures offer no Retry.
pub(super) fn retry_for(kind: &OperationKind) -> Option<Retry> {
    match kind {
        OperationKind::ThumbnailGeneration => Some(Retry::Thumbnail),
        OperationKind::Import | OperationKind::LibraryRefresh => Some(Retry::ScanFolder),
        _ => None,
    }
}

/// The actions for `path`, which ended with `outcome` in an operation of
/// `kind`.
pub(super) fn offer(
    kind: &OperationKind,
    outcome: &FileOutcome,
    path: &Path,
    reason: &str,
) -> Offer {
    let failed = outcome.is_failed();
    // An exported row names the new file and a card import names a file on
    // the card; neither is in the library. Export failures name the source.
    let locate = !matches!(
        (kind, outcome),
        (OperationKind::Export, FileOutcome::Exported) | (OperationKind::CardImport, _)
    );
    let text = path.to_string_lossy().into_owned();
    Offer {
        locate,
        open_folder: folder_reference(path),
        retry: if failed { retry_for(kind) } else { None },
        copy: if failed {
            (format!("{text}: {reason}"), "Copy error")
        } else {
            (text, "Copy path")
        },
    }
}

/// The folder holding `path`, kept in the form `crate::source::file`
/// understands: a local path, or an `smb://`/`nfs://` URI.
fn folder_reference(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    if let Some((scheme, location)) = text.split_once("://") {
        let (folder, _name) = location.rsplit_once('/')?;
        return (!folder.is_empty()).then(|| format!("{scheme}://{folder}"));
    }
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.to_string_lossy().into_owned())
}

/// Runs failure actions for the open library and draws their buttons.
pub(super) struct FailureActions {
    activity: Weak<ActivityState>,
    locate: RefCell<Option<PathAction>>,
    scan_retry: RefCell<Option<PathAction>>,
}

impl FailureActions {
    pub fn new(activity: &Rc<ActivityState>) -> Rc<Self> {
        Rc::new(Self {
            activity: Rc::downgrade(activity),
            locate: RefCell::new(None),
            scan_retry: RefCell::new(None),
        })
    }

    pub fn set_locate(&self, action: PathAction) {
        self.locate.replace(Some(action));
    }

    pub fn set_scan_retry(&self, action: PathAction) {
        self.scan_retry.replace(Some(action));
    }

    /// Whether `library` is still the open one; actions of another library's
    /// rows do nothing.
    fn library_open(&self, library: &Path) -> bool {
        self.activity
            .upgrade()
            .is_some_and(|activity| activity.library() == library)
    }

    fn locate(&self, library: &Path, path: PathBuf) {
        if !self.library_open(library) {
            return;
        }
        let action = self.locate.borrow().clone();
        if let Some(action) = action {
            action(path);
        }
    }

    #[cfg(test)]
    pub fn locate_for_tests(&self, path: PathBuf) {
        let action = self.locate.borrow().clone();
        action.expect("Locate is set up")(path);
    }

    /// Resolve the failure, then try the file again.
    pub fn retry(&self, retry: Retry, library: &Path, path: PathBuf, kind: &OperationKind) {
        let Some(activity) = self.activity.upgrade() else {
            return;
        };
        if activity.library() != library {
            return;
        }
        activity.resolve(&path, kind.clone());
        match retry {
            Retry::Thumbnail => crate::thumbnail::retry_priority(
                path.to_string_lossy().into_owned(),
                library.to_path_buf(),
            ),
            Retry::ScanFolder => {
                // The scan would trust an earlier decode failure.
                crate::thumbnail::forget_decode_failure(library, &path.to_string_lossy());
                let action = self.scan_retry.borrow().clone();
                if let Some(action) = action {
                    action(path);
                }
            }
        }
    }

    /// Append the row's buttons: Locate, Open folder, Retry, Copy.
    pub fn append_buttons(
        self: &Rc<Self>,
        parent: &gtk::Box,
        library: &Path,
        kind: &OperationKind,
        outcome: &FileOutcome,
        path: &Path,
        reason: &str,
    ) {
        let offer = offer(kind, outcome, path, reason);
        if offer.locate && self.locate.borrow().is_some() {
            let this = Rc::downgrade(self);
            let library = library.to_path_buf();
            let path = path.to_path_buf();
            parent.append(&icon_button(
                "find-location-symbolic",
                "Locate photo",
                move |_| {
                    if let Some(this) = this.upgrade() {
                        this.locate(&library, path.clone());
                    }
                },
            ));
        }
        if let Some(folder) = offer.open_folder {
            parent.append(&icon_button(
                "folder-open-symbolic",
                "Open containing folder",
                move |_| {
                    // No `gio::File` for a share: see `source::filename`.
                    let uri = if folder.contains("://") {
                        folder.clone()
                    } else {
                        crate::source::file(&folder).uri().to_string()
                    };
                    if let Err(error) =
                        gio::AppInfo::launch_default_for_uri(&uri, None::<&gio::AppLaunchContext>)
                    {
                        eprintln!("Could not open {folder}: {error}");
                    }
                },
            ));
        }
        if let Some(retry) = offer.retry {
            let button = gtk::Button::with_label("Retry");
            button.set_tooltip_text(Some("Retry"));
            button.add_css_class("flat");
            button.set_size_request(-1, 32);
            let this = Rc::downgrade(self);
            let library = library.to_path_buf();
            let path = path.to_path_buf();
            let kind = kind.clone();
            button.connect_clicked(move |_| {
                if let Some(this) = this.upgrade() {
                    this.retry(retry, &library, path.clone(), &kind);
                }
            });
            parent.append(&button);
        }
        let (text, label) = offer.copy;
        parent.append(&icon_button("edit-copy-symbolic", label, move |button| {
            button.clipboard().set_text(&text);
        }));
    }
}

fn icon_button(icon: &str, tooltip: &str, action: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(tooltip));
    button.add_css_class("flat");
    button.set_size_request(32, 32);
    button.connect_clicked(action);
    button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_is_offered_only_where_one_file_can_be_tried_again() {
        let failed = FileOutcome::Failed;
        let path = Path::new("/photos/a.jpg");
        for (kind, retry) in [
            (OperationKind::ThumbnailGeneration, Some(Retry::Thumbnail)),
            (OperationKind::Import, Some(Retry::ScanFolder)),
            (OperationKind::LibraryRefresh, Some(Retry::ScanFolder)),
            // These used to rescan the photo's folder.
            (OperationKind::Export, None),
            (OperationKind::MetadataIndex, None),
            (OperationKind::CardImport, None),
            (OperationKind::EditBatch, None),
            (OperationKind::PhotoMarks, None),
            (OperationKind::Other("Applying edits".into()), None),
        ] {
            assert_eq!(offer(&kind, &failed, path, "bad").retry, retry, "{kind:?}");
        }
        assert_eq!(
            offer(&OperationKind::Import, &FileOutcome::Imported, path, "").retry,
            None
        );
    }

    #[test]
    fn local_network_and_offline_paths_open_their_own_folder() {
        let failed = FileOutcome::Failed;
        let kind = OperationKind::ThumbnailGeneration;
        let folder = |path: &str| offer(&kind, &failed, Path::new(path), "x").open_folder;
        assert_eq!(
            folder("/home/me/Pictures/a.jpg").as_deref(),
            Some("/home/me/Pictures")
        );
        // An offline drive keeps its path; opening it reports the error.
        assert_eq!(
            folder("/run/media/me/Drive/2024/a.jpg").as_deref(),
            Some("/run/media/me/Drive/2024")
        );
        assert_eq!(
            folder("smb://nas/photos/2024/a.jpg").as_deref(),
            Some("smb://nas/photos/2024")
        );
        assert_eq!(
            folder("nfs://server/export/a.jpg").as_deref(),
            Some("nfs://server/export")
        );
        assert_eq!(folder("smb://nas").as_deref(), None);
        assert_eq!(folder("a.jpg"), None);
        // Network folders open through their URI, not as a local path.
        assert_eq!(
            crate::source::file("smb://nas/photos/2024").uri().as_str(),
            "smb://nas/photos/2024"
        );
    }

    #[test]
    fn locate_and_copy_follow_what_the_row_names() {
        let path = Path::new("/photos/a.jpg");
        let exported = offer(
            &OperationKind::Export,
            &FileOutcome::Exported,
            Path::new("/out/a.jpg"),
            "",
        );
        assert!(!exported.locate);
        assert_eq!(exported.copy, ("/out/a.jpg".to_owned(), "Copy path"));
        let export_failure = offer(
            &OperationKind::Export,
            &FileOutcome::Failed,
            path,
            "disk full",
        );
        assert!(export_failure.locate);
        assert_eq!(
            export_failure.copy,
            ("/photos/a.jpg: disk full".to_owned(), "Copy error")
        );
        assert!(!offer(&OperationKind::CardImport, &FileOutcome::Failed, path, "x").locate);
        assert!(offer(&OperationKind::Import, &FileOutcome::Failed, path, "x").locate);
    }

    #[test]
    fn retry_resolves_only_the_open_librarys_failure() {
        let activity = ActivityState::in_memory();
        activity.switch_library(PathBuf::from("/libraries/one.db"));
        activity.record_failure(
            "/photos/a.jpg".into(),
            "timeout".into(),
            OperationKind::Import,
            super::super::activity::FailureKind::Offline,
        );
        let actions = FailureActions::new(&activity);
        let scanned = Rc::new(RefCell::new(Vec::new()));
        let record = scanned.clone();
        actions.set_scan_retry(Rc::new(move |path| record.borrow_mut().push(path)));

        actions.retry(
            Retry::ScanFolder,
            Path::new("/libraries/two.db"),
            "/photos/a.jpg".into(),
            &OperationKind::Import,
        );
        assert!(scanned.borrow().is_empty());
        assert_eq!(
            activity
                .manager()
                .unread_count(Path::new("/libraries/one.db")),
            1
        );

        actions.retry(
            Retry::ScanFolder,
            Path::new("/libraries/one.db"),
            "/photos/a.jpg".into(),
            &OperationKind::Import,
        );
        assert_eq!(*scanned.borrow(), vec![PathBuf::from("/photos/a.jpg")]);
        assert_eq!(
            activity
                .manager()
                .unread_count(Path::new("/libraries/one.db")),
            0
        );
    }

    #[test]
    fn retry_after_an_import_forgets_that_the_photo_could_not_be_decoded() {
        let folder = std::env::temp_dir().join(format!("pic-retry-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let library = folder.join("library.db");
        let photo = "nfs://nas/retry-forgets/a.jpg";
        let connection = crate::db::open(&library).unwrap();
        let metadata = crate::db::PhotoMetadata {
            mtime: Some(12),
            size_bytes: Some(34),
            ..Default::default()
        };
        crate::db::upsert_photo(&connection, Path::new(photo), None, &metadata).unwrap();
        let preview = crate::thumbnail::cache_path(photo, Some(12), Some(34)).unwrap();
        std::fs::create_dir_all(preview.parent().unwrap()).unwrap();
        crate::thumbnail::mark_decode_failure(photo, &preview);

        let activity = ActivityState::in_memory();
        activity.switch_library(library.clone());
        let actions = FailureActions::new(&activity);
        let known_at_scan = Rc::new(RefCell::new(None));
        let record = known_at_scan.clone();
        let marked = preview.clone();
        actions.set_scan_retry(Rc::new(move |_| {
            record.replace(Some(crate::thumbnail::known_decode_failure(photo, &marked)));
        }));
        actions.retry(
            Retry::ScanFolder,
            &library,
            photo.into(),
            &OperationKind::Import,
        );

        let _ = std::fs::remove_file(preview.with_extension("failed"));
        assert_eq!(*known_at_scan.borrow(), Some(false));
        drop(connection);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
