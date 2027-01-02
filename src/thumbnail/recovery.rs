type RecoveryItem = (String, Option<i64>, Option<i64>);

#[cfg(test)]
pub fn recovery_items(items: Vec<RecoveryItem>) -> (Vec<RecoveryItem>, usize) {
    recovery_items_cancellable(items, || false, crate::source::file_available)
}

pub fn recovery_items_cancellable(
    items: Vec<RecoveryItem>, cancelled: impl FnMut() -> bool,
    available: impl FnMut(&str) -> bool,
) -> (Vec<RecoveryItem>, usize) {
    recovery_items_with_probe(items, cancelled, available)
}

fn recovery_items_with_probe(
    items: Vec<RecoveryItem>, mut cancelled: impl FnMut() -> bool,
    mut available: impl FnMut(&str) -> bool,
) -> (Vec<RecoveryItem>, usize) {
    let mut ready = Vec::new();
    let mut offline = 0;
    for item in items {
        if cancelled() { break; }
        #[cfg(target_os = "linux")]
        if crate::network_shares::private(&item.0) {
            // Visible preview requests and durable imports handle these files.
            // Startup must not stat the entire NAS before displaying photos.
            continue;
        }
        let Ok(destination) = cache_path(&item.0, item.1, item.2) else { continue; };
        if existing_cache_path(&item.0, item.1, item.2).ok().flatten().is_some()
            || known_decode_failure(&item.0, &destination) { continue; }
        if available(&item.0) { ready.push(item); } else { offline += 1; }
    }
    (ready, offline)
}

/// A photo to check for [`all_missing_items`].
pub struct CataloguedPhoto {
    pub path: String,
    pub mtime: Option<i64>,
    pub size_bytes: Option<i64>,
    pub long_edge: Option<i64>,
}

/// Every photo whose thumbnail is missing or smaller than the quality setting,
/// for "Make all thumbnails". Network photos count too, unlike at startup: the
/// user asked for them. `offline` answers per photo from its root's known
/// state, so no file is probed. Empty and undecodable files are left out.
pub fn all_missing_items(
    photos: Vec<CataloguedPhoto>, cancelled: impl Fn() -> bool, offline: impl Fn(&str) -> bool,
) -> (Vec<RecoveryItem>, usize) {
    let mut ready = Vec::new();
    let mut skipped = 0;
    for photo in photos {
        if cancelled() { break; }
        let CataloguedPhoto { path, mtime, size_bytes, long_edge } = photo;
        if size_bytes == Some(0) || decode_failed_before(&path, mtime, size_bytes) { continue; }
        if let Some(existing) = existing_cache_path_untraced(&path, mtime, size_bytes).ok().flatten() {
            let sharp = image::image_dimensions(&existing).is_ok_and(|(width, height)| {
                !from_tiny_nef_jpeg(&path, (width, height), None)
                    && (!thumbnail_needs_quality_upgrade(width, height)
                    // A small photo cannot give a larger thumbnail.
                    || long_edge.is_some_and(|edge| edge > 0 && i64::from(width.max(height)) >= edge))
            });
            if sharp { continue; }
        }
        if offline(&path) { skipped += 1; } else { ready.push((path, mtime, size_bytes)); }
    }
    (ready, skipped)
}

/// [`create_many_cancellable`], replacing thumbnails that are too small.
pub fn replace_many_cancellable(
    items: &[RecoveryItem], cancelled: impl Fn() -> bool + Sync, completed: impl Fn(&str) + Sync,
) -> Vec<Option<Result<PathBuf>>> {
    let replaced: Vec<PathBuf> = items
        .iter()
        .filter(|(path, mtime, size)| existing_cache_path_untraced(path, *mtime, *size).ok().flatten().is_some())
        .filter_map(|(path, mtime, size)| cache_path(path, *mtime, *size).ok())
        .collect();
    replaced.iter().for_each(|destination| mark_priority_upgrade(destination));
    let results = create_many_cancellable(items, cancelled, completed);
    // Those stopped or failed: nothing may wait for them.
    replaced.iter().for_each(|destination| clear_priority_upgrade(destination));
    results
}

