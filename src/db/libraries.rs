const LIBRARY_REGISTRY_VERSION: u32 = 1;
const AUTO_BACKUP_DAYS: i64 = 5;
const BACKUP_HISTORY: usize = 5;

#[derive(Clone, Copy)]
enum BackupKind {
    Automatic,
    #[cfg(test)]
    Manual,
}

impl BackupKind {
    fn prefix(self) -> &'static str {
        match self {
            Self::Automatic => "auto",
            #[cfg(test)]
            Self::Manual => "manual",
        }
    }
}

static ACTIVE_DATABASE: std::sync::OnceLock<std::sync::RwLock<PathBuf>> =
    std::sync::OnceLock::new();
static REGISTRY_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
static BACKUP_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct LibraryEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub path: PathBuf,
    #[serde(default)]
    pub last_automatic_backup: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    pub last_backup_signature: Option<String>,
    /// Settings > Libraries favourite: listed first in the library switcher.
    /// Written only when set, so a registry without flags stays byte-equal.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
    /// Archived libraries stay registered but leave the library switcher and
    /// the default Library Manager view.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
}

impl LibraryEntry {
    fn new(path: PathBuf, name: String, description: String) -> Self {
        Self {
            id: library_id(&path),
            name,
            description,
            path,
            last_automatic_backup: None,
            last_backup_signature: None,
            favorite: false,
            archived: false,
        }
    }
}

/// Where a registered library's database stands on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryAvailability {
    /// The database file is there.
    Present,
    /// The folder that holds the database is missing: a drive or network
    /// share that is not mounted.
    Offline,
    /// The folder is there but the database file is not (moved or deleted).
    Missing,
}

