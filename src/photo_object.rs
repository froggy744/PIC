use std::cell::{Cell, RefCell};
use std::io::Read;

use glib::prelude::ObjectExt;
use glib::subclass::prelude::*;
use glib::Properties;

use crate::db::Photo;
use crate::thumbnail;

mod imp {
    use super::*;

    #[derive(Default, Properties)]
    #[properties(wrapper_type = super::PhotoObject)]
    pub struct PhotoObject {
        #[property(get, set)]
        pub id: Cell<i64>,
        #[property(get, set)]
        pub path: RefCell<String>,
        #[property(get, set)]
        pub filename: RefCell<String>,
        #[property(get, set)]
        pub history_caption: RefCell<Option<String>>,
        /// `Photo::section`. Not a GObject property: nothing binds to it.
        pub section: Cell<Option<&'static str>>,
        #[property(get, set)]
        pub edited_at: Cell<i64>,
        /// `Photo::clip_ms`. Not a GObject property either.
        pub clip_ms: Cell<Option<i64>>,
        #[property(get, set)]
        pub taken_at: RefCell<Option<String>>,
        #[property(get, set)]
        pub camera: RefCell<Option<String>>,
        #[property(get, set)]
        pub aperture: Cell<f64>,
        #[property(get, set)]
        pub iso: Cell<i64>,
        #[property(get, set)]
        pub shutter_speed: Cell<f64>,
        #[property(get, set)]
        pub focal_length: Cell<f64>,
        #[property(get, set)]
        pub width: Cell<i64>,
        #[property(get, set)]
        pub height: Cell<i64>,
        #[property(get, set)]
        pub size_bytes: Cell<i64>,
        #[property(get, set)]
        pub mtime: Cell<i64>,
        #[property(get, set)]
        pub added_at: Cell<i64>,
        #[property(get, set)]
        pub rotation: Cell<i32>,
        #[property(get, set)]
        pub edit_recipe: RefCell<String>,
        #[property(get, set)]
        pub favorite: Cell<bool>,
        #[property(get, set)]
        pub rating: Cell<i32>,
        #[property(get, set)]
        pub folder_id: Cell<i64>,
        #[property(get, set)]
        pub folder_path: RefCell<Option<String>>,
        #[property(get, set)]
        pub original_available: Cell<bool>,
        #[property(get, set)]
        pub corrupt: Cell<bool>,
        // When the original was last probed for availability. Not a GObject
        // property; used to re-probe on rebind after a TTL so a drive that goes
        // offline without a mount event still gets its offline badge.
        pub original_checked_at: Cell<Option<std::time::Instant>>,
        // The original file itself is gone (moved or deleted) while its
        // folder is reachable. Set by the gallery's background file check
        // (`grid/tile.rs` `request_missing_check`) or by the viewer when it
        // cannot read the original, with when the gallery check last ran.
        // A property so the viewer hears a missing file come back.
        #[property(get, set)]
        pub original_missing: Cell<bool>,
        pub missing_checked_at: Cell<Option<std::time::Instant>>,
        #[property(get, set)]
        pub cached_thumbnail_path: RefCell<Option<String>>,
        #[property(get, set)]
        pub thumbnail_available: Cell<bool>,
        /// Memoised presentation key.
        ///
        /// The key combines the thumbnail path, the rotation, the edit recipe
        /// and the source dimensions. The gallery asks for it for every
        /// visible tile on every frame, so it is built once and reused until
        /// one of its inputs changes.
        pub presentation_key_cache: RefCell<Option<CachedPresentationKey>>,
    }

    /// A presentation key together with the inputs it was built from.
    #[derive(Clone)]
    pub struct CachedPresentationKey {
        pub cached_thumbnail_path: Option<String>,
        pub rotation: i32,
        pub edit_recipe: String,
        pub width: i64,
        pub height: i64,
        pub key: String,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PhotoObject {
        const NAME: &'static str = "PicasaPhotoObject";
        type Type = super::PhotoObject;
    }

    impl ObjectImpl for PhotoObject {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec);
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }
}

glib::wrapper! {
    pub struct PhotoObject(ObjectSubclass<imp::PhotoObject>);
}

impl PhotoObject {
    /// Long edge of the original in pixels, 0 while unknown.
    pub fn long_edge(&self) -> u32 {
        self.width().max(self.height()).max(0) as u32
    }

