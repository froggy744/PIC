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

/// A whole first import as the window starts it, previews included.
#[test]
#[ignore = "benchmark: needs PIC_BENCH_PHOTOS and a temporary XDG_CACHE_HOME"]
fn first_import_benchmark() {
    let photos = std::env::var("PIC_BENCH_PHOTOS").expect("PIC_BENCH_PHOTOS");
    let cache = thumbnail::cache_dir().unwrap();
    assert!(
        cache.starts_with(std::env::temp_dir()),
        "set a temporary XDG_CACHE_HOME"
    );
    let database = cache.join("bench.db");
    drop(db::open(&database).unwrap());
    let (events, received) = std::sync::mpsc::channel();
    let began = std::time::Instant::now();
    let _control = spawn_scan_mode(photos, database, events, false);
    let (mut first, mut indexed, mut made) = (None, None, 0);
    for event in received {
        match event {
            ScanEvent::ThumbnailCreated { .. } => {
                first.get_or_insert_with(|| began.elapsed());
                made += 1;
            }
            ScanEvent::IndexingFinished { .. } => indexed = Some(began.elapsed()),
            ScanEvent::Failed { path, error } => eprintln!("{}: {error}", path.display()),
            _ => {}
        }
    }
    eprintln!(
        "PIC_BENCH import: indexed {} ms, first thumbnail {} ms, all {made} done {} ms",
        indexed.unwrap().as_millis(),
        first.unwrap().as_millis(),
        began.elapsed().as_millis(),
    );
}