/// One `stat` of the database and, if that fails, of its folder. Never opens
/// the database. Can block on a dead network mount, so call it off the GTK
/// thread.
pub fn library_availability(path: &Path) -> LibraryAvailability {
    if path.is_file() {
        LibraryAvailability::Present
    } else if path.parent().is_some_and(Path::is_dir) {
        LibraryAvailability::Missing
    } else {
        LibraryAvailability::Offline
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct LibraryRegistry {
    version: u32,
    current: String,
    libraries: Vec<LibraryEntry>,
}

/// A Library Manager mark on one registered library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryMark {
    Favorite(bool),
    Archived(bool),
}

impl LibraryRegistry {
    fn mark(&mut self, id: &str, mark: LibraryMark) -> Result<LibraryEntry> {
        let library = self
            .libraries
            .iter_mut()
            .find(|library| library.id == id)
            .context("library is no longer registered")?;
        match mark {
            LibraryMark::Favorite(value) => library.favorite = value,
            LibraryMark::Archived(value) => library.archived = value,
        }
        Ok(library.clone())
    }

    /// Unregister one library. Only the registry entry goes; the database
    /// file and the photos it lists are never touched. The open library
    /// cannot be removed.
    fn remove(&mut self, id: &str, active_path: &Path) -> Result<LibraryEntry> {
        let index = self
            .libraries
            .iter()
            .position(|library| library.id == id)
            .context("library is no longer registered")?;
        if self.libraries[index].path == active_path || self.current == id {
            anyhow::bail!("the open library cannot be removed; open another library first");
        }
        Ok(self.libraries.remove(index))
    }
}

/// Set a favourite or archive mark and save the registry.
pub fn mark_library(id: &str, mark: LibraryMark) -> Result<LibraryEntry> {
    let _guard = registry_lock()?;
    let mut registry = load_or_create_registry()?;
    let updated = registry.mark(id, mark)?;
    save_registry(&registry)?;
    Ok(updated)
}

/// Remove one library from PIC's list. Its database file stays on disk and
/// can be added again with Open Existing.
pub fn remove_library_from_registry(id: &str) -> Result<LibraryEntry> {
    let active_path = active_database_path()?;
    let _guard = registry_lock()?;
    let mut registry = load_or_create_registry()?;
    let removed = registry.remove(id, &active_path)?;
    save_registry(&registry)?;
    Ok(removed)
}

/// Resolve the last-used catalog, preserving the historical `library.db` as
/// the first catalog for existing installations.
pub fn initialize_library_manager() -> Result<LibraryEntry> {
    crate::app_paths::initialize(
        &dirs::data_dir().context("could not determine data directory")?,
        &dirs::config_dir().context("could not determine configuration directory")?,
        &dirs::cache_dir().context("could not determine cache directory")?,
    )?;
    let _guard = registry_lock()?;
    let registry_already_existed = registry_path()?.is_file() || legacy_registry_exists();
    let mut registry = load_or_create_registry()?;
    let selected = registry
        .libraries
        .iter()
        .find(|library| library.id == registry.current)
        .cloned()
        .context("the last-used photo library is no longer registered")?;
    if registry_already_existed && !selected.path.is_file() {
        anyhow::bail!(
            "the last-used library is unavailable: {}",
            selected.path.display()
        );
    }
    registry.current = selected.id.clone();
    save_registry(&registry)?;
    set_active_database_path(selected.path.clone());
    Ok(selected)
}

pub fn active_database_path() -> Result<PathBuf> {
    if let Some(path) = ACTIVE_DATABASE.get() {
        return path
            .read()
            .map(|path| path.clone())
            .map_err(|_| anyhow::anyhow!("active database lock poisoned"));
    }
    Ok(database_path()?)
}

pub fn active_library() -> Result<LibraryEntry> {
    let path = active_database_path()?;
    known_libraries()?
        .into_iter()
        .find(|library| library.path == path)
        .with_context(|| format!("active library {} is not registered", path.display()))
}

pub fn known_libraries() -> Result<Vec<LibraryEntry>> {
    let _guard = registry_lock()?;
    Ok(load_or_create_registry()?.libraries)
}

/// Remove every library except the active one from PIC's registry. Database
/// files remain on disk and can be registered again with Open Existing.
pub fn remove_old_libraries_from_registry() -> Result<Vec<LibraryEntry>> {
    let active_path = active_database_path()?;
    let _guard = registry_lock()?;
    let mut registry = load_or_create_registry()?;
    let active_id = registry
        .libraries
        .iter()
        .find(|library| library.path == active_path)
        .map(|library| library.id.clone())
        .unwrap_or_else(|| registry.current.clone());

    let mut removed = Vec::new();
    registry.libraries.retain(|library| {
        let keep = library.id == active_id || library.path == active_path;
        if !keep {
            removed.push(library.clone());
        }
        keep
    });
    if !removed.is_empty() {
        save_registry(&registry)?;
    }
    Ok(removed)
}

pub fn create_library(path: &Path, name: &str, description: &str) -> Result<LibraryEntry> {
    let path = absolute_library_path(path)?;
    if path.exists() {
        anyhow::bail!("a file already exists at {}", path.display());
    }
    let name = validate_library_name(name)?;
    // Opening initializes and validates the complete PIC schema before the
    // catalog is advertised in the registry.
    drop(open(&path)?);
    register_library(path, name, description.trim().to_owned())
}

pub fn add_existing_library(path: &Path, name: &str, description: &str) -> Result<LibraryEntry> {
    let path = absolute_library_path(path)?;
    if !path.is_file() {
        anyhow::bail!("library does not exist: {}", path.display());
    }
    drop(open(&path)?);
    register_library(
        path,
        validate_library_name(name)?,
        description.trim().to_owned(),
    )
}

fn register_library(path: PathBuf, name: String, description: String) -> Result<LibraryEntry> {
    let _guard = registry_lock()?;
    let mut registry = load_or_create_registry()?;
    if registry
        .libraries
        .iter()
        .any(|library| library.path == path)
    {
        anyhow::bail!("library is already registered: {}", path.display());
    }
    let entry = LibraryEntry::new(path, name, description);
    registry.libraries.push(entry.clone());
    save_registry(&registry)?;
    Ok(entry)
}

pub fn update_library_details(id: &str, name: &str, description: &str) -> Result<LibraryEntry> {
    let name = validate_library_name(name)?;
    let _guard = registry_lock()?;
    let mut registry = load_or_create_registry()?;
    let library = registry
        .libraries
        .iter_mut()
        .find(|library| library.id == id)
        .context("library is no longer registered")?;
    library.name = name;
    library.description = description.trim().to_owned();
    let updated = library.clone();
    save_registry(&registry)?;
    Ok(updated)
}

/// Validate a library before publishing it as the process-wide active path.
pub fn select_library(id: &str) -> Result<(LibraryEntry, Connection)> {
    let (selected, connection) = open_registered_library(id)?;
    activate_library(&selected)?;
    Ok((selected, connection))
}

/// Open a registered library without making it the active one, so a caller
/// can still turn back when its catalogue cannot be read.
pub fn open_registered_library(id: &str) -> Result<(LibraryEntry, Connection)> {
    let library = known_libraries()?
        .into_iter()
        .find(|library| library.id == id)
        .context("library is no longer registered")?;
    if !library.path.is_file() {
        anyhow::bail!(
            "library '{}' was not found at {}",
            library.name,
            library.path.display()
        );
    }
    let connection = open(&library.path)?;
    Ok((library, connection))
}

/// Publish `library` as the process-wide active one and remember it for the
/// next start. Workers launched after this call capture the new path;
/// existing workers retain their explicit old path and cannot cross catalog
/// boundaries. On an error the previous library stays active.
pub fn activate_library(library: &LibraryEntry) -> Result<()> {
    let _guard = registry_lock()?;
    let mut registry = load_or_create_registry()?;
    if !registry
        .libraries
        .iter()
        .any(|known| known.id == library.id)
    {
        anyhow::bail!("library is no longer registered");
    }
    registry.current = library.id.clone();
    save_registry(&registry)?;
    set_active_database_path(library.path.clone());
    Ok(())
}

pub fn backup_directory() -> Result<PathBuf> {
    Ok(dirs::data_dir()
        .context("could not determine the user's data directory")?
        .join(crate::app_paths::APP_DIRECTORY)
        .join("backups"))
}

pub fn library_directory() -> Result<PathBuf> {
    Ok(dirs::data_dir()
        .context("could not determine the user's data directory")?
        .join(crate::app_paths::APP_DIRECTORY)
        .join("libraries"))
}

/// Find database files in PIC's default data directory, including managed
/// libraries and backups nested under their standard folders.
pub fn default_library_database_files() -> Result<Vec<PathBuf>> {
    let root = dirs::data_dir()
        .context("could not determine the user's data directory")?
        .join(crate::app_paths::APP_DIRECTORY);
    if !root.is_dir() {
        return Ok(Vec::new());
    }

    let mut paths = Vec::new();
    for entry in walkdir::WalkDir::new(&root).follow_links(false) {
        let entry = entry.with_context(|| {
            format!("could not scan library database folder {}", root.display())
        })?;
        if entry.file_type().is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("db"))
        {
            paths.push(entry.into_path());
        }
    }
    paths.sort();
    Ok(paths)
}