    /// A video's length in milliseconds, 0 while unknown; `None` for a photo.
    pub(crate) fn clip_ms(&self) -> Option<i64> {
        self.imp().clip_ms.get()
    }

    pub(crate) fn is_clip(&self) -> bool {
        self.clip_ms().is_some()
    }

    /// `id()` without the GObject property lookup, for walks over a whole
    /// library.
    pub(crate) fn id_direct(&self) -> i64 {
        self.imp().id.get()
    }

    // The generated getters (`path()`, `rating()` ...) go through GObject's
    // property lookup and copy the value. A scrolling gallery rebuilds
    // hundreds of tiles per frame, so these read the fields themselves.

    pub(crate) fn with_path<R>(&self, read: impl FnOnce(&str) -> R) -> R {
        read(&self.imp().path.borrow())
    }

    pub(crate) fn with_taken_at<R>(&self, read: impl FnOnce(Option<&str>) -> R) -> R {
        read(self.imp().taken_at.borrow().as_deref())
    }

    pub(crate) fn with_filename<R>(&self, read: impl FnOnce(&str) -> R) -> R {
        read(&self.imp().filename.borrow())
    }

    pub(crate) fn history_caption_direct(&self) -> Option<String> {
        self.imp().history_caption.borrow().clone()
    }

    pub(crate) fn corrupt_direct(&self) -> bool {
        self.imp().corrupt.get()
    }

    /// Whether the photo is edited, its rating, and whether it is a favourite.
    pub(crate) fn marks(&self) -> (bool, i32, bool) {
        let imp = self.imp();
        let recipe = imp.edit_recipe.borrow();
        let edited = !recipe.is_empty()
            && crate::edit::export_batch::recipe_is_edited(&recipe, &imp.path.borrow());
        (edited, imp.rating.get(), imp.favorite.get())
    }

    /// The request for this photo's thumbnail, `None` when it has none.
    pub(crate) fn thumbnail_request(
        &self,
        visible_priority: bool,
    ) -> Option<crate::thumbnail_display::DisplayRequest> {
        let imp = self.imp();
        Some(crate::thumbnail_display::DisplayRequest {
            key: self.presentation_key()?,
            cached_path: imp.cached_thumbnail_path.borrow().clone()?,
            source_path: imp.path.borrow().clone(),
            mtime: imp.mtime.get(),
            size_bytes: imp.size_bytes.get(),
            rotation: imp.rotation.get(),
            edit_recipe: imp.edit_recipe.borrow().clone(),
            source_width: imp.width.get(),
            source_height: imp.height.get(),
            visible_priority,
            display_width: crate::thumbnail_display::DEFAULT_DISPLAY_WIDTH,
            target_short_edge: None,
        })
    }

    /// Presentation key of this photo, built once and reused.
    ///
    /// Returns `None` when the photo has no thumbnail at all.
    pub(crate) fn presentation_key(&self) -> Option<String> {
        let imp = self.imp();
        let cached_thumbnail_path = imp.cached_thumbnail_path.borrow();
        let rotation = imp.rotation.get();
        let edit_recipe = imp.edit_recipe.borrow();
        let width = imp.width.get();
        let height = imp.height.get();
        if let Some(cached) = imp.presentation_key_cache.borrow().as_ref() {
            if cached.cached_thumbnail_path == *cached_thumbnail_path
                && cached.rotation == rotation
                && cached.edit_recipe == *edit_recipe
                && cached.width == width
                && cached.height == height
            {
                return Some(cached.key.clone());
            }
        }
        let cached_path = cached_thumbnail_path.as_deref()?;
        let key = crate::thumbnail_display::presentation_key(
            cached_path,
            &imp.path.borrow(),
            rotation,
            &edit_recipe,
            width,
            height,
        );
        *imp.presentation_key_cache.borrow_mut() = Some(imp::CachedPresentationKey {
            cached_thumbnail_path: cached_thumbnail_path.clone(),
            rotation,
            edit_recipe: edit_recipe.clone(),
            width,
            height,
            key: key.clone(),
        });
        Some(key)
    }

