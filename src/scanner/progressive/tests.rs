use super::*;
use anyhow::Context;
use std::collections::HashMap;
use std::sync::atomic::AtomicUsize;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pic-progressive-{}-{unique}.db",
            std::process::id()
        ));
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(format!("{}-wal", self.0.display()));
        let _ = std::fs::remove_file(format!("{}-shm", self.0.display()));
    }
}

struct FakeSource {
    directories: HashMap<String, Vec<Record>>,
    blocked: Option<String>,
    release: Arc<AtomicBool>,
    visits: AtomicUsize,
    fail_directory: bool,
}
impl Source for FakeSource {
    fn available(&self, _: &str) -> bool {
        true
    }
    fn visit(
        &self,
        path: &str,
        control: &ScanControl,
        emit: &mut dyn FnMut(Record) -> bool,
    ) -> Result<()> {
        self.visits.fetch_add(1, Ordering::Relaxed);
        for record in self.directories.get(path).context("unexpected directory")? {
            if !emit(record.clone()) {
                return Ok(());
            }
        }
        if self.blocked.as_deref() == Some(path) {
            while !self.release.load(Ordering::Acquire) && !control.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if self.fail_directory {
            anyhow::bail!("directory disconnected");
        }
        Ok(())
    }
    fn metadata(&self, work: &db::NetworkWork) -> Result<db::PhotoMetadata> {
        Ok(db::PhotoMetadata {
            width: Some(6000),
            height: Some(4000),
            camera: Some("Test Camera".into()),
            mtime: work.mtime,
            size_bytes: work.size,
            ..Default::default()
        })
    }
    fn thumbnail(&self, _: &db::NetworkWork, _: &ScanControl) -> Result<bool> {
        Ok(true)
    }
}
/// Scan a fake share, without the end a real scan reports.
fn run_with_source(
    root: &str,
    database: &Path,
    events: Option<&mpsc::Sender<ScanEvent>>,
    control: &ScanControl,
    resume: bool,
    source: Arc<dyn Source>,
) -> Result<Scanned> {
    let mut scanned = Scanned::default();
    super::run_with_source(
        root,
        database,
        events,
        control,
        resume,
        source,
        &mut scanned,
    )?;
    Ok(scanned)
}
fn photo_record(path: &str) -> Record {
    Record {
        path: path.into(),
        name: path.rsplit('/').next().unwrap().into(),
        is_dir: false,
        mtime: Some(10),
        size: Some(100),
    }
}
fn source(records: Vec<Record>, blocked: Option<&str>, fail: bool) -> Arc<FakeSource> {
    Arc::new(FakeSource {
        directories: HashMap::from([("nfs://nas/photos".into(), records)]),
        blocked: blocked.map(str::to_owned),
        release: Arc::new(AtomicBool::new(false)),
        visits: AtomicUsize::new(0),
        fail_directory: fail,
    })
}

#[test]
fn first_photo_is_committed_while_directory_listing_is_still_blocked() {
    let fixture = Fixture::new();
    let source = source(
        vec![photo_record("nfs://nas/photos/first.jpg")],
        Some("nfs://nas/photos"),
        false,
    );
    let (sender, receiver) = std::sync::mpsc::channel();
    let control = ScanControl::default();
    let worker_control = control.clone();
    let database = fixture.0.clone();
    let worker_source = source.clone();
    let worker = std::thread::spawn(move || {
        run_with_source(
            "nfs://nas/photos",
            &database,
            Some(&sender),
            &worker_control,
            false,
            worker_source,
        )
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut visible = false;
    while Instant::now() < deadline {
        if let Ok(ScanEvent::PhotosIndexed { photos, .. }) =
            receiver.recv_timeout(Duration::from_millis(100))
        {
            assert_eq!(photos[0].photo.path, "nfs://nas/photos/first.jpg");
            let connection = db::open_existing(&fixture.0).unwrap();
            assert_eq!(db::photos(&connection, None, false, None).unwrap().len(), 1);
            visible = true;
            break;
        }
    }
    control.cancel();
    source.release.store(true, Ordering::Release);
    assert!(worker.join().unwrap().is_ok());
    assert!(
        visible,
        "partial catalog batch must flush before the directory finishes"
    );
}

/// A local import interrupts a network import in the middle of a folder and
/// the scan job starts it again after: every photo arrives, none is dropped.
#[test]
fn an_interrupted_import_continues_to_completion() {
    let fixture = Fixture::new();
    let root = "nfs://nas/photos";
    let records = vec![
        photo_record("nfs://nas/photos/first.jpg"),
        photo_record("nfs://nas/photos/second.jpg"),
    ];
    let run = |control: &ScanControl, resume, source: Arc<FakeSource>| {
        let (sender, receiver) = std::sync::mpsc::channel();
        let (database, worker) = (fixture.0.clone(), control.clone());
        let thread = std::thread::spawn(move || {
            run_with_source(root, &database, Some(&sender), &worker, resume, source)
        });
        (thread, receiver)
    };

    let control = ScanControl::default();
    let (thread, events) = run(
        &control,
        true,
        source(records[..1].to_vec(), Some(root), false),
    );
    while !matches!(
        events.recv_timeout(Duration::from_secs(3)).unwrap(),
        ScanEvent::PhotosIndexed { .. }
    ) {}
    control.interrupt();
    assert!(thread.join().unwrap().unwrap().stopped);
    let connection = db::open_existing(&fixture.0).unwrap();
    assert_eq!(db::resumable_network_imports(&connection).unwrap(), [root]);

    let (thread, _events) = run(&ScanControl::default(), true, source(records, None, false));
    let scanned = thread.join().unwrap().unwrap();
    assert!(!scanned.stopped);
    assert_eq!(scanned.failed, 0);
    assert_eq!(db::photos(&connection, None, false, None).unwrap().len(), 2);
    assert!(db::resumable_network_imports(&connection)
        .unwrap()
        .is_empty());
}

#[test]
fn incomplete_listing_keeps_committed_photos_and_never_reconciles_deletions() {
    let fixture = Fixture::new();
    let connection = db::open_existing(&fixture.0).unwrap();
    let folder = db::mark_import_root(&connection, "nfs://nas/photos").unwrap();
    db::upsert_photo(
        &connection,
        Path::new("nfs://nas/photos/old.jpg"),
        Some(folder),
        &db::PhotoMetadata::default(),
    )
    .unwrap();
    let source = source(vec![photo_record("nfs://nas/photos/new.jpg")], None, true);
    run_with_source(
        "nfs://nas/photos",
        &fixture.0,
        None,
        &ScanControl::default(),
        false,
        source,
    )
    .unwrap();
    assert_eq!(db::photos(&connection, None, false, None).unwrap().len(), 2);
    assert_eq!(
        db::resumable_network_imports(&connection).unwrap(),
        vec!["nfs://nas/photos"]
    );
}

/// An import of `nfs://nas/photos` that stopped after listing the top folder.
/// The library knows `old.jpg` and `gone.jpg` there, neither of them listed.
fn half_listed_import(fixture: &Fixture) -> Connection {
    let connection = db::open_existing(&fixture.0).unwrap();
    let root = "nfs://nas/photos";
    let folder = db::mark_import_root(&connection, root).unwrap();
    db::start_network_job(&connection, root, false).unwrap();
    db::catalog_network_directory(&connection, root, root, None).unwrap();
    db::catalog_network_directory(&connection, root, "nfs://nas/photos/remaining", Some(root))
        .unwrap();
    connection
        .execute(
            "UPDATE network_import_dirs SET state='done' WHERE path=?1",
            [root],
        )
        .unwrap();
    for name in ["old.jpg", "gone.jpg"] {
        db::upsert_photo(
            &connection,
            &Path::new(root).join(name),
            Some(folder),
            &db::PhotoMetadata::default(),
        )
        .unwrap();
    }
    connection
}

fn shown_names(connection: &Connection) -> Vec<String> {
    let mut names: Vec<_> = db::photos(connection, None, false, None)
        .unwrap()
        .iter()
        .map(|photo| photo.path.rsplit('/').next().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_continued_import_lists_the_share_again_before_photos_count_as_gone() {
    let root = "nfs://nas/photos";
    let remaining = (
        "nfs://nas/photos/remaining".to_owned(),
        vec![photo_record("nfs://nas/photos/remaining/new.jpg")],
    );
    let top = vec![
        photo_record("nfs://nas/photos/old.jpg"),
        Record {
            is_dir: true,
            ..photo_record("nfs://nas/photos/remaining")
        },
    ];
    // With the top folder readable, and with a share that fails on it.
    for (readable, shown, visits) in [
        (true, vec!["new.jpg", "old.jpg"], 3),
        (false, vec!["gone.jpg", "new.jpg", "old.jpg"], 2),
    ] {
        let fixture = Fixture::new();
        let connection = half_listed_import(&fixture);
        let mut directories = HashMap::from([remaining.clone()]);
        if readable {
            directories.insert(root.into(), top.clone());
        }
        let source = Arc::new(FakeSource {
            directories,
            blocked: None,
            release: Arc::new(AtomicBool::new(true)),
            visits: AtomicUsize::new(0),
            fail_directory: false,
        });
        run_with_source(
            root,
            &fixture.0,
            None,
            &ScanControl::default(),
            true,
            source.clone(),
        )
        .unwrap();
        // The continued part reads only the folder that was left.
        assert_eq!(source.visits.load(Ordering::Relaxed), visits);
        assert_eq!(shown_names(&connection), shown, "readable={readable}");
        assert!(db::resumable_network_imports(&connection)
            .unwrap()
            .is_empty());
    }
}

#[test]
fn completed_scan_enriches_once_and_unchanged_refresh_skips_original_reads() {
    let fixture = Fixture::new();
    let source = source(vec![photo_record("nfs://nas/photos/a.jpg")], None, false);
    assert_eq!(
        run_with_source(
            "nfs://nas/photos",
            &fixture.0,
            None,
            &ScanControl::default(),
            false,
            source.clone()
        )
        .unwrap()
        .imported,
        1
    );
    let connection = db::open_existing(&fixture.0).unwrap();
    let rows = db::photos(&connection, None, false, None).unwrap();
    assert_eq!(rows[0].camera.as_deref(), Some("Test Camera"));
    assert_eq!(rows[0].width, Some(6000));
    assert!(db::next_network_work(&connection, "nfs://nas/photos", 1)
        .unwrap()
        .is_none());
    assert_eq!(
        run_with_source(
            "nfs://nas/photos",
            &fixture.0,
            None,
            &ScanControl::default(),
            false,
            source
        )
        .unwrap()
        .imported,
        0
    );
    assert_eq!(db::photos(&connection, None, false, None).unwrap().len(), 1);
}

#[test]
fn cancellation_releases_a_producer_waiting_on_a_full_queue() {
    let control = ScanControl::default();
    let producer_control = control.clone();
    let (sender, _receiver) = mpsc::sync_channel(1);
    sender.send(1).unwrap();
    let worker = std::thread::spawn(move || send_bounded(&sender, 2, &producer_control));
    control.cancel();
    assert!(!worker.join().unwrap());
}

#[test]
fn successful_fresh_scan_reconciles_missing_photos_and_nested_folders() {
    let fixture = Fixture::new();
    let connection = db::open_existing(&fixture.0).unwrap();
    let root = "nfs://nas/photos";
    let folder = db::mark_import_root(&connection, root).unwrap();
    let missing =
        db::insert_discovered_folder(&connection, "nfs://nas/photos/missing", folder).unwrap();
    db::upsert_photo(
        &connection,
        Path::new("nfs://nas/photos/missing/old.jpg"),
        Some(missing),
        &db::PhotoMetadata::default(),
    )
    .unwrap();
    let source = source(vec![photo_record("nfs://nas/photos/a.jpg")], None, false);
    run_with_source(
        root,
        &fixture.0,
        None,
        &ScanControl::default(),
        false,
        source,
    )
    .unwrap();
    assert_eq!(db::photos(&connection, None, false, None).unwrap().len(), 1);
    assert!(!db::folder_exists(&connection, missing).unwrap());
}

struct DisconnectSource {
    inner: Arc<FakeSource>,
    probes: AtomicUsize,
    reads: AtomicUsize,
    stop: Option<ScanControl>,
}
impl Source for DisconnectSource {
    fn available(&self, _: &str) -> bool {
        if let Some(control) = &self.stop {
            control.cancel();
            return false;
        }
        self.probes.fetch_add(1, Ordering::Relaxed) == 0
    }
    fn visit(
        &self,
        path: &str,
        control: &ScanControl,
        emit: &mut dyn FnMut(Record) -> bool,
    ) -> Result<()> {
        self.inner.visit(path, control, emit)
    }
    fn metadata(&self, _: &db::NetworkWork) -> Result<db::PhotoMetadata> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        anyhow::bail!("share disconnected")
    }
    fn thumbnail(&self, _: &db::NetworkWork, _: &ScanControl) -> Result<bool> {
        anyhow::bail!("share disconnected")
    }
}

#[test]
fn share_loss_suspends_without_draining_pending_metadata() {
    let fixture = Fixture::new();
    let source = Arc::new(DisconnectSource {
        inner: source(
            (0..256)
                .map(|i| photo_record(&format!("nfs://nas/photos/{i}.jpg")))
                .collect(),
            None,
            false,
        ),
        probes: AtomicUsize::new(0),
        reads: AtomicUsize::new(0),
        stop: None,
    });
    run_with_source(
        "nfs://nas/photos",
        &fixture.0,
        None,
        &ScanControl::default(),
        false,
        source.clone(),
    )
    .unwrap();
    assert_eq!(source.reads.load(Ordering::Relaxed), 1);
    let connection = Connection::open(&fixture.0).unwrap();
    let status: String = connection
        .query_row("SELECT status FROM network_import_jobs", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(status, "waiting");
    assert!(db::next_network_work(&connection, "nfs://nas/photos", 1)
        .unwrap()
        .is_some());
}

#[test]
fn stop_during_unavailable_probe_stays_paused() {
    let fixture = Fixture::new();
    let control = ScanControl::default();
    let source = Arc::new(DisconnectSource {
        inner: source(vec![], None, false),
        probes: AtomicUsize::new(0),
        reads: AtomicUsize::new(0),
        stop: Some(control.clone()),
    });
    run_with_source(
        "nfs://nas/photos",
        &fixture.0,
        None,
        &control,
        false,
        source,
    )
    .unwrap();
    let connection = Connection::open(&fixture.0).unwrap();
    assert!(db::resumable_network_imports(&connection)
        .unwrap()
        .is_empty());
    let status: String = connection
        .query_row("SELECT status FROM network_import_jobs", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(status, "paused");
}

#[test]
fn committed_subfolders_are_published_before_enrichment_finishes() {
    let fixture = Fixture::new();
    let source = source(
        vec![Record {
            path: "nfs://nas/photos/child".into(),
            name: "child".into(),
            is_dir: true,
            mtime: None,
            size: None,
        }],
        Some("nfs://nas/photos"),
        false,
    );
    let control = ScanControl::default();
    let worker_control = control.clone();
    let database = fixture.0.clone();
    let (sender, receiver) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        run_with_source(
            "nfs://nas/photos",
            &database,
            Some(&sender),
            &worker_control,
            false,
            source,
        )
    });
    let mut published = false;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Ok(ScanEvent::FolderStarted { folder }) =
            receiver.recv_timeout(Duration::from_millis(100))
        {
            if folder.path.ends_with("/child") {
                published = true;
                break;
            }
        }
    }
    control.cancel();
    worker.join().unwrap().unwrap();
    assert!(
        published,
        "child folder must be browsable while discovery is blocked"
    );
}

struct StopDuringMetadata {
    control: ScanControl,
    probes: AtomicUsize,
    thumbnails: AtomicUsize,
}
impl Source for StopDuringMetadata {
    fn available(&self, _: &str) -> bool {
        self.probes.fetch_add(1, Ordering::Relaxed);
        true
    }
    fn visit(&self, _: &str, _: &ScanControl, emit: &mut dyn FnMut(Record) -> bool) -> Result<()> {
        emit(photo_record("nfs://nas/photos/a.jpg"));
        Ok(())
    }
    fn metadata(&self, _: &db::NetworkWork) -> Result<db::PhotoMetadata> {
        self.control.cancel();
        anyhow::bail!("read cancelled")
    }
    fn thumbnail(&self, _: &db::NetworkWork, _: &ScanControl) -> Result<bool> {
        self.thumbnails.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    }
}
#[test]
fn stop_during_metadata_does_not_start_another_network_probe_or_thumbnail() {
    let fixture = Fixture::new();
    let control = ScanControl::default();
    let source = Arc::new(StopDuringMetadata {
        control: control.clone(),
        probes: AtomicUsize::new(0),
        thumbnails: AtomicUsize::new(0),
    });
    run_with_source(
        "nfs://nas/photos",
        &fixture.0,
        None,
        &control,
        false,
        source.clone(),
    )
    .unwrap();
    assert_eq!(
        source.probes.load(Ordering::Relaxed),
        1,
        "Stop must avoid an additional blocking availability RPC"
    );
    assert_eq!(source.thumbnails.load(Ordering::Relaxed), 0);
    let connection = Connection::open(&fixture.0).unwrap();
    assert!(db::resumable_network_imports(&connection)
        .unwrap()
        .is_empty());
}

#[test]
fn a_share_that_lists_nothing_keeps_its_photos_and_edits() {
    let fixture = Fixture::new();
    let connection = db::open_existing(&fixture.0).unwrap();
    let root = "nfs://nas/photos";
    db::mark_import_root(&connection, root).unwrap();
    let refresh = |records| {
        let (sender, receiver) = mpsc::channel();
        run_with_source(
            root,
            &fixture.0,
            Some(&sender),
            &ScanControl::default(),
            false,
            source(records, None, false),
        )
        .unwrap();
        drop(sender);
        receiver
            .iter()
            .any(|event| matches!(event, ScanEvent::Failed { path, .. } if path == Path::new(root)))
    };
    refresh(vec![photo_record("nfs://nas/photos/a.jpg")]);
    let id = db::photos(&connection, None, false, None).unwrap()[0].id;
    db::set_edit_recipe(&connection, id, r#"{"exposure":0.5}"#).unwrap();

    let reported = refresh(vec![]);

    let photos = db::photos(&connection, None, false, None).unwrap();
    assert_eq!(photos.len(), 1);
    assert_eq!(photos[0].edit_recipe, r#"{"exposure":0.5}"#);
    assert!(reported, "the scan says the share listed nothing");
}

#[test]
fn photos_renamed_on_a_share_keep_their_edits() {
    let fixture = Fixture::new();
    let connection = db::open_existing(&fixture.0).unwrap();
    let root = "nfs://nas/photos";
    db::mark_import_root(&connection, root).unwrap();
    let refresh = |records| {
        run_with_source(
            root,
            &fixture.0,
            None,
            &ScanControl::default(),
            false,
            source(records, None, false),
        )
        .unwrap();
    };
    refresh(vec![photo_record("nfs://nas/photos/a.jpg")]);
    let id = db::photos(&connection, None, false, None).unwrap()[0].id;
    db::set_edit_recipe(&connection, id, r#"{"exposure":0.5}"#).unwrap();

    refresh(vec![photo_record("nfs://nas/photos/b.jpg")]);

    let photos = db::photos(&connection, None, false, None).unwrap();
    assert_eq!(photos.len(), 1);
    assert_eq!(photos[0].id, id);
    assert_eq!(photos[0].path, "nfs://nas/photos/b.jpg");
    assert_eq!(photos[0].edit_recipe, r#"{"exposure":0.5}"#);
}

#[test]
fn a_scan_waits_its_turn_while_something_else_keeps_saving() {
    let fixture = Fixture::new();
    let connection = db::open_existing(&fixture.0).unwrap();
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .unwrap();
    let root = "nfs://nas/photos";
    db::mark_import_root(&connection, root).unwrap();
    let names = (0..100).map(|index| format!("{root}/{index}.jpg"));
    let source = source(names.map(|name| photo_record(&name)).collect(), None, false);

    let done = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            let other = db::open_existing(&fixture.0).unwrap();
            other.busy_timeout(Duration::from_secs(10)).unwrap();
            let mut count = 0;
            while !done.load(Ordering::Acquire) {
                count += 1;
                db::set_setting(&other, "stress", &count.to_string()).unwrap();
            }
        });
        let result = run_with_source(
            root,
            &fixture.0,
            None,
            &ScanControl::default(),
            false,
            source,
        );
        done.store(true, Ordering::Release);
        result
    });

    assert_eq!(result.unwrap().imported, 100);
}

#[test]
fn a_refresh_reports_the_photos_it_left_as_they_were() {
    let fixture = Fixture::new();
    let root = "nfs://nas/photos";
    let known = photo_record("nfs://nas/photos/known.jpg");
    let changed = photo_record("nfs://nas/photos/changed.jpg");
    let skipped = |records: Vec<Record>| {
        let (sender, receiver) = std::sync::mpsc::channel();
        run_with_source(
            root,
            &fixture.0,
            Some(&sender),
            &ScanControl::default(),
            false,
            source(records, None, false),
        )
        .unwrap();
        drop(sender);
        receiver
            .iter()
            .filter_map(|event| match event {
                ScanEvent::FilesSkipped { paths } => Some(paths),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>()
    };

    assert!(skipped(vec![known.clone(), changed.clone()]).is_empty());
    let new = photo_record("nfs://nas/photos/new.jpg");
    let changed = Record {
        size: Some(101),
        ..changed
    };
    assert_eq!(
        skipped(vec![known.clone(), changed, new]),
        [PathBuf::from(&known.path)]
    );
}

/// Each file's details wait until a second file's are read beside them.
struct InPairs(std::sync::Mutex<usize>, std::sync::Condvar);
impl Source for InPairs {
    fn available(&self, _: &str) -> bool {
        true
    }
    fn visit(&self, _: &str, _: &ScanControl, emit: &mut dyn FnMut(Record) -> bool) -> Result<()> {
        for name in ["a", "b", "c", "d"] {
            emit(photo_record(&format!("nfs://nas/photos/{name}.jpg")));
        }
        Ok(())
    }
    fn metadata(&self, _: &db::NetworkWork) -> Result<db::PhotoMetadata> {
        let mut reading = self.0.lock().unwrap();
        *reading += 1;
        self.1.notify_all();
        let wait = Duration::from_secs(2);
        let (_reading, waited) = self
            .1
            .wait_timeout_while(reading, wait, |reading| *reading < 2)
            .unwrap();
        anyhow::ensure!(!waited.timed_out(), "read alone");
        Ok(db::PhotoMetadata::default())
    }
    fn thumbnail(&self, _: &db::NetworkWork, _: &ScanControl) -> Result<bool> {
        Ok(true)
    }
}

#[test]
fn details_of_several_files_are_read_side_by_side() {
    let fixture = Fixture::new();
    let scanned = run_with_source(
        "nfs://nas/photos",
        &fixture.0,
        None,
        &ScanControl::default(),
        false,
        Arc::new(InPairs(Default::default(), Default::default())),
    )
    .unwrap();
    assert_eq!((scanned.imported, scanned.failed), (4, 0));
}