pub fn suggested_library_path(name: &str) -> Result<PathBuf> {
    let directory = library_directory()?;
    std::fs::create_dir_all(&directory)?;
    let stem = safe_file_stem(validate_library_name(name)?.as_str());
    let mut candidate = directory.join(format!("{stem}.db"));
    let mut suffix = 2;
    while candidate.exists() {
        candidate = directory.join(format!("{stem}-{suffix}.db"));
        suffix += 1;
    }
    Ok(candidate)
}

/// Write a manual snapshot to a user-selected path without replacing an
/// existing file. The same SQLite backup and integrity checks used for
/// managed backups are applied here.
pub fn backup_library_to_path(library: &LibraryEntry, destination: &Path) -> Result<PathBuf> {
    let _guard = BACKUP_LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .expect("backup lock poisoned");
    let destination = if destination.is_absolute() {
        destination.to_path_buf()
    } else {
        std::env::current_dir()?.join(destination)
    };
    if destination.exists() {
        anyhow::bail!("a file already exists at {}", destination.display());
    }
    let parent = destination
        .parent()
        .context("backup destination has no parent folder")?;
    std::fs::create_dir_all(parent)?;
    let temporary = destination.with_extension("db.partial");
    if temporary.exists() {
        anyhow::bail!("a temporary backup already exists at {}", temporary.display());
    }
    let source = open_existing(&library.path)?;
    let mut target = Connection::open(&temporary)?;
    target.busy_timeout(std::time::Duration::from_secs(2))?;
    {
        let backup = rusqlite::backup::Backup::new(&source, &mut target)?;
        backup.run_to_completion(128, std::time::Duration::from_millis(10), None)?;
    }
    let integrity: String = target.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        drop(target);
        let _ = std::fs::remove_file(&temporary);
        anyhow::bail!("backup integrity check failed: {integrity}");
    }
    drop(target);
    if let Err(error) = std::fs::rename(&temporary, &destination) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(destination)
}

fn backup_library_with_kind(library: &LibraryEntry, kind: BackupKind) -> Result<PathBuf> {
    let _guard = BACKUP_LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .expect("backup lock poisoned");
    let directory = backup_directory()?.join(&library.id);
    backup_library_to(library, &directory, kind)
}

fn backup_library_to(
    library: &LibraryEntry,
    directory: &Path,
    kind: BackupKind,
) -> Result<PathBuf> {
    std::fs::create_dir_all(&directory)?;
    let timestamp = chrono::Local::now().format("%Y-%m-%d-%H%M%S");
    let prefix = kind.prefix();
    let mut destination = directory.join(format!("{prefix}-{timestamp}.db"));
    let mut suffix = 2;
    while destination.exists() {
        destination = directory.join(format!("{prefix}-{timestamp}-{suffix}.db"));
        suffix += 1;
    }
    let temporary = destination.with_extension("db.partial");
    let source = open_existing(&library.path)?;
    let mut target = Connection::open(&temporary)?;
    target.busy_timeout(std::time::Duration::from_secs(2))?;
    {
        let backup = rusqlite::backup::Backup::new(&source, &mut target)?;
        backup.run_to_completion(128, std::time::Duration::from_millis(10), None)?;
    }
    let integrity: String = target.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        let _ = std::fs::remove_file(&temporary);
        anyhow::bail!("backup integrity check failed: {integrity}");
    }
    drop(target);
    std::fs::rename(&temporary, &destination)?;
    if matches!(kind, BackupKind::Automatic) {
        prune_automatic_backups(&directory, &known_libraries()?)?;
    }
    Ok(destination)
}

