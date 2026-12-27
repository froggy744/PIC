//! Times a first import and a refresh of real photos. Read only for them:
//! they are linked into a temporary folder; set a temporary `XDG_CACHE_HOME`.
use super::*;

/// `PIC_BENCH_PHOTOS`: a folder of photos; `PIC_BENCH_COUNT`: how many.
#[test]
#[ignore = "benchmark: needs PIC_BENCH_PHOTOS and a temporary XDG_CACHE_HOME"]
fn refresh_benchmark() {
    let source = std::env::var("PIC_BENCH_PHOTOS").expect("PIC_BENCH_PHOTOS");
    let count = std::env::var("PIC_BENCH_COUNT")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(300);
    let cache = thumbnail::cache_dir().unwrap();
    assert!(
        cache.starts_with(std::env::temp_dir()),
        "set a temporary XDG_CACHE_HOME"
    );
    let work = std::env::temp_dir().join(format!("pic-refresh-bench-{}", std::process::id()));
    let photos = work.join("photos");
    std::fs::create_dir_all(&photos).unwrap();
    let mut files: Vec<_> = std::fs::read_dir(source)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| supported(path))
        .collect();
    files.sort();
    for file in files.iter().take(count) {
        std::os::unix::fs::symlink(file, photos.join(file.file_name().unwrap())).unwrap();
    }
    let database = work.join("library.db");
    drop(db::open(&database).unwrap());
    let read = || {
        let io = std::fs::read_to_string("/proc/self/io").unwrap();
        let line = io.lines().next().unwrap();
        line.rsplit(' ').next().unwrap().parse::<u64>().unwrap() / 1_000_000
    };
    for pass in ["first import", "refresh without thumbnails", "refresh"] {
        let (began, before) = (std::time::Instant::now(), read());
        let control = ScanControl::default();
        let scanned =
            scan_with_control(photos.to_str().unwrap(), &database, None, &control).unwrap();
        let (indexed, indexed_mb) = (began.elapsed(), read() - before);
        let began = std::time::Instant::now();
        let made = thumbnail::create_many_cancellable(&scanned.thumbnails, || false, |_| {});
        let failed = made.iter().flatten().filter(|made| made.is_err()).count();
        eprintln!(
            "PIC_BENCH {pass}: index {} ms, {indexed_mb} MB, {} updated; {} thumbnails {} ms, {failed} failed",
            indexed.as_millis(),
            scanned.imported,
            made.len(),
            began.elapsed().as_millis(),
        );
        if pass == "first import" {
            let _ = std::fs::remove_dir_all(cache.join("files"));
        }
    }
    std::fs::remove_dir_all(work).unwrap();
}

/// Trial (#4): a first import with thumbnails after indexing, or, with
/// `PIC_BENCH_OVERLAP`, made for each group of photos once it is indexed.
#[test]
#[ignore = "benchmark: needs PIC_BENCH_PHOTOS and a temporary XDG_CACHE_HOME"]
fn overlap_trial() {
    let photos = std::env::var("PIC_BENCH_PHOTOS").expect("PIC_BENCH_PHOTOS");
    let cache = thumbnail::cache_dir().unwrap();
    assert!(
        cache.starts_with(std::env::temp_dir()),
        "set a temporary XDG_CACHE_HOME"
    );
    let database = cache.join("trial.db");
    drop(db::open(&database).unwrap());
    let control = ScanControl::default();
    let first = std::sync::OnceLock::new();
    let began = std::time::Instant::now();
    let make = |items: &[_]| {
        let made = thumbnail::create_many_cancellable(
            items,
            || false,
            |_| {
                first.get_or_init(|| began.elapsed());
            },
        );
        made.iter().flatten().filter(|made| made.is_ok()).count()
    };
    let overlap = std::env::var_os("PIC_BENCH_OVERLAP").is_some();
    let (made, indexed) = if overlap {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let make = &make;
            let maker = scope.spawn(move || {
                let mut made = 0;
                while let Ok(event) = receiver.recv() {
                    let items: Vec<_> = std::iter::once(event)
                        .chain(receiver.try_iter())
                        .filter_map(|event| match event {
                            ScanEvent::PhotosIndexed { photos, .. } => Some(photos),
                            _ => None,
                        })
                        .flatten()
                        .map(|indexed| {
                            let photo = indexed.photo;
                            (photo.path, photo.mtime, photo.size_bytes)
                        })
                        .collect();
                    made += make(&items);
                }
                made
            });
            scan_with_control(&photos, &database, Some(&sender), &control).unwrap();
            let indexed = began.elapsed();
            drop(sender);
            (maker.join().unwrap(), indexed)
        })
    } else {
        let scanned = scan_with_control(&photos, &database, None, &control).unwrap();
        let indexed = began.elapsed();
        (make(&scanned.thumbnails), indexed)
    };
    eprintln!(
        "PIC_BENCH overlap={overlap}: indexed {} ms, first thumbnail {} ms, all {made} done {} ms",
        indexed.as_millis(),
        first.get().unwrap().as_millis(),
        began.elapsed().as_millis(),
    );
}
