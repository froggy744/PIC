//! Library statistics for the Library Manager (issue #284).
//!
//! One module answers "what is in this library?" for any registered database
//! without opening it on the GTK thread and without walking the photo folders:
//! every figure is an SQL count over the catalogue, read through a read-only
//! connection. Results are cached by the database's **file signature** (size
//! and modification time of the database and its WAL), so a library that has
//! not changed is never reopened. A [`StatsLoader`] runs one worker thread
//! that opens one database at a time, so opening Settings never loads every
//! library at once.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex};

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};

use super::{library_availability, LibraryAvailability};

/// What the Library Manager shows about one library's catalogue.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LibraryStats {
    /// Photos not in the trash.
    pub photos: u64,
    pub folders: u64,
    pub albums: u64,
    pub favorites: u64,
    pub edited: u64,
    pub trashed: u64,
    /// Sum of the recorded file sizes of the photos (not in the trash).
    pub photo_bytes: u64,
    /// The database plus its WAL file.
    pub database_bytes: u64,
    /// Photo count per file type, largest first (ties by name).
    pub file_types: Vec<(String, u64)>,
    /// Earliest and latest capture dates as stored (`YYYY-MM-DD...`).
    pub first_taken: Option<String>,
    pub last_taken: Option<String>,
}

/// Size and modification time of a database and its WAL. Equal signatures
/// mean the catalogue has not been written since the stats were read.
fn file_signature(database: &Path) -> Option<String> {
    let part = |path: &Path| {
        std::fs::metadata(path).ok().map(|meta| {
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|time| time.as_nanos())
                .unwrap_or(0);
            format!("{}:{modified}", meta.len())
        })
    };
    let main = part(database)?;
    // A reader (this module's own read-only open included) leaves an empty
    // WAL behind; an empty WAL holds no rows, so it counts as no WAL.
    let wal = part(&wal_path(database))
        .filter(|wal| !wal.starts_with("0:"))
        .unwrap_or_default();
    Some(format!("{main}|{wal}"))
}

fn wal_path(database: &Path) -> PathBuf {
    let mut name = database.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}

/// Read the statistics of one catalogue through a read-only connection. The
/// database is never migrated or written.
fn read_library_stats(database: &Path) -> Result<LibraryStats> {
    let connection = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("could not open {}", database.display()))?;
    connection.busy_timeout(std::time::Duration::from_millis(750))?;
    let mut stats = stats_from_connection(&connection)?;
    stats.database_bytes = [database.to_path_buf(), wal_path(database)]
        .iter()
        .filter_map(|path| std::fs::metadata(path).ok())
        .map(|meta| meta.len())
        .sum();
    Ok(stats)
}

fn count(connection: &Connection, sql: &str) -> Result<u64> {
    let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
    Ok(value.max(0) as u64)
}

fn has_table(connection: &Connection, table: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get(0),
    )?)
}

