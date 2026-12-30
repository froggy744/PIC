//! Overlay store: where overlay images live and when copies may go.
//!
//! Every overlay keeps two references: `source`, a link to the image the user
//! chose, and `asset`, the content hash of a managed copy in `overlays_dir()`.
//! Drawing prefers the original while it is readable (so edits to it show) and
//! falls back to the copy when it is moved or deleted.
//!
//! * [`import`] copies a newly chosen image.
//! * [`CopyPass::refresh`] brings a recipe's copies up to date with their
//!   originals: a changed original gets a new copy, a recipe holding only a
//!   `file:` link (saved before copies existed) gains one, and a copy still in
//!   the legacy thumbnail-cache folder moves to the managed folder.
//! * [`copy_library_overlays`] runs that pass over a library's saved recipes.
//! * [`remove_unused_copies`] deletes copies that no recipe or collage in any
//!   known library names. Originals are never touched.
//!
//! Copies are shared by content hash, so the same logo on 5,000 photos is one
//! file. Everything here is plain filesystem and SQLite work, safe off the GTK
//! thread.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result};
use rusqlite::{params, Connection};

use super::model::EditRecipe;
use super::overlays::{
    copy_directories, overlays_dir, prepare_overlay_bytes, readable_file, source_file_path,
};

const COPY_EXTENSIONS: [&str; 3] = ["png", "jpg", "jpeg"];

fn trace(message: &str) {
    if std::env::var("PIC_OVERLAY_TRACE").is_ok_and(|value| value == "1") {
        eprintln!("PIC_OVERLAY {message}");
    }
}

/// Hashes copied by this process. A cleanup never removes them: an editor may
/// hold an imported overlay that is not saved in any recipe yet, and a copy
/// pass may have written a copy before its recipe update lands.
fn session_copies() -> &'static Mutex<HashSet<String>> {
    static COPIES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    COPIES.get_or_init(|| Mutex::new(HashSet::new()))
}

fn reserve(hash: &str) {
    if let Ok(mut copies) = session_copies().lock() {
        copies.insert(hash.to_string());
    }
}

/// A newly chosen overlay image, copied into the managed folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedOverlay {
    pub hash: String,
    pub width: u32,
    pub height: u32,
}

/// Validate the image at `source` (PNG or JPG), copy it into the managed
/// folder and return its hash and size.
pub fn import(source: &Path) -> Result<ImportedOverlay> {
    let bytes = std::fs::read(source)
        .with_context(|| format!("could not read overlay image {}", source.display()))?;
    let prepared = prepare_overlay_bytes(&bytes, "")?;
    let hash = store_validated(&bytes)?;
    Ok(ImportedOverlay {
        hash,
        width: prepared.width,
        height: prepared.height,
    })
}

/// Copy the original at `source` into the managed folder, unless a copy with
/// its content already exists, and return the content hash.
fn store_copy(source: &Path) -> Result<String> {
    let bytes = std::fs::read(source)
        .with_context(|| format!("could not read overlay image {}", source.display()))?;
    let hash = content_hash(&bytes);
    reserve(&hash);
    if managed_copy(&hash).is_some() {
        return Ok(hash);
    }
    prepare_overlay_bytes(&bytes, "")?;
    store_validated(&bytes)
}

fn content_hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Write already validated image bytes into the managed folder.
fn store_validated(bytes: &[u8]) -> Result<String> {
    let hash = content_hash(bytes);
    reserve(&hash);
    if managed_copy(&hash).is_some() {
        return Ok(hash);
    }
    let extension = match image::guess_format(bytes)? {
        image::ImageFormat::Png => "png",
        _ => "jpg",
    };
    write_copy(&hash, extension, |temporary| {
        std::fs::write(temporary, bytes).map(|_| ())
    })?;
    Ok(hash)
}

