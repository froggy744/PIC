/// The current decode is allowed to complete, but no further source image is
/// opened after cancellation. This keeps Stop responsive without leaving a
/// half-written thumbnail (writes happen only at the end of `create`).
pub fn create_many_cancellable(
    items: &[(String, Option<i64>, Option<i64>)],
    cancelled: impl Fn() -> bool + Sync,
    completed: impl Fn(&str) + Sync,
) -> Vec<Option<Result<PathBuf>>> {
    use rayon::prelude::*;

    let available = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4);
    let mut results: Vec<Option<Result<PathBuf>>> = items.iter().map(|_| None).collect();
    for BatchPass { workers, members } in batch_passes(items, available) {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_THUMBNAIL bulk_start cancellable=true items={} workers={workers}", members.len());
        }
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .expect("thumbnail worker pool should be constructible");
        let made: Vec<_> = pool.install(|| {
            members
                .par_iter()
                .map(|&index| {
                    let (path, mtime, size) = &items[index];
                    // Visible tiles go first, and scrolling keeps its cores:
                    // meanwhile one worker goes on.
                    while !cancelled()
                        && (priority_pending_count() > 0
                            || crate::grid::motion::scrolling()
                                && rayon::current_thread_index() != Some(0))
                    {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    if cancelled() {
                        return None;
                    }
                    let result = create(path, *mtime, *size);
                    completed(path);
                    Some(result)
                })
                .collect()
        });
        for (index, result) in members.into_iter().zip(made) {
            results[index] = result;
        }
    }
    results
}

/// Photos of a batch that are made together, by their place in the batch.
#[derive(Debug, PartialEq, Eq)]
struct BatchPass {
    workers: usize,
    members: Vec<usize>,
}

/// Whether a batch makes this photo's thumbnail alone and after the others:
/// a local RAW without a NEF's camera JPEG, see [`batch_passes`].
pub fn made_one_at_a_time(path: &str) -> bool {
    #[cfg(target_os = "linux")]
    if crate::network_shares::private(path) {
        return false;
    }
    is_raw(path) && !is_nikon_raw(path)
}

/// Split a batch by what a thumbnail costs. The pools are capped, not the
/// whole machine, because each thumbnail also reads its original.
fn batch_passes(
    items: &[(String, Option<i64>, Option<i64>)],
    available: usize,
) -> Vec<BatchPass> {
    // A network drive gives the same however many read at once.
    #[cfg(target_os="linux")]
    if items.iter().any(|(path,_,_)| crate::network_shares::private(path)) {
        return vec![BatchPass { workers: available.clamp(1, 4), members: (0..items.len()).collect() }];
    }
    // Other RAW files may need their sensor data developed, which takes
    // seconds and hundreds of megabytes each: one at a time, and last. A
    // NEF's thumbnail comes from the camera JPEG inside it.
    let (heavy, light): (Vec<usize>, Vec<usize>) = (0..items.len())
        .partition(|&index| made_one_at_a_time(&items[index].0));
    let nef = light.iter().any(|&index| is_nikon_raw(&items[index].0));
    // Four were four times as fast as one; more leaves too little for the
    // gallery's own workers.
    let light_workers = if nef { available.clamp(1, 4) } else { available.clamp(2, 8) };
    [(light_workers, light), (1, heavy)]
        .into_iter()
        .filter(|(_, members)| !members.is_empty())
        .map(|(workers, members)| BatchPass { workers, members })
        .collect()
}

pub fn clear_cache() -> Result<()> {
    let _cache_guard = cache_maintenance_guard()?;
    let traced = std::env::var_os("PIC_LIBRARY_MAINTENANCE_TRACE").is_some();
    let started = std::time::Instant::now();
    let directory = cache_dir()?;
    if !directory.is_dir() {
        if traced {
            eprintln!("PIC_LIBRARY_MAINTENANCE action=clear_cache phase=complete files=0 dirs=0 elapsed_ms={}", started.elapsed().as_millis());
        }
        return Ok(());
    }

    let mut files_removed = 0usize;
    let mut dirs_removed = 0usize;
    for entry in fs::read_dir(&directory)
        .with_context(|| format!("could not read thumbnail cache {}", directory.display()))?
    {
        let path = entry
            .with_context(|| format!("could not inspect thumbnail cache {}", directory.display()))?
            .path();
        if path.is_file() {
            fs::remove_file(&path)
                .with_context(|| format!("could not remove cache file {}", path.display()))?;
            files_removed += 1;
        } else if path.file_name().is_some_and(|name| name == "files") {
            // Only the thumbnail shard root is cleared. Other cache siblings
            // are not originals and must remain outside this operation.
            fs::remove_dir_all(&path)
                .with_context(|| format!("could not remove thumbnail shard {}", path.display()))?;
            dirs_removed += 1;
        }
    }
    if traced {
        eprintln!("PIC_LIBRARY_MAINTENANCE action=clear_cache phase=complete files={files_removed} dirs={dirs_removed} elapsed_ms={}", started.elapsed().as_millis());
    }
    Ok(())
}