fn stats_from_connection(connection: &Connection) -> Result<LibraryStats> {
    // A library last opened by an older PIC has no reasons for hidden photos.
    let has_reasons: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('photos') WHERE name = 'hidden_by')",
        [],
        |row| row.get(0),
    )?;
    let mut stats = LibraryStats {
        photos: count(connection, "SELECT COUNT(*) FROM photos WHERE trashed = 0")?,
        folders: count(connection, "SELECT COUNT(*) FROM folders")?,
        albums: if has_table(connection, "albums")? {
            count(connection, "SELECT COUNT(*) FROM albums")?
        } else {
            0
        },
        favorites: count(
            connection,
            "SELECT COUNT(*) FROM photos WHERE trashed = 0 AND favorite = 1",
        )?,
        edited: count(
            connection,
            "SELECT COUNT(*) FROM photos WHERE trashed = 0 AND edit_recipe <> ''",
        )?,
        trashed: count(
            connection,
            if has_reasons {
                "SELECT COUNT(*) FROM photos WHERE trashed = 1
                 AND COALESCE(hidden_by, 'trash') = 'trash'"
            } else {
                "SELECT COUNT(*) FROM photos WHERE trashed = 1"
            },
        )?,
        photo_bytes: count(
            connection,
            "SELECT COALESCE(SUM(size_bytes), 0) FROM photos WHERE trashed = 0",
        )?,
        ..LibraryStats::default()
    };
    (stats.first_taken, stats.last_taken) = connection.query_row(
        "SELECT MIN(NULLIF(taken_at, '')), MAX(NULLIF(taken_at, '')) FROM photos WHERE trashed = 0",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;

    let mut types: HashMap<String, u64> = HashMap::new();
    let with_metadata = has_table(connection, "photo_metadata")?;
    if with_metadata {
        let mut statement = connection.prepare(
            "SELECT m.file_type, COUNT(*) FROM photos p
             JOIN photo_metadata m ON m.photo_id = p.id
             WHERE p.trashed = 0 AND COALESCE(m.file_type, '') <> ''
             GROUP BY m.file_type",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (kind, total) = row?;
            *types.entry(kind).or_default() += total.max(0) as u64;
        }
    }
    // Photos the metadata pass has not reached yet are typed by extension,
    // from the stored path only (no file access).
    let unclassified = if with_metadata {
        "SELECT p.path FROM photos p LEFT JOIN photo_metadata m ON m.photo_id = p.id
         WHERE p.trashed = 0 AND COALESCE(m.file_type, '') = ''"
    } else {
        "SELECT path FROM photos WHERE trashed = 0"
    };
    let mut statement = connection.prepare(unclassified)?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    for path in rows {
        *types.entry(super::metadata::file_type(&path?)).or_default() += 1;
    }
    let mut file_types: Vec<(String, u64)> = types.into_iter().collect();
    file_types.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    stats.file_types = file_types;
    Ok(stats)
}

/// Stats read earlier, each with the file signature it was read at.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct StatsCache {
    entries: HashMap<String, CachedStats>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct CachedStats {
    signature: String,
    stats: LibraryStats,
}

impl StatsCache {
    /// The cached stats for `id`, only if they were read at `signature`.
    fn fresh(&self, id: &str, signature: &str) -> Option<&LibraryStats> {
        self.entries
            .get(id)
            .filter(|cached| cached.signature == signature)
            .map(|cached| &cached.stats)
    }

    fn store(&mut self, id: &str, signature: String, stats: LibraryStats) {
        self.entries
            .insert(id.to_owned(), CachedStats { signature, stats });
    }

    fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, serde_json::to_vec(self)?)?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    }
}

/// Where the stats cache lives: the user's cache folder, beside thumbnails.
pub fn stats_cache_path() -> Option<PathBuf> {
    dirs::cache_dir().map(|cache| {
        cache
            .join(crate::app_paths::APP_DIRECTORY)
            .join("library-stats.json")
    })
}

/// What the loader learned about one library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryProbe {
    pub id: String,
    pub availability: LibraryAvailability,
    /// `None` when the database is not present.
    pub stats: Option<std::result::Result<LibraryStats, String>>,
}

/// One probe: a `stat`, then cached stats when the signature still matches,
/// else one read-only open. Plain values only; runs on the loader's thread.
fn probe_library(cache: &mut StatsCache, id: &str, database: &Path) -> LibraryProbe {
    let started = std::time::Instant::now();
    let (probe, cached) = probe_library_untraced(cache, id, database);
    // PIC_SETTINGS_TRACE: each probe's outcome and time, and the thread it
    // ran on (never the GTK thread).
    if std::env::var_os("PIC_SETTINGS_TRACE").is_some()
        || std::env::var_os("PICASA_TRACE").is_some()
    {
        let outcome = match &probe.stats {
            None => "absent",
            Some(Err(_)) => "failed",
            Some(Ok(_)) if cached => "cache",
            Some(Ok(_)) => "read",
        };
        eprintln!(
            "PIC_SETTINGS stage=library_probe id={id} outcome={outcome} ms={:.1} thread={}",
            started.elapsed().as_secs_f64() * 1000.0,
            std::thread::current().name().unwrap_or("unnamed")
        );
    }
    probe
}