/// Write a copy through a temporary file and a rename, so a render thread can
/// never read a half-written copy.
fn write_copy(
    hash: &str,
    extension: &str,
    write: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<PathBuf> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let directory = overlays_dir();
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("could not create overlay folder {}", directory.display()))?;
    let path = directory.join(format!("{hash}.{extension}"));
    let temporary = directory.join(format!(
        ".{hash}.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    write(&temporary)
        .with_context(|| format!("could not write overlay copy {}", temporary.display()))?;
    if let Err(error) = std::fs::rename(&temporary, &path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(anyhow::Error::new(error)
            .context(format!("could not store overlay copy {}", path.display())));
    }
    trace(&format!("copy_stored path={}", path.display()));
    Ok(path)
}

/// The copy of `hash` in the managed folder, if there is one.
fn managed_copy(hash: &str) -> Option<PathBuf> {
    let directory = overlays_dir();
    COPY_EXTENSIONS
        .iter()
        .map(|extension| directory.join(format!("{hash}.{extension}")))
        .find(|path| path.is_file())
}

/// One pass of bringing recipes' copies up to date. Each original is read and
/// hashed at most once per pass, however many recipes use it.
#[derive(Default)]
pub struct CopyPass {
    originals: HashMap<PathBuf, Option<String>>,
}

impl CopyPass {
    /// Refresh every overlay of `recipe`; returns whether the recipe changed.
    ///
    /// An overlay whose original is readable points at a copy of its current
    /// content (an edited original gets a new copy). One whose original is
    /// gone keeps the copy it has. A hash-only overlay found only in the
    /// legacy thumbnail-cache folder is copied into the managed folder.
    pub fn refresh(&mut self, recipe: &mut EditRecipe) -> bool {
        let mut changed = false;
        for overlay in &mut recipe.overlays {
            let link = overlay.source.clone().or_else(|| {
                overlay
                    .asset
                    .starts_with("file:")
                    .then(|| overlay.asset.clone())
            });
            let Some(link) = link else {
                self.adopt_legacy_copy(&overlay.asset);
                continue;
            };
            let Some(path) = source_file_path(&link) else {
                continue;
            };
            let hash = self
                .originals
                .entry(path.clone())
                .or_insert_with(|| {
                    if !readable_file(&path) {
                        return None;
                    }
                    store_copy(&path)
                        .map_err(|error| {
                            eprintln!("Could not copy overlay image {}: {error:#}", path.display())
                        })
                        .ok()
                })
                .clone();
            let Some(hash) = hash else {
                continue;
            };
            if overlay.asset != hash || overlay.source.as_deref() != Some(link.as_str()) {
                overlay.asset = hash;
                overlay.source = Some(link);
                changed = true;
            }
        }
        changed
    }

    fn adopt_legacy_copy(&mut self, hash: &str) {
        if hash.is_empty() || managed_copy(hash).is_some() {
            return;
        }
        reserve(hash);
        let Some(legacy) = copy_directories()
            .into_iter()
            .skip(1)
            .find_map(|directory| {
                COPY_EXTENSIONS
                    .iter()
                    .map(|extension| directory.join(format!("{hash}.{extension}")))
                    .find(|path| path.is_file())
            })
        else {
            return;
        };
        let extension = legacy
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("png")
            .to_string();
        if let Err(error) = write_copy(hash, &extension, |temporary| {
            std::fs::copy(&legacy, temporary).map(|_| ())
        }) {
            eprintln!(
                "Could not move legacy overlay {}: {error:#}",
                legacy.display()
            );
        }
    }
}

/// Bring the copies of every saved recipe in a library up to date (see
/// [`CopyPass::refresh`]) and save the recipes that changed. This is
/// bookkeeping, not an edit: it records no History event, and a recipe the
/// user changed meanwhile is left for the next pass. Returns how many recipes
/// were updated.
pub fn copy_library_overlays(connection: &Connection) -> Result<usize> {
    let rows = {
        let mut statement = connection
            .prepare("SELECT id, edit_recipe FROM photos WHERE edit_recipe LIKE '%|ov=%'")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut pass = CopyPass::default();
    let mut updated = 0;
    for (id, encoded) in rows {
        let mut recipe = EditRecipe::decode(&encoded);
        if !pass.refresh(&mut recipe) {
            continue;
        }
        updated += connection.execute(
            "UPDATE photos SET edit_recipe = ?1 WHERE id = ?2 AND edit_recipe = ?3",
            params![recipe.encode(), id, encoded],
        )?;
    }
    Ok(updated)
}

/// Run [`copy_library_overlays`] for the library at `database` on a worker.
pub fn copy_library_overlays_in_background(database: PathBuf) {
    std::thread::spawn(move || {
        match crate::db::open_existing(&database)
            .and_then(|connection| copy_library_overlays(&connection))
        {
            Ok(updated) => trace(&format!("library_pass updated={updated}")),
            Err(error) => eprintln!("Could not copy overlay images: {error:#}"),
        }
    });
}

/// Outcome of one [`remove_unused_copies`] run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OverlayCleanup {
    /// Copies still used by some recipe or collage.
    pub kept: usize,
    /// Copies deleted because nothing uses them.
    pub removed: usize,
    pub bytes_freed: u64,
}

/// Delete overlay copies that no photo recipe (trashed photos included) or
/// collage draft in any known library uses. Every library must be readable:
/// if one is not, nothing is removed, since its recipes are unknown.
pub fn remove_unused_copies() -> Result<OverlayCleanup> {
    let mut databases = crate::db::known_libraries()?
        .into_iter()
        .map(|library| (library.name, library.path))
        .collect::<Vec<_>>();
    if let Ok(active) = crate::db::active_database_path() {
        if !databases.iter().any(|(_, path)| path == &active) {
            databases.push(("the open library".to_string(), active));
        }
    }
    let mut referenced = HashSet::new();
    for (name, path) in &databases {
        let connection = path
            .is_file()
            .then(|| crate::db::open_existing(path))
            .transpose()
            .ok()
            .flatten()
            .with_context(|| {
                format!(
                    "library “{name}” is unavailable ({}). Nothing was removed. Reconnect it, or remove it from Known libraries",
                    path.display()
                )
            })?;
        referenced.extend(
            referenced_hashes(&connection)
                .with_context(|| format!("could not read the overlays of library “{name}”"))?,
        );
    }
    if let Ok(copies) = session_copies().lock() {
        referenced.extend(copies.iter().cloned());
    }
    remove_unused_in(&copy_directories(), &referenced)
}

/// Every content hash a library's recipes and collage drafts mention.
fn referenced_hashes(connection: &Connection) -> Result<HashSet<String>> {
    let mut hashes = HashSet::new();
    for query in [
        "SELECT edit_recipe FROM photos WHERE edit_recipe LIKE '%ov=%'",
        "SELECT draft FROM collage_projects WHERE draft LIKE '%ov=%'",
        "SELECT draft FROM collage_drafts WHERE draft LIKE '%ov=%'",
    ] {
        let mut statement = connection.prepare(query)?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        for text in rows {
            collect_hashes(&text?, &mut hashes);
        }
    }
    Ok(hashes)
}

/// Collect every run of exactly 64 hex digits in `text`. Reading hashes from
/// the raw text (rather than decoding recipes) also finds those inside collage
/// drafts, where recipes are nested strings, and never undercounts.
fn collect_hashes(text: &str, hashes: &mut HashSet<String>) {
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if !bytes[start].is_ascii_hexdigit() {
            start += 1;
            continue;
        }
        let end = bytes[start..]
            .iter()
            .position(|byte| !byte.is_ascii_hexdigit())
            .map_or(bytes.len(), |offset| start + offset);
        if end - start == 64 {
            hashes.insert(text[start..end].to_ascii_lowercase());
        }
        start = end;
    }
}