/// Run the five-day policy on a worker thread. A source signature avoids a
/// duplicate snapshot when the catalog and its WAL have not changed.
pub fn automatic_backup_if_due(library: &LibraryEntry) -> Result<Option<PathBuf>> {
    let now = chrono::Utc::now();
    if library
        .last_automatic_backup
        .is_some_and(|last| now.signed_duration_since(last).num_days() < AUTO_BACKUP_DAYS)
    {
        return Ok(None);
    }
    let signature = database_signature(&library.path)?;
    if library.last_backup_signature.as_deref() == Some(signature.as_str()) {
        record_automatic_backup(&library.id, now, Some(signature))?;
        return Ok(None);
    }
    let destination = backup_library_with_kind(library, BackupKind::Automatic)?;
    record_automatic_backup(&library.id, now, Some(signature))?;
    Ok(Some(destination))
}

/// Restore a backup into a new PIC library. Restoring to a new file avoids
/// replacing an open WAL database; the caller can safely switch to it after
/// validation.
pub fn restore_as_library(
    backup_path: &Path,
    destination: &Path,
    name: &str,
    description: &str,
) -> Result<LibraryEntry> {
    let destination = absolute_library_path(destination)?;
    restore_snapshot(backup_path, &destination)?;
    add_existing_library(&destination, name, description)
}

fn restore_snapshot(backup_path: &Path, destination: &Path) -> Result<()> {
    if destination.exists() {
        anyhow::bail!("a file already exists at {}", destination.display());
    }
    let source =
        Connection::open_with_flags(backup_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let integrity: String = source.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        anyhow::bail!("backup integrity check failed: {integrity}");
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = destination.with_extension("db.restore-partial");
    let mut target = Connection::open(&temporary)?;
    {
        let backup = rusqlite::backup::Backup::new(&source, &mut target)?;
        backup.run_to_completion(128, std::time::Duration::from_millis(5), None)?;
    }
    drop(target);
    std::fs::rename(&temporary, &destination)?;
    Ok(())
}

fn record_automatic_backup(
    id: &str,
    timestamp: chrono::DateTime<chrono::Utc>,
    signature: Option<String>,
) -> Result<()> {
    let _guard = registry_lock()?;
    let mut registry = load_or_create_registry()?;
    let library = registry
        .libraries
        .iter_mut()
        .find(|library| library.id == id)
        .context("library is no longer registered")?;
    library.last_automatic_backup = Some(timestamp);
    library.last_backup_signature = signature;
    save_registry(&registry)
}

fn database_signature(path: &Path) -> Result<String> {
    let mut hasher = blake3::Hasher::new();
    for candidate in [
        path.to_path_buf(),
        PathBuf::from(format!("{}-wal", path.display())),
    ] {
        if let Ok(metadata) = std::fs::metadata(&candidate) {
            hasher.update(candidate.as_os_str().as_encoded_bytes());
            hasher.update(&metadata.len().to_le_bytes());
            if let Ok(modified) = metadata.modified() {
                if let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH) {
                    hasher.update(&duration.as_nanos().to_le_bytes());
                }
            }
        }
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// Keep the newest automatic backups. One that is in use as a library (older
/// versions of PIC could open a backup in place) is not a backup any more.
fn prune_automatic_backups(directory: &Path, libraries: &[LibraryEntry]) -> Result<()> {
    let mut backups = std::fs::read_dir(directory)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|extension| extension == "db")
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("auto-"))
                && !libraries.iter().any(|library| library.path == *path)
        })
        .collect::<Vec<_>>();
    backups.sort();
    let remove_count = backups.len().saturating_sub(BACKUP_HISTORY);
    for path in backups.into_iter().take(remove_count) {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

fn read_registry(path: &Path) -> Result<LibraryRegistry> {
    let bytes = std::fs::read(path)?;
    let mut registry: LibraryRegistry = serde_json::from_slice(&bytes)
        .with_context(|| format!("could not read library registry {}", path.display()))?;
    if registry.version != LIBRARY_REGISTRY_VERSION {
        anyhow::bail!("unsupported library registry version {}", registry.version);
    }
    if let Some(data) = dirs::data_dir() {
        for library in &mut registry.libraries {
            library.path = crate::app_paths::storage_path(
                &library.path,
                &data,
                &dirs::config_dir().context("could not determine configuration directory")?,
                "data",
            );
        }
    }
    Ok(registry)
}

/// Seed the shared registry from the per-package registries used before
/// issue #257. The former files are only read, never changed or removed. A
/// registry this package cannot read stops startup as before; the other
/// package's unreadable registry is reported and skipped.
fn merge_legacy_registries() -> Result<Option<LibraryRegistry>> {
    let mut sources = Vec::new();
    for (index, path) in legacy_registry_paths().into_iter().enumerate() {
        if !path.is_file() {
            continue;
        }
        match read_registry(&path) {
            Ok(registry) => sources.push(registry),
            Err(error) if index == 0 => return Err(error),
            Err(error) => eprintln!(
                "PIC: skipped library registry {}: {error:#}",
                path.display()
            ),
        }
    }
    Ok(merge_registries(sources))
}

fn legacy_registry_exists() -> bool {
    legacy_registry_paths().iter().any(|path| path.is_file())
}

fn load_or_create_registry() -> Result<LibraryRegistry> {
    let path = registry_path()?;
    if path.is_file() {
        let registry = read_registry(&path)?;
        if !registry.libraries.is_empty() {
            return Ok(registry);
        }
    } else if let Some(registry) = merge_legacy_registries()? {
        save_registry(&registry)?;
        return Ok(registry);
    }
    let legacy = database_path()?;
    let entry = LibraryEntry::new(
        legacy,
        "Default Library".to_owned(),
        "Original PIC photo library".to_owned(),
    );
    Ok(LibraryRegistry {
        version: LIBRARY_REGISTRY_VERSION,
        current: entry.id.clone(),
        libraries: vec![entry],
    })
}

fn save_registry(registry: &LibraryRegistry) -> Result<()> {
    let path = registry_path()?;
    let parent = path
        .parent()
        .context("library registry has no parent directory")?;
    std::fs::create_dir_all(parent)?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_vec_pretty(registry)?)?;
    std::fs::rename(&temporary, &path)?;
    Ok(())
}

