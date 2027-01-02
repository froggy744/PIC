//! A photo PIC took itself, a screenshot or one of the webcam: its file below
//! Pictures and its place in the library.
use super::PhotoActionContext;
use crate::db;
use anyhow::{Context, Result};
use std::{
    fs,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    rc::Rc,
};

/// The folder `name` in the user's Pictures.
pub(super) fn folder(name: &str) -> Result<PathBuf> {
    Ok(dirs::picture_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Pictures")))
        .context("Could not locate Pictures")?
        .join(name))
}

/// "2027-01-02 10-15-30", for a file name.
pub(super) fn timestamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H-%M-%S").to_string()
}

/// Write `<stem>.<extension>` in `directory`, or `<stem> (1).<extension>`
/// when that is taken. Only a complete file gets its name: a watcher must
/// never read a partial one.
pub(super) fn publish(
    directory: &Path,
    stem: &str,
    extension: &str,
    write: impl FnOnce(&mut fs::File) -> Result<()>,
) -> Result<PathBuf> {
    fs::create_dir_all(directory)?;
    let temp = directory.join(format!(".pic-{}.tmp", glib::uuid_string_random()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| -> Result<PathBuf> {
        write(&mut file)?;
        file.sync_all()?;
        for n in 0.. {
            let suffix = if n == 0 {
                String::new()
            } else {
                format!(" ({n})")
            };
            let path = directory.join(format!("{stem}{suffix}.{extension}"));
            match crate::edit::export_batch::publish_export(&temp, &path, false) {
                Ok(()) => return Ok(path),
                Err(e)
                    if e.downcast_ref::<std::io::Error>()
                        .is_some_and(|io| io.kind() == std::io::ErrorKind::AlreadyExists) =>
                {
                    continue
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

/// Put the saved photo in the library `database` and show it there. None when
/// another library was opened meanwhile. Waits for a scan under way.
pub(super) async fn add_to_library(
    context: &PhotoActionContext,
    rebuild_watches: &Rc<dyn Fn()>,
    database: PathBuf,
    path: PathBuf,
) -> Result<Option<i64>> {
    let target = database.clone();
    let (id, sidebar) = gio::spawn_blocking(move || {
        let id = crate::scanner::index_saved_photo(&target, &path)
            .with_context(|| format!("Saved {} but could not import it", path.display()))?;
        // Read the library-wide counts off the main thread.
        let sidebar = db::open_existing(&target)
            .and_then(|db| Ok((db::folders(&db)?, db::sidebar_counts(&db)?)));
        Ok::<_, anyhow::Error>((id, sidebar))
    })
    .await
    .unwrap_or_else(|_| Err(anyhow::anyhow!("The import stopped")))?;
    if db::connection_path(&context.connection.borrow())? != database {
        return Ok(None);
    }
    match sidebar {
        Ok((folders, counts)) => {
            if let Some(sidebar) = context.sidebar.borrow().as_ref() {
                crate::sidebar::refresh(sidebar, &folders, counts, context.on_unavailable.clone());
            }
            if folders.iter().any(|folder| folder.watched) {
                rebuild_watches();
            }
        }
        Err(error) => eprintln!("Could not refresh the folder of a captured photo: {error:#}"),
    }
    super::refresh_smart_album_counts(context);
    if let Some(gallery) = context.gallery.borrow().upgrade() {
        super::refresh_grid_preserving_folder_viewport(
            &context.connection,
            context.filter.get(),
            &context.search.borrow(),
            context.sort.get(),
            &gallery,
        );
    }
    Ok(Some(id))
}