/// The probe, and whether the cache answered it.
fn probe_library_untraced(
    cache: &mut StatsCache,
    id: &str,
    database: &Path,
) -> (LibraryProbe, bool) {
    let availability = library_availability(database);
    if availability != LibraryAvailability::Present {
        let probe = LibraryProbe {
            id: id.to_owned(),
            availability,
            stats: None,
        };
        return (probe, false);
    }
    let signature = file_signature(database).unwrap_or_default();
    if let Some(stats) = cache.fresh(id, &signature) {
        let probe = LibraryProbe {
            id: id.to_owned(),
            availability,
            stats: Some(Ok(stats.clone())),
        };
        return (probe, true);
    }
    let stats = read_library_stats(database)
        .map(|stats| {
            cache.store(id, signature, stats.clone());
            stats
        })
        .map_err(|error| format!("{error:#}"));
    let probe = LibraryProbe {
        id: id.to_owned(),
        availability,
        stats: Some(stats),
    };
    (probe, false)
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<(String, PathBuf)>,
    closed: bool,
}

impl Queue {
    fn request(&mut self, id: String, path: PathBuf) {
        if !self.pending.iter().any(|(queued, _)| *queued == id) {
            self.pending.push_back((id, path));
        }
    }

    fn prioritise(&mut self, id: &str, path: &Path) {
        self.pending.retain(|(queued, _)| queued != id);
        self.pending.push_front((id.to_owned(), path.to_path_buf()));
    }
}

/// The single background worker behind the Library Manager. Requests are
/// probed one at a time in queue order; `prioritise` moves a library (the
/// selected one) to the front. Results arrive on the receiver returned by
/// [`StatsLoader::start`]. Dropping the loader stops the worker after the
/// probe in hand.
pub struct StatsLoader {
    queue: Arc<(Mutex<Queue>, Condvar)>,
}