fn resize_with_max(source: image::RgbImage, max_edge: u32) -> Result<image::RgbImage> {
    let (width, height) = source.dimensions();
    let scale = max_edge as f64 / width.max(height) as f64;
    let scale = if max_edge > NORMAL_THUMBNAIL_SIZE { scale.min(1.0) } else { scale };
    let destination_width = ((width as f64 * scale).round() as u32).max(1);
    let destination_height = ((height as f64 * scale).round() as u32).max(1);
    let source_image = Image::from_vec_u8(width, height, source.into_raw(), PixelType::U8x3)?;
    let mut destination_image = Image::new(destination_width, destination_height, PixelType::U8x3);
    // Bilinear is substantially faster for small gallery thumbnails while
    // remaining smooth at the 320px cache size. Lanczos3 made refreshes
    // unnecessarily expensive, especially for 4K source photos.
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Box));
    Resizer::new().resize(&source_image, &mut destination_image, &options)?;
    let image = image::RgbImage::from_raw(
        destination_width,
        destination_height,
        destination_image.into_vec(),
    )
    .context("thumbnail resizer returned an invalid buffer")?;
    Ok(image)
}

#[cfg(test)]
mod batch_tests {
    use super::*;

    fn items(names: &[&str]) -> Vec<(String, Option<i64>, Option<i64>)> {
        names.iter().map(|name| ((*name).to_owned(), None, None)).collect()
    }

    #[test]
    fn only_raw_files_without_a_nikon_preview_are_made_one_at_a_time() {
        let passes = |names: &[&str], available| {
            batch_passes(&items(names), available)
                .into_iter()
                .map(|pass| (pass.workers, pass.members))
                .collect::<Vec<_>>()
        };
        assert_eq!(passes(&[], 12), []);
        assert_eq!(passes(&["/a.jpg", "/b.heic"], 12), [(8, vec![0, 1])]);
        assert_eq!(passes(&["/a.NEF", "/b.jpg"], 12), [(4, vec![0, 1])]);
        assert_eq!(passes(&["/a.NEF"], 2), [(2, vec![0])]);
        assert_eq!(
            passes(&["/a.dng", "/b.jpg", "/c.cr2", "/d.nef"], 12),
            [(4, vec![1, 3]), (1, vec![0, 2])]
        );
        #[cfg(target_os = "linux")]
        assert_eq!(passes(&["nfs://nas/a.dng", "nfs://nas/b.jpg"], 12), [(4, vec![0, 1])]);
    }

    #[test]
    fn results_keep_the_order_of_the_batch() {
        let folder = std::env::temp_dir().join(format!("pic-batch-order-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let photo = folder.join("b.png");
        image::RgbImage::new(16, 12).save(&photo).unwrap();
        let photo = photo.to_str().unwrap();
        // The RAW files, made last, do not exist.
        let items = items(&["/none/a.dng", photo, "/none/c.cr2"]);
        let results = create_many_cancellable(&items, || false, |_| {});
        let made: Vec<_> = results.iter().map(|result| result.as_ref().unwrap().as_ref().ok()).collect();
        let thumbnail = cache_path(photo, None, None).unwrap();
        assert_eq!(made, [None, Some(&thumbnail), None]);
        fs::remove_file(thumbnail).unwrap();
        fs::remove_dir_all(folder).unwrap();
    }
}

#[cfg(test)]
mod viewer_tests {
    use super::*;

    #[test]
    fn viewer_target_fits_landscape_viewport() {
        assert_eq!(
            viewer_target_dimensions(6016, 4016, 1, 940, 698),
            (940, 628)
        );
    }

    #[test]
    fn viewer_target_accounts_for_exif_axis_swap() {
        assert_eq!(
            viewer_target_dimensions(6016, 4016, 8, 940, 698),
            (698, 466)
        );
    }

    #[test]
    fn viewer_target_never_upscales_small_images() {
        assert_eq!(viewer_target_dimensions(226, 320, 1, 940, 698), (226, 320));
    }

    #[test]
    fn unbounded_viewer_target_keeps_all_raw_preview_pixels() {
        assert_eq!(
            viewer_target_dimensions(6016, 4016, 1, u32::MAX, u32::MAX),
            (6016, 4016)
        );
    }

    #[test]
    fn viewer_jpeg_scale_uses_smallest_sufficient_dct_size() {
        let (scale, label) = native_scale_for_dimensions(6016, 4016, 698, 466);
        assert_eq!(label, "1/8");
        assert_eq!((scale.scale(6016), scale.scale(4016)), (752, 502));

        let (scale, label) = native_scale_for_dimensions(6016, 4016, 3114, 2079);
        assert_eq!(label, "5/8");
        assert_eq!((scale.scale(6016), scale.scale(4016)), (3760, 2510));
    }

    #[test]
    fn decodes_requested_heif_fixture() {
        let Some(path) = std::env::var_os("PICASA_TEST_HEIF") else {
            return;
        };
        let bytes = std::fs::read(&path).unwrap();
        let decoded = decode_heif(&bytes).unwrap();
        assert!(decoded.source_width > 0);
        assert!(decoded.source_height > 0);
        assert_eq!(decoded.image.width(), decoded.source_width);
        assert_eq!(decoded.image.height(), decoded.source_height);
        assert_eq!(
            dimensions(path.to_string_lossy().as_ref(), &bytes).unwrap(),
            (decoded.source_width, decoded.source_height)
        );
        let viewer = decode_for_viewer(path.to_string_lossy().as_ref(), 32, 32).unwrap();
        assert!(viewer.width() <= 32);
        assert!(viewer.height() <= 32);
    }
}