    /// The Find Similar Photos section this photo is shown under.
    pub(crate) fn section(&self) -> Option<&'static str> {
        self.imp().section.get()
    }

    /// Compare catalog state through backing fields during cooperative refresh.
    /// Availability and decoded-preview state are maintained independently.
    /// Whether this object already carries the caption and section `photo` has
    /// in its list (History, Similar photos).
    pub(crate) fn listed_as(&self, photo: &Photo) -> bool {
        let imp = self.imp();
        *imp.history_caption.borrow() == photo.history_caption && imp.section.get() == photo.section
    }

    pub(crate) fn matches_catalog(&self, photo: &Photo) -> bool {
        let imp = self.imp();
        imp.id.get() == photo.id
            && *imp.path.borrow() == photo.path
            && *imp.history_caption.borrow() == photo.history_caption
            && imp.section.get() == photo.section
            && imp.edited_at.get() == photo.edited_at
            && imp.clip_ms.get() == photo.clip_ms
            && *imp.taken_at.borrow() == photo.taken_at
            && *imp.camera.borrow() == photo.camera
            && imp.aperture.get() == photo.aperture.unwrap_or_default()
            && imp.iso.get() == photo.iso.unwrap_or_default()
            && imp.shutter_speed.get() == photo.shutter_speed.unwrap_or_default()
            && imp.focal_length.get() == photo.focal_length.unwrap_or_default()
            && imp.width.get() == photo.width.unwrap_or_default()
            && imp.height.get() == photo.height.unwrap_or_default()
            && imp.mtime.get() == photo.mtime.unwrap_or_default()
            && imp.added_at.get() == photo.added_at
            && imp.size_bytes.get() == photo.size_bytes.unwrap_or_default()
            && imp.rotation.get() == photo.rotation
            && *imp.edit_recipe.borrow() == photo.edit_recipe
            && imp.favorite.get() == photo.favorite
            && imp.rating.get() == photo.rating
            && imp.folder_id.get() == photo.folder_id.unwrap_or_default()
            && *imp.folder_path.borrow() == photo.folder_path
    }

    /// Catalog axes already include EXIF orientation; only PIC rotation is applied here.
    pub fn photo_wall_aspect_ratio(&self) -> f64 {
        let imp = self.imp();
        let (width, height) = (imp.width.get(), imp.height.get());
        if width <= 0 || height <= 0 {
            return 1.0;
        }
        if matches!(imp.rotation.get().rem_euclid(360), 90 | 270) {
            height as f64 / width as f64
        } else {
            width as f64 / height as f64
        }
    }

    /// When the original was last probed, if ever.
    pub fn original_checked_at(&self) -> Option<std::time::Instant> {
        self.imp().original_checked_at.get()
    }

    pub fn set_original_checked_at(&self, value: Option<std::time::Instant>) {
        self.imp().original_checked_at.set(value);
    }

    /// What this photo shows about its original: the single precedence in
    /// `source::availability` over the folder state, the last file check
    /// and the corrupt-JPEG check.
    pub fn availability(&self) -> crate::source::availability::Availability {
        crate::source::availability::Availability::decide(
            self.imp().original_available.get(),
            self.imp().original_missing.get(),
            self.imp().corrupt.get(),
        )
    }

    /// Whether the viewer can read the original (not offline, not missing).
    pub fn original_readable(&self) -> bool {
        self.availability().original_readable()
    }

    /// When the original file was last checked for the Missing badge.
    pub fn missing_checked_at(&self) -> Option<std::time::Instant> {
        self.imp().missing_checked_at.get()
    }

    pub fn set_missing_checked_at(&self, value: Option<std::time::Instant>) {
        self.imp().missing_checked_at.set(value);
    }

    /// Reconcile a reused gallery object with the current imported-folder state.
    pub fn refresh_folder_availability(&self) {
        let folder_id = self.folder_id();
        let available = crate::source::folder_available((folder_id != 0).then_some(folder_id));
        if self.original_available() != available {
            self.set_original_available(available);
        }
    }

    /// A photo shown in the viewer without being in the library, such as a
    /// file opened from the file manager. It gets a unique negative id so
    /// id-keyed presentation (InfoBar, Properties) can tell photos apart,
    /// while no catalogue row can ever match it.
    pub fn outside_library(path: &std::path::Path) -> Self {
        use std::sync::atomic::{AtomicI64, Ordering};
        static NEXT_ID: AtomicI64 = AtomicI64::new(-1);
        let metadata = std::fs::metadata(path).ok();
        let photo = Photo {
            id: NEXT_ID.fetch_sub(1, Ordering::Relaxed),
            path: path.to_string_lossy().into_owned(),
            size_bytes: metadata.as_ref().map(|metadata| metadata.len() as i64),
            mtime: metadata
                .and_then(|metadata| metadata.modified().ok())
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs() as i64),
            ..Photo::default()
        };
        Self::from_photo(&photo)
    }

    /// True for a photo opened from outside the library; it has no
    /// catalogue row, so library actions (marks, edits, albums) skip it.
    pub fn is_outside_library(&self) -> bool {
        self.id() < 0
    }

    /// The collage History shows as this photo while it was never exported.
    pub fn collage_draft(&self) -> Option<i64> {
        crate::db::draft_of_photo(self.id_direct())
    }

    pub fn from_photo(photo: &Photo) -> Self {
        let object: Self = glib::Object::new();
        object.set_from_photo(photo);
        object
    }

    /// A detached copy of this photo that shows with `recipe` instead of its
    /// own edit. View only: nothing saves it or sees its recipe.
    pub fn view_copy(&self, recipe: String) -> Self {
        let imp = self.imp();
        let copy = Self::from_photo(&Photo {
            id: self.id(),
            path: self.path(),
            width: Some(self.width()).filter(|&width| width > 0),
            height: Some(self.height()).filter(|&height| height > 0),
            size_bytes: Some(self.size_bytes()),
            mtime: Some(self.mtime()),
            rotation: self.rotation(),
            edit_recipe: recipe,
            folder_id: Some(self.folder_id()).filter(|&id| id != 0),
            folder_path: imp.folder_path.borrow().clone(),
            ..Photo::default()
        });
        copy.imp()
            .original_available
            .set(imp.original_available.get());
        copy.imp().original_missing.set(imp.original_missing.get());
        copy
    }

    /// Populate a fresh object directly rather than through the GObject property
    /// system. Constructing a library-sized model sets ~15 properties for each
    /// of tens of thousands of photos; going through `set_property` (ParamSpec
    /// lookup, `Value` boxing, notifications) dominated folder-open time. No
    /// consumer connects to these properties' notify signals, so writing the
    /// subclass fields directly is equivalent and several times faster.
    pub fn set_from_photo(&self, photo: &Photo) {
        let imp = self.imp();
        imp.id.set(photo.id);
        *imp.path.borrow_mut() = photo.path.clone();
        *imp.filename.borrow_mut() =
            crate::db::photo_name(photo.id, &photo.path, photo.edited_at);
        *imp.history_caption.borrow_mut() = photo.history_caption.clone();
        imp.section.set(photo.section);
        imp.edited_at.set(photo.edited_at);
        imp.clip_ms.set(photo.clip_ms);
        *imp.taken_at.borrow_mut() = photo.taken_at.clone();
        *imp.camera.borrow_mut() = photo.camera.clone();
        imp.aperture.set(photo.aperture.unwrap_or_default());
        imp.iso.set(photo.iso.unwrap_or_default());
        imp.shutter_speed
            .set(photo.shutter_speed.unwrap_or_default());
        imp.focal_length.set(photo.focal_length.unwrap_or_default());
        imp.width.set(photo.width.unwrap_or_default());
        imp.height.set(photo.height.unwrap_or_default());
        imp.size_bytes.set(photo.size_bytes.unwrap_or_default());
        imp.mtime.set(photo.mtime.unwrap_or_default());
        imp.added_at.set(photo.added_at);
        imp.rotation.set(photo.rotation);
        *imp.edit_recipe.borrow_mut() = photo.edit_recipe.clone();
        imp.favorite.set(photo.favorite);
        imp.rating.set(photo.rating);
        imp.folder_id.set(photo.folder_id.unwrap_or_default());
        *imp.folder_path.borrow_mut() = photo.folder_path.clone();
        // Offline is source-folder state, not an individual-file check. The
        // folder map is prepared once per registered imported root, so creating
        // a large library model never stats photo originals.
        imp.original_available
            .set(crate::source::folder_available(photo.folder_id));
        imp.corrupt.set(confirmed_corrupt_local_jpeg(
            &photo.path,
            photo.width,
            photo.height,
        ));
        *imp.cached_thumbnail_path.borrow_mut() =
            thumbnail::cache_path(&photo.path, photo.mtime, photo.size_bytes)
                .ok()
                .map(|path| path.to_string_lossy().into_owned());
        // The visible tile performs this inexpensive cache check lazily.
        imp.thumbnail_available.set(false);
        imp.original_checked_at.set(None);
        imp.original_missing.set(false);
        imp.missing_checked_at.set(None);
    }
}