fn copy_hash(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if !COPY_EXTENSIONS.contains(&extension.as_str()) {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    (stem.len() == 64 && stem.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| stem.to_ascii_lowercase())
}

/// Remove the copies in `directories` whose hash is not `referenced`. Only
/// regular files named `<hash>.png|jpg|jpeg` are candidates; anything else
/// (temporary files, folders, links) is left alone.
fn remove_unused_in(
    directories: &[PathBuf],
    referenced: &HashSet<String>,
) -> Result<OverlayCleanup> {
    let mut cleanup = OverlayCleanup::default();
    for directory in directories {
        let entries = match std::fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(anyhow::Error::new(error).context(format!(
                    "could not read overlay folder {}",
                    directory.display()
                )))
            }
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let Some(hash) = copy_hash(&path) else {
                continue;
            };
            let metadata = entry.metadata()?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            if referenced.contains(&hash) {
                cleanup.kept += 1;
                continue;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    cleanup.removed += 1;
                    cleanup.bytes_freed += metadata.len();
                    trace(&format!("copy_removed path={}", path.display()));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(anyhow::Error::new(error)
                        .context(format!("could not remove overlay copy {}", path.display())))
                }
            }
        }
    }
    Ok(cleanup)
}

#[cfg(test)]
mod tests {
    use super::super::model::OverlaySpec;
    use super::super::overlays::{load_overlay, OVERLAY_DIR_ENV_VAR};
    use super::*;
    use gio::prelude::FileExt;

    /// Serializes tests that point the managed folder elsewhere (process-wide).
    static FS_LOCK: Mutex<()> = Mutex::new(());

    struct Fixture {
        root: PathBuf,
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let guard = FS_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!(
                "pic-overlay-store-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(root.join("originals")).unwrap();
            unsafe { std::env::set_var(OVERLAY_DIR_ENV_VAR, root.join("copies")) };
            Self {
                root,
                _guard: guard,
            }
        }

        fn original(&self, name: &str, pixel: [u8; 4]) -> PathBuf {
            let path = self.root.join("originals").join(name);
            std::fs::write(&path, png_bytes(4, 2, pixel)).unwrap();
            path
        }