/// The registry lives beside the databases in the data directory. The AppImage
/// and the Flatpak share that directory (the Flatpak launcher points
/// `XDG_DATA_HOME` at the host), so both packages see one list (issue #257).
fn registry_path() -> Result<PathBuf> {
    Ok(dirs::data_dir()
        .context("could not determine the user's data directory")?
        .join(crate::app_paths::APP_DIRECTORY)
        .join("libraries.json"))
}

/// Former per-package registries, read once to seed the shared registry. The
/// running package's own configuration directory comes first so that its
/// current library stays selected after the merge.
fn legacy_registry_paths() -> Vec<PathBuf> {
    let mut configs = Vec::new();
    configs.extend(dirs::config_dir());
    if let Some(home) = dirs::home_dir() {
        configs.push(home.join(".config"));
        configs.push(
            home.join(".var/app")
                .join(crate::app_paths::CURRENT_FLATPAK_ID)
                .join("config"),
        );
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    for config in configs {
        let path = config
            .join(crate::app_paths::APP_DIRECTORY)
            .join("libraries.json");
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

/// Combine former registries without losing a registration: entries are
/// deduplicated by database path, the first source wins a name clash, and the
/// current library is the first source's current one that is still listed.
fn merge_registries(sources: Vec<LibraryRegistry>) -> Option<LibraryRegistry> {
    let mut libraries: Vec<LibraryEntry> = Vec::new();
    let mut current = None;
    for registry in sources {
        let current_path = registry
            .libraries
            .iter()
            .find(|library| library.id == registry.current)
            .map(|library| library.path.clone());
        for library in registry.libraries {
            if let Some(existing) = libraries
                .iter_mut()
                .find(|existing| existing.path == library.path)
            {
                if library.last_automatic_backup > existing.last_automatic_backup {
                    existing.last_automatic_backup = library.last_automatic_backup;
                    existing.last_backup_signature = library.last_backup_signature;
                }
            } else if libraries.iter().any(|existing| existing.id == library.id) {
                libraries.push(LibraryEntry {
                    id: library_id(&library.path),
                    ..library
                });
            } else {
                libraries.push(library);
            }
        }
        if current.is_none() {
            current = current_path.and_then(|path| {
                libraries
                    .iter()
                    .find(|library| library.path == path)
                    .map(|library| library.id.clone())
            });
        }
    }
    let first = libraries.first()?.id.clone();
    Some(LibraryRegistry {
        version: LIBRARY_REGISTRY_VERSION,
        current: current.unwrap_or(first),
        libraries,
    })
}

/// Holds the in-process mutex and an exclusive `flock` on a lock file beside
/// the registry, so an AppImage and a Flatpak running at the same time cannot
/// lose each other's read-modify-write updates.
struct RegistryGuard {
    _file: std::fs::File,
    _guard: std::sync::MutexGuard<'static, ()>,
}

fn registry_lock() -> Result<RegistryGuard> {
    use std::os::fd::AsRawFd;
    let guard = REGISTRY_LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .map_err(|_| anyhow::anyhow!("library registry lock poisoned"))?;
    let path = registry_path()?.with_extension("json.lock");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("could not open library registry lock {}", path.display()))?;
    loop {
        // SAFETY: the descriptor belongs to `file`, which outlives the lock.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
            break;
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error)
                .with_context(|| format!("could not lock library registry {}", path.display()));
        }
    }
    Ok(RegistryGuard {
        _file: file,
        _guard: guard,
    })
}