impl StatsLoader {
    pub fn start(cache_path: Option<PathBuf>) -> (Self, mpsc::Receiver<LibraryProbe>) {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (sender, receiver) = mpsc::channel();
        let worker_queue = queue.clone();
        std::thread::Builder::new()
            .name("pic-library-stats".into())
            .spawn(move || {
                let mut cache = cache_path
                    .as_deref()
                    .map(StatsCache::load)
                    .unwrap_or_default();
                loop {
                    let next = {
                        let (lock, ready) = &*worker_queue;
                        let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if queue.closed {
                                return;
                            }
                            if let Some(next) = queue.pending.pop_front() {
                                break next;
                            }
                            queue = ready.wait(queue).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    let probe = probe_library(&mut cache, &next.0, &next.1);
                    if probe.stats.as_ref().is_some_and(|stats| stats.is_ok()) {
                        if let Some(path) = cache_path.as_deref() {
                            if let Err(error) = cache.save(path) {
                                eprintln!("PIC: could not save library stats cache: {error:#}");
                            }
                        }
                    }
                    if sender.send(probe).is_err() {
                        return;
                    }
                }
            })
            .expect("could not start the library stats worker");
        (Self { queue }, receiver)
    }

    /// Queue libraries to probe, keeping one request per library.
    pub fn request(&self, libraries: impl IntoIterator<Item = (String, PathBuf)>) {
        let (lock, ready) = &*self.queue;
        let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
        for (id, path) in libraries {
            queue.request(id, path);
        }
        ready.notify_one();
    }

    /// Probe `id` next (queuing it if it is not waiting).
    pub fn prioritise(&self, id: &str, path: &Path) {
        let (lock, ready) = &*self.queue;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .prioritise(id, path);
        ready.notify_one();
    }
}

impl Drop for StatsLoader {
    fn drop(&mut self) {
        let (lock, ready) = &*self.queue;
        lock.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        ready.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary_directory(label: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("pic-{label}-{nonce}"));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn seeded_library(directory: &Path) -> PathBuf {
        let path = directory.join("library.db");
        let connection = crate::db::open(&path).unwrap();
        connection
            .execute_batch(
                "INSERT INTO folders(id, path, name) VALUES (1, '/p/a', 'a'), (2, '/p/b', 'b');
                 INSERT INTO photos(path, folder_id, size_bytes, taken_at, favorite, edit_recipe, trashed) VALUES
                   ('/p/a/one.jpg', 1, 100, '2019-05-01 10:00:00', 1, '', 0),
                   ('/p/a/two.JPG', 1, 200, '2021-02-03 08:00:00', 0, 'exposure=1', 0),
                   ('/p/b/three.nef', 2, 300, '', 0, '', 0),
                   ('/p/b/four.png', 2, 50, NULL, 0, '', 1);
                 INSERT INTO photos(path, trashed, hidden_by) VALUES
                   ('gone://9//p/b/five.png', 1, 'gone'), ('/p/b/six.png', 1, 'removed');
                 INSERT INTO albums(name) VALUES ('Trip');",
            )
            .unwrap();
        path
    }

    #[test]
    fn stats_count_the_catalogue_without_the_trash() {
        let directory = temporary_directory("library-stats");
        let path = seeded_library(&directory);
        let stats = read_library_stats(&path).unwrap();
        assert_eq!(stats.photos, 3);
        assert_eq!(stats.folders, 2);
        assert_eq!(stats.albums, 1);
        assert_eq!(stats.favorites, 1);
        assert_eq!(stats.edited, 1);
        assert_eq!(stats.trashed, 1);
        assert_eq!(stats.photo_bytes, 600);
        assert_eq!(stats.first_taken.as_deref(), Some("2019-05-01 10:00:00"));
        assert_eq!(stats.last_taken.as_deref(), Some("2021-02-03 08:00:00"));
        assert!(stats.database_bytes > 0);
        assert_eq!(
            stats.file_types,
            vec![("JPEG".to_owned(), 2), ("RAW".to_owned(), 1)]
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn an_unchanged_library_is_answered_from_the_cache() {
        let directory = temporary_directory("library-stats-cache");
        let path = seeded_library(&directory);
        let mut cache = StatsCache::default();
        let first = probe_library(&mut cache, "lib", &path);
        assert_eq!(first.availability, LibraryAvailability::Present);
        let signature = file_signature(&path).unwrap();
        assert!(cache.fresh("lib", &signature).is_some());
        assert!(cache.fresh("lib", "changed").is_none());

        let cache_file = directory.join("cache/library-stats.json");
        cache.save(&cache_file).unwrap();
        let reloaded = StatsCache::load(&cache_file);
        assert_eq!(
            reloaded.fresh("lib", &signature).map(|stats| stats.photos),
            Some(3)
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn a_missing_database_is_probed_without_opening_anything() {
        let directory = temporary_directory("library-stats-missing");
        let mut cache = StatsCache::default();
        let probe = probe_library(&mut cache, "gone", &directory.join("gone.db"));
        assert_eq!(probe.availability, LibraryAvailability::Missing);
        assert!(probe.stats.is_none());
        assert!(
            !directory.join("gone.db").exists(),
            "probing never creates a database"
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn the_queue_probes_each_library_once_and_the_selected_one_first() {
        let mut queue = Queue::default();
        for id in ["a", "b", "a", "c"] {
            queue.request(id.into(), PathBuf::from(format!("/{id}.db")));
        }
        queue.prioritise("c", Path::new("/c.db"));
        let order: Vec<&str> = queue.pending.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(order, ["c", "a", "b"]);
    }

    #[test]
    fn the_loader_reports_each_requested_library() {
        let directory = temporary_directory("library-stats-loader");
        let path = seeded_library(&directory);
        let (loader, results) = StatsLoader::start(None);
        loader.request([
            ("main".to_owned(), path),
            ("gone".to_owned(), directory.join("gone.db")),
        ]);
        let mut seen: Vec<(String, bool)> = (0..2)
            .map(|_| {
                let probe = results
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .unwrap();
                (probe.id, probe.stats.is_some_and(|stats| stats.is_ok()))
            })
            .collect();
        seen.sort();
        assert_eq!(
            seen,
            [("gone".to_owned(), false), ("main".to_owned(), true)]
        );
        drop(loader);
        let _ = std::fs::remove_dir_all(directory);
    }
}