        fn copies(&self) -> Vec<String> {
            let mut names = std::fs::read_dir(self.root.join("copies"))
                .map(|entries| {
                    entries
                        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            names.sort();
            names
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            unsafe { std::env::remove_var(OVERLAY_DIR_ENV_VAR) };
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn png_bytes(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba(pixel));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    fn uri(path: &Path) -> String {
        gio::File::for_path(path).uri().to_string()
    }

    fn imported_overlay(path: &Path) -> OverlaySpec {
        let imported = import(path).unwrap();
        let mut overlay = OverlaySpec::new_centered(imported.hash);
        overlay.source = Some(uri(path));
        overlay
    }

    #[test]
    fn a_moved_original_still_draws_from_its_copy() {
        let fixture = Fixture::new("moved");
        let original = fixture.original("logo.png", [255, 0, 0, 255]);
        let overlay = imported_overlay(&original);
        assert_eq!(fixture.copies().len(), 1);

        std::fs::rename(&original, fixture.root.join("elsewhere.png")).unwrap();

        let image = load_overlay(&overlay).expect("the copy is drawn");
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn an_edited_original_is_drawn_and_gets_a_new_copy() {
        let fixture = Fixture::new("edited");
        let original = fixture.original("logo.png", [255, 0, 0, 255]);
        let mut recipe = EditRecipe::default();
        recipe.overlays.push(imported_overlay(&original));
        let first_hash = recipe.overlays[0].asset.clone();

        // A different size as well as colour, so the file's identity changes
        // even on filesystems with coarse modification times.
        let image = image::RgbaImage::from_pixel(6, 2, image::Rgba([0, 0, 255, 255]));
        image.save(&original).unwrap();

        let drawn = load_overlay(&recipe.overlays[0]).unwrap();
        assert_eq!(drawn.get_pixel(0, 0).0, [0, 0, 255, 255]);

        assert!(CopyPass::default().refresh(&mut recipe));
        assert_ne!(recipe.overlays[0].asset, first_hash);
        assert_eq!(
            recipe.overlays[0].source.as_deref(),
            Some(uri(&original).as_str())
        );
        assert_eq!(fixture.copies().len(), 2);
        assert!(
            !CopyPass::default().refresh(&mut recipe),
            "a second pass changes nothing"
        );
    }

    #[test]
    fn a_link_only_recipe_gains_a_copy_and_keeps_its_link() {
        let fixture = Fixture::new("legacy-link");
        let original = fixture.original("logo.png", [0, 255, 0, 255]);
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let mut recipe = EditRecipe::default();
        recipe
            .overlays
            .push(OverlaySpec::new_centered(uri(&original)));
        connection
            .execute(
                "INSERT INTO photos(id, path, folder_id, edit_recipe) VALUES (1, '/p.jpg', NULL, ?1)",
                [recipe.encode()],
            )
            .unwrap();

        assert_eq!(copy_library_overlays(&connection).unwrap(), 1);

        let saved: String = connection
            .query_row("SELECT edit_recipe FROM photos WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        let overlay = &EditRecipe::decode(&saved).overlays[0];
        assert_eq!(overlay.source.as_deref(), Some(uri(&original).as_str()));
        assert_eq!(overlay.asset.len(), 64);
        let history: i64 = connection
            .query_row("SELECT count(*) FROM editing_events", [], |row| row.get(0))
            .unwrap();
        assert_eq!(history, 0, "copying is not an edit");

        std::fs::remove_file(&original).unwrap();
        assert!(
            load_overlay(overlay).is_some(),
            "the copy survives the original"
        );
    }

    #[test]
    fn cleanup_keeps_referenced_copies_and_removes_the_rest() {
        let fixture = Fixture::new("cleanup");
        let used = import(&fixture.original("used.png", [1, 2, 3, 255])).unwrap();
        let unused = import(&fixture.original("unused.png", [4, 5, 6, 255])).unwrap();
        let copies = fixture.root.join("copies");
        std::fs::write(copies.join(".pending.tmp"), b"x").unwrap();
        std::fs::write(copies.join("notes.txt"), b"x").unwrap();

        let mut recipe = EditRecipe::default();
        recipe.overlays.push(OverlaySpec::new_centered(&used.hash));
        let draft = serde_json::json!({ "tiles": [{ "edit_recipe": recipe.encode() }] });
        let mut referenced = HashSet::new();
        collect_hashes(&draft.to_string(), &mut referenced);

        let cleanup = remove_unused_in(&[copies], &referenced).unwrap();

        assert_eq!((cleanup.kept, cleanup.removed), (1, 1));
        assert!(cleanup.bytes_freed > 0);
        let remaining = fixture.copies();
        assert!(remaining.contains(&format!("{}.png", used.hash)));
        assert!(!remaining.contains(&format!("{}.png", unused.hash)));
        assert!(remaining.contains(&".pending.tmp".to_string()));
        assert!(remaining.contains(&"notes.txt".to_string()));
    }

    #[test]
    fn hashes_are_whole_64_digit_runs() {
        let hash = "a".repeat(64);
        let mut found = HashSet::new();
        collect_hashes(
            &format!(
                r#"[{{"a":"{hash}"}}] {} {}"#,
                "b".repeat(63),
                "c".repeat(65)
            ),
            &mut found,
        );
        assert_eq!(found, HashSet::from([hash]));
    }
}