fn set_active_database_path(path: PathBuf) {
    if let Some(active) = ACTIVE_DATABASE.get() {
        *active.write().expect("active database lock poisoned") = path;
    } else {
        let _ = ACTIVE_DATABASE.set(std::sync::RwLock::new(path));
    }
}

fn absolute_library_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    Ok(std::env::current_dir()?.join(path))
}

fn validate_library_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        anyhow::bail!("library name cannot be empty");
    }
    Ok(name.to_owned())
}

fn library_id(path: &Path) -> String {
    blake3::hash(path.as_os_str().as_encoded_bytes()).to_hex()[..16].to_owned()
}

fn safe_file_stem(name: &str) -> String {
    let stem = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>();
    let trimmed = stem.trim_matches('-');
    if trimmed.is_empty() {
        "PIC-Library".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod library_tests {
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

    fn entry(path: &str, name: &str, description: &str) -> LibraryEntry {
        LibraryEntry::new(PathBuf::from(path), name.to_owned(), description.to_owned())
    }

    fn registry(current: &LibraryEntry, libraries: Vec<LibraryEntry>) -> LibraryRegistry {
        LibraryRegistry {
            version: LIBRARY_REGISTRY_VERSION,
            current: current.id.clone(),
            libraries,
        }
    }

    #[test]
    fn favourite_and_archive_marks_change_only_the_chosen_library() {
        let family = entry("/photos/family.db", "Family", "");
        let travel = entry("/photos/travel.db", "Travel", "");
        let mut registry = registry(&family, vec![family.clone(), travel.clone()]);

        let marked = registry
            .mark(&travel.id, LibraryMark::Favorite(true))
            .unwrap();
        assert!(marked.favorite);
        registry
            .mark(&travel.id, LibraryMark::Archived(true))
            .unwrap();
        assert!(registry.libraries[1].favorite && registry.libraries[1].archived);
        assert!(!registry.libraries[0].favorite && !registry.libraries[0].archived);
        registry
            .mark(&travel.id, LibraryMark::Favorite(false))
            .unwrap();
        assert!(!registry.libraries[1].favorite && registry.libraries[1].archived);
        assert!(registry.mark("gone", LibraryMark::Favorite(true)).is_err());
    }

    #[test]
    fn unmarked_registries_serialise_without_the_new_fields_and_old_files_read() {
        let family = entry("/photos/family.db", "Family", "");
        let json = serde_json::to_string(&registry(&family, vec![family.clone()])).unwrap();
        assert!(!json.contains("favorite") && !json.contains("archived"));

        let old = r#"{"version":1,"current":"a","libraries":[{"id":"a","name":"Old","path":"/photos/old.db"}]}"#;
        let parsed: LibraryRegistry = serde_json::from_str(old).unwrap();
        assert!(!parsed.libraries[0].favorite && !parsed.libraries[0].archived);
    }

    #[test]
    fn removing_a_library_keeps_its_file_and_refuses_the_open_one() {
        let directory = temporary_directory("remove-library");
        let open_path = directory.join("open.db");
        let other_path = directory.join("other.db");
        std::fs::write(&other_path, b"database").unwrap();
        let open = LibraryEntry::new(open_path.clone(), "Open".into(), String::new());
        let other = LibraryEntry::new(other_path.clone(), "Other".into(), String::new());
        let mut registry = registry(&open, vec![open.clone(), other.clone()]);

        assert!(registry.remove(&open.id, &open_path).is_err());
        let removed = registry.remove(&other.id, &open_path).unwrap();
        assert_eq!(removed.name, "Other");
        assert_eq!(registry.libraries.len(), 1);
        assert!(other_path.is_file(), "Remove Library never deletes the database");
        assert!(registry.remove(&other.id, &open_path).is_err());
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn availability_tells_an_unmounted_folder_from_a_missing_file() {
        let directory = temporary_directory("availability");
        let present = directory.join("present.db");
        std::fs::write(&present, b"database").unwrap();
        assert_eq!(library_availability(&present), LibraryAvailability::Present);
        assert_eq!(
            library_availability(&directory.join("moved.db")),
            LibraryAvailability::Missing
        );
        assert_eq!(
            library_availability(&directory.join("unmounted/drive.db")),
            LibraryAvailability::Offline
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn package_registries_merge_by_path_and_keep_every_library() {
        let shared = entry("/photos/family.db", "Family", "host description");
        let host_only = entry("/photos/work.db", "Work", "");
        let mut flatpak_shared = entry("/photos/family.db", "Family (Flatpak)", "other");
        // A path rewritten by a storage migration keeps its former id.
        flatpak_shared.id = "stale-id".to_owned();
        let mut flatpak_only = entry("/photos/travel.db", "Travel", "trips");
        let backup = chrono::Utc::now();
        flatpak_shared.last_automatic_backup = Some(backup);
        flatpak_shared.last_backup_signature = Some("signature".to_owned());
        flatpak_only.id = host_only.id.clone();

        let merged = merge_registries(vec![
            registry(&host_only, vec![shared.clone(), host_only.clone()]),
            registry(
                &flatpak_shared,
                vec![flatpak_shared.clone(), flatpak_only.clone()],
            ),
        ])
        .unwrap();

        let names = merged
            .libraries
            .iter()
            .map(|library| (library.name.as_str(), library.description.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                ("Family", "host description"),
                ("Work", ""),
                ("Travel", "trips")
            ]
        );
        assert_eq!(
            merged.current, host_only.id,
            "the first package's current library wins"
        );
        assert_eq!(merged.libraries[0].last_automatic_backup, Some(backup));
        assert_eq!(
            merged.libraries[0].last_backup_signature.as_deref(),
            Some("signature")
        );
        let mut ids = merged
            .libraries
            .iter()
            .map(|library| library.id.clone())
            .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 3, "library ids stay unique after a merge");
    }

    #[test]
    fn package_registry_merge_resolves_current_by_path() {
        let mut stale = entry("/photos/family.db", "Family", "");
        stale.id = "stale-id".to_owned();
        let other = entry("/photos/work.db", "Work", "");
        let merged = merge_registries(vec![
            registry(
                &other,
                vec![entry("/photos/family.db", "Family", ""), other.clone()],
            ),
            registry(&stale, vec![stale.clone()]),
        ])
        .unwrap();
        assert_eq!(merged.current, other.id);

        let merged = merge_registries(vec![registry(&stale, vec![stale.clone()])]).unwrap();
        assert_eq!(merged.current, "stale-id");
        assert!(merge_registries(Vec::new()).is_none());
    }

    #[test]
    fn appimage_and_flatpak_registries_seed_one_shared_registry() {
        let base = temporary_directory("shared-registry");
        let home = base.join("home");
        let saved =
            ["HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"].map(|key| (key, std::env::var_os(key)));
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_DATA_HOME", home.join(".local/share"));
        std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));

        let host = entry("/photos/family.db", "Family", "");
        let flatpak = entry("/photos/travel.db", "Travel", "trips");
        let host_file = home.join(".config/pic-rs/libraries.json");
        let flatpak_file = home
            .join(".var/app")
            .join(crate::app_paths::CURRENT_FLATPAK_ID)
            .join("config/pic-rs/libraries.json");
        for (file, registry) in [
            (&host_file, registry(&host, vec![host.clone()])),
            (&flatpak_file, registry(&flatpak, vec![flatpak.clone()])),
        ] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, serde_json::to_vec_pretty(&registry).unwrap()).unwrap();
        }
        let host_before = std::fs::read(&host_file).unwrap();

        let result = (|| -> Result<_> {
            let _guard = registry_lock()?;
            let first = load_or_create_registry()?;
            let mut changed = first.clone();
            changed.libraries[1].name = "Renamed".to_owned();
            save_registry(&changed)?;
            Ok((first, load_or_create_registry()?))
        })();
        for (key, value) in saved {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
        let (first, reloaded) = result.unwrap();

        assert_eq!(
            first
                .libraries
                .iter()
                .map(|library| library.name.as_str())
                .collect::<Vec<_>>(),
            ["Family", "Travel"]
        );
        assert_eq!(first.current, host.id);
        assert!(home.join(".local/share/pic-rs/libraries.json").is_file());
        assert_eq!(
            reloaded.libraries[1].name, "Renamed",
            "the shared file wins once it exists"
        );
        assert_eq!(
            std::fs::read(&host_file).unwrap(),
            host_before,
            "former registries are left untouched"
        );
        assert!(flatpak_file.is_file());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn sqlite_backup_includes_wal_rows_and_is_integrity_checked() {
        let directory = temporary_directory("online-backup");
        let source_path = directory.join("source.db");
        let source = open(&source_path).unwrap();
        source
            .execute(
                "INSERT INTO settings(key, value) VALUES ('backup-test', 'preserved')",
                [],
            )
            .unwrap();
        let library = LibraryEntry {
            id: "test".to_owned(),
            ..LibraryEntry::new(source_path, "Work Photos".to_owned(), String::new())
        };

        let backup = backup_library_to(
            &library,
            &directory.join("backups"),
            BackupKind::Manual,
        )
        .unwrap();
        assert!(backup
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("manual-")));
        let snapshot = Connection::open(&backup).unwrap();
        let value: String = snapshot
            .query_row(
                "SELECT value FROM settings WHERE key = 'backup-test'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value, "preserved");
        assert_eq!(
            snapshot
                .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        let restored_path = directory.join("restored.db");
        restore_snapshot(&backup, &restored_path).unwrap();
        let restored = open_existing(&restored_path).unwrap();
        assert_eq!(
            setting(&restored, "backup-test").unwrap().as_deref(),
            Some("preserved")
        );
        drop(restored);
        drop(snapshot);
        drop(source);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn backup_names_are_readable_and_catalog_names_are_sanitized() {
        assert_eq!(safe_file_stem("Work / 2026"), "Work---2026");
        assert_eq!(safe_file_stem("***"), "PIC-Library");
    }

    #[test]
    fn automatic_backup_retention_keeps_only_configured_history() {
        let directory = temporary_directory("automatic-backup-retention");
        for day in 1..=BACKUP_HISTORY + 2 {
            std::fs::write(
                directory.join(format!("auto-2026-09-{day:02}-120000.db")),
                [],
            )
            .unwrap();
        }

        prune_automatic_backups(&directory, &[]).unwrap();

        let mut automatic = std::fs::read_dir(&directory)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("auto-"))
            .collect::<Vec<_>>();
        automatic.sort();
        assert_eq!(automatic.len(), BACKUP_HISTORY);
        assert_eq!(automatic.first().unwrap(), "auto-2026-09-03-120000.db");
        assert_eq!(automatic.last().unwrap(), "auto-2026-09-07-120000.db");
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn automatic_backup_retention_never_removes_manual_backups() {
        let directory = temporary_directory("manual-backup-retention");
        for day in 1..=BACKUP_HISTORY + 2 {
            std::fs::write(
                directory.join(format!("auto-2026-09-{day:02}-120000.db")),
                [],
            )
            .unwrap();
        }
        let manual = [
            "manual-2026-08-01-090000.db",
            "manual-2026-08-02-090000.db",
            "Work-legacy-manual-backup.db",
        ];
        for name in manual {
            std::fs::write(directory.join(name), []).unwrap();
        }

        // An old automatic backup that a library lives in stays too.
        let in_use = directory.join("auto-2026-08-01-120000.db");
        std::fs::write(&in_use, []).unwrap();
        let library = LibraryEntry::new(in_use.clone(), "In use".into(), String::new());

        prune_automatic_backups(&directory, &[library]).unwrap();

        assert!(in_use.is_file(), "a library in use was removed");
        std::fs::remove_file(in_use).unwrap();
        for name in manual {
            assert!(directory.join(name).is_file(), "manual backup {name} was removed");
        }
        let automatic_count = std::fs::read_dir(&directory)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("auto-"))
            .count();
        assert_eq!(automatic_count, BACKUP_HISTORY);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn application_connections_wait_for_a_short_writer_instead_of_failing_busy() {
        let directory = temporary_directory("busy-timeout");
        let path = directory.join("library.db");
        let writer = open(&path).unwrap();
        let interactive = open_existing(&path).unwrap();
        let transaction = writer.unchecked_transaction().unwrap();
        transaction
            .execute(
                "INSERT INTO settings(key, value) VALUES ('scanner', 'writing')",
                [],
            )
            .unwrap();
        let handle = std::thread::spawn(move || set_setting(&interactive, "interactive", "saved"));
        std::thread::sleep(std::time::Duration::from_millis(50));
        transaction.commit().unwrap();
        handle.join().unwrap().unwrap();
        assert_eq!(
            setting(&writer, "interactive").unwrap().as_deref(),
            Some("saved")
        );
        drop(writer);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