/// Whether the cache remembers that this file could not be decoded.
pub fn decode_failed_before(path: &str, mtime: Option<i64>, size_bytes: Option<i64>) -> bool {
    [cache_path(path, mtime, size_bytes), flat_cache_path(path, mtime, size_bytes)]
        .into_iter()
        .flatten()
        .any(|destination| known_decode_failure(path, &destination))
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use gio::prelude::*;

    struct Fixture {
        directory: PathBuf,
        item: RecoveryItem,
        destination: PathBuf,
    }

    impl Fixture {
        fn new(uri: bool) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let directory = std::env::temp_dir().join(format!(
                "pic-offline-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&directory).unwrap();
            let path = directory.join("photo.png");
            let reference = if uri {
                gio::File::for_path(&path).uri().to_string()
            } else {
                path.to_string_lossy().into_owned()
            };
            let destination = cache_path(&reference, Some(123), Some(456)).unwrap();
            Self {
                directory,
                item: (reference, Some(123), Some(456)),
                destination,
            }
        }

        fn reconnect(&self) {
            image::RgbImage::from_pixel(16, 12, image::Rgb([20, 90, 160]))
                .save(self.directory.join("photo.png"))
                .unwrap();
        }

        fn create(&self) -> Result<PathBuf> {
            create(&self.item.0, self.item.1, self.item.2)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
            let _ = fs::remove_file(&self.destination);
            let _ = fs::remove_file(self.destination.with_extension("failed"));
        }
    }

    #[test]
    fn offline_startup_recovers_after_reconnect_even_with_stale_uri_availability() {
        for uri in [false, true] {
            let fixture = Fixture::new(uri);
            assert!(!crate::source::cached_file_available(&fixture.item.0));
            assert_eq!(recovery_items(vec![fixture.item.clone()]), (vec![], 1));
            assert!(!fixture.destination.with_extension("failed").exists());
            fixture.reconnect();
            let (ready, offline) = recovery_items(vec![fixture.item.clone()]);
            assert_eq!(offline, 0);
            assert_eq!(ready.len(), 1);
            let results = create_many_cancellable(&ready, || false, |_| {});
            assert!(results[0].as_ref().unwrap().is_ok());
            assert!(fixture.destination.is_file());
            assert_eq!(recovery_items(vec![fixture.item.clone()]), (vec![], 0));
        }
    }

    #[test]
    fn disconnect_during_work_does_not_poison_the_cache() {
        let fixture = Fixture::new(false);
        assert!(fixture.create().is_err());
        assert!(!fixture.destination.with_extension("failed").exists());
        fixture.reconnect();
        assert!(fixture.create().unwrap().is_file());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_failed_network_read_never_marks_the_photo_as_damaged() {
        // Nothing listens there: each read fails before it has the file.
        for uri in ["nfs://127.0.0.1/photos/a.nef", "smb://127.0.0.1/photos/a.jpg"] {
            for error in [
                crate::network_shares::read(uri).unwrap_err(),
                crate::network_shares::read_range(uri, 0, 16).unwrap_err(),
                crate::network_shares::stat(uri).unwrap_err(),
            ] {
                assert!(!is_damaged_source(&error), "{uri}: {error:#}");
            }
        }
        // A Stop in the middle of a scan, as private_nfs.c reports it.
        let stopped = crate::scanner::ScanControl::default();
        stopped.cancel();
        let _reads = crate::private_nfs::cancel_scan_reads(&stopped);
        let error = crate::network_shares::read("nfs://127.0.0.1/photos/a.jpg").unwrap_err();
        assert!(!is_damaged_source(&error), "{error:#}");
    }

    #[test]
    fn network_photos_marked_before_stopped_reads_were_told_apart_get_another_try() {
        let folder = std::env::temp_dir().join(format!("pic-old-marks-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let preview = folder.join("a.jpg");
        fs::write(preview.with_extension("failed"), b"thumbnail decode failed v2\n").unwrap();

        assert!(!known_decode_failure("nfs://nas/photos/a.jpg", &preview));
        assert!(!known_decode_failure("smb://nas/photos/a.jpg", &preview));
        assert!(known_decode_failure("/photos/a.jpg", &preview));
        // A mark made from now on counts for network photos too.
        for path in ["nfs://nas/photos/a.jpg", "/photos/a.jpg"] {
            mark_decode_failure(path, &preview);
            assert!(known_decode_failure(path, &preview), "{path}");
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn videos_on_a_share_marked_when_long_films_failed_get_another_try() {
        let folder = std::env::temp_dir().join(format!("pic-old-clips-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let preview = folder.join("a.jpg");
        fs::write(preview.with_extension("failed"), b"thumbnail decode failed v3\n").unwrap();

        assert!(!known_decode_failure("nfs://nas/films/a.mp4", &preview));
        assert!(!known_decode_failure("smb://nas/films/a.avi", &preview));
        assert!(known_decode_failure("nfs://nas/photos/a.jpg", &preview));
        mark_decode_failure("nfs://nas/films/a.mp4", &preview);
        assert!(known_decode_failure("nfs://nas/films/a.mp4", &preview));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn legacy_offline_failure_marker_is_retried() {
        let fixture = Fixture::new(false);
        fs::create_dir_all(fixture.destination.parent().unwrap()).unwrap();
        fs::write(
            fixture.destination.with_extension("failed"),
            b"thumbnail generation failed\n",
        )
        .unwrap();
        fixture.reconnect();
        assert_eq!(recovery_items(vec![fixture.item.clone()]).0.len(), 1);
        assert!(fixture.create().unwrap().is_file());
        assert!(!fixture.destination.with_extension("failed").exists());
    }

    #[test]
    fn corrupt_online_source_is_still_suppressed() {
        let fixture = Fixture::new(false);
        fs::write(fixture.directory.join("photo.png"), b"not an image").unwrap();
        assert!(fixture.create().is_err());
        assert!(known_decode_failure(&fixture.item.0, &fixture.destination));
        assert_eq!(recovery_items(vec![fixture.item.clone()]), (vec![], 0));
    }
}

#[cfg(test)]
mod startup_recovery_tests {
    use super::*;
    #[test]
    #[cfg(target_os = "linux")]
    fn automatic_recovery_does_not_probe_each_network_photo() {
        let mut probes=0;
        let items=vec![
            ("nfs://offline.invalid/photos/a.jpg".into(),Some(1),Some(2)),
            ("smb://offline.invalid/photos/b.jpg".into(),Some(1),Some(2)),
        ];
        let (ready,offline)=recovery_items_with_probe(items,||false,|_| { probes+=1; false });
        assert_eq!(probes,0,"network previews belong to visible requests and durable imports");
        assert!(ready.is_empty());
        assert_eq!(offline,0,"deferring a network preview must not report an offline file");
    }
    #[test]
    fn stopping_recovery_avoids_further_source_probes() {
        let item=("/missing-startup-cancel-test.jpg".into(),Some(1),Some(2));
        let mut probes=0;
        let (ready,offline)=recovery_items_with_probe(vec![item],||true,|_| {probes+=1;true});
        assert!(ready.is_empty());
        assert_eq!((probes,offline),(0,0));
    }

    #[test]
    fn making_all_covers_network_photos_and_small_thumbnails_only_when_needed() {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) { set_high_quality_thumbnails_enabled(self.0); }
        }
        let _restore = Restore(high_quality_thumbnails_enabled());
        set_high_quality_thumbnails_enabled(true);
        let name = |photo: &str| format!("nfs://pic-test.invalid/{}/{photo}.jpg", std::process::id());
        let photo = |name: &str, size, long_edge| CataloguedPhoto {
            path: name.into(), mtime: Some(1), size_bytes: Some(size), long_edge: Some(long_edge),
        };
        let mut cached = Vec::new();
        for (photo, edge) in [("sharp", 640), ("small", 320), ("tiny-original", 300)] {
            let file = cache_path(&name(photo), Some(1), Some(9)).unwrap();
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            image::RgbImage::new(edge, 200).save(&file).unwrap();
            cached.push(file);
        }
        let photos = vec![
            photo(&name("new"), 9, 4000), photo(&name("sharp"), 9, 4000),
            photo(&name("small"), 9, 4000), photo(&name("tiny-original"), 9, 300),
            photo(&name("empty"), 0, 0), photo("nfs://asleep.invalid/a.jpg", 9, 4000),
        ];
        let (ready, offline) = all_missing_items(photos, || false, |path| path.contains("asleep"));
        cached.iter().for_each(|file| { let _ = fs::remove_file(file); });
        let ready: Vec<_> = ready.into_iter().map(|item| item.0).collect();
        assert_eq!((ready, offline), (vec![name("new"), name("small")], 1));
    }
}