pub(crate) fn confirmed_corrupt_local_jpeg(
    path: &str,
    width: Option<i64>,
    height: Option<i64>,
) -> bool {
    if width.is_some() || height.is_some() || !path.starts_with('/') {
        return false;
    }
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str());
    if !extension
        .is_some_and(|extension| matches!(extension.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
    {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 16];
    let Ok(length) = file.read(&mut header) else {
        return false;
    };
    if header[..length].starts_with(&[0xff, 0xd8, 0xff]) {
        return false;
    }
    image::guess_format(&header[..length]).is_err()
}

#[cfg(test)]
mod corrupt_file_tests {
    use super::*;

    #[test]
    fn corrupt_badge_requires_an_existing_unrecognized_local_jpeg() {
        let path =
            std::env::temp_dir().join(format!("pic-corrupt-probe-{}.jpg", std::process::id()));
        std::fs::write(&path, b"not image data").unwrap();
        let path = path.to_str().unwrap();
        assert!(confirmed_corrupt_local_jpeg(path, None, None));
        assert!(!confirmed_corrupt_local_jpeg(path, Some(100), Some(100)));
        std::fs::write(path, [0xff, 0xd8, 0xff, 0xe0]).unwrap();
        assert!(!confirmed_corrupt_local_jpeg(path, None, None));
        std::fs::remove_file(path).unwrap();
        assert!(!confirmed_corrupt_local_jpeg(path, None, None));
        assert!(!confirmed_corrupt_local_jpeg(
            "nfs://DietPi.local/photo.jpg",
            None,
            None
        ));
    }
}

#[cfg(test)]
mod photo_wall_tests {
    use super::*;

    #[test]
    fn photo_wall_aspect_uses_catalog_axes_and_user_rotation_once() {
        for (width, height, rotation, expected) in [
            (6000_i64, 4000_i64, 0, 1.5),
            (4000, 6000, 0, 2.0 / 3.0),
            (4000, 6000, 90, 1.5),
            (4000, 6000, 270, 1.5),
            (6000, 4000, 180, 1.5),
            (3000, 3000, 90, 1.0),
            (0, 4000, 0, 1.0),
            (-1, 4000, 90, 1.0),
        ] {
            let photo: PhotoObject = glib::Object::builder()
                .property("width", width)
                .property("height", height)
                .property("rotation", rotation)
                .build();
            assert!((photo.photo_wall_aspect_ratio() - expected).abs() < 1e-9);
        }
    }
}

#[cfg(test)]
mod exposure_metadata_tests {
    use super::*;

    #[test]
    fn reused_photo_refreshes_availability_after_drive_reconnects() {
        crate::source::replace_folder_availability(std::collections::HashMap::from([(42, true)]));
        let object: PhotoObject = glib::Object::builder()
            .property("folder-id", 42_i64)
            .build();
        object.set_original_available(false);
        object.refresh_folder_availability();
        assert!(object.original_available());
        crate::source::replace_folder_availability(std::collections::HashMap::new());
    }

    #[test]
    fn exposure_values_follow_catalog_updates() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let metadata = crate::db::PhotoMetadata {
            iso: Some(800),
            shutter_speed: Some(0.004),
            focal_length: Some(85.0),
            ..Default::default()
        };
        let id = crate::db::upsert_photo(
            &connection,
            std::path::Path::new("/missing/infobar-test.jpg"),
            None,
            &metadata,
        )
        .unwrap();
        let mut record = crate::db::photo(&connection, id).unwrap().unwrap();
        let object = PhotoObject::from_photo(&record);
        assert_eq!(object.iso(), 800);
        assert_eq!(object.shutter_speed(), 0.004);
        assert_eq!(object.focal_length(), 85.0);
        assert!(object.matches_catalog(&record));
        record.iso = Some(1600);
        assert!(!object.matches_catalog(&record));
        object.set_from_photo(&record);
        record.shutter_speed = Some(0.008);
        assert!(!object.matches_catalog(&record));
        object.set_from_photo(&record);
        record.focal_length = None;
        assert!(!object.matches_catalog(&record));
        object.set_from_photo(&record);
        assert_eq!(object.focal_length(), 0.0);
        assert!(object.matches_catalog(&record));
    }
}
