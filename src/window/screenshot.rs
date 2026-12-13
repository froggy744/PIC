//! Capture through the desktop, then open a catalogued photo in Draw.
mod portal;

use super::{activity::OperationKind, Front, PhotoActionContext};
use crate::{db, operation_outcome::FileOutcome};
use anyhow::{Context, Result};
use gtk4::{self as gtk, prelude::*};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

pub(super) fn install(
    context: PhotoActionContext,
    rebuild_watches: Rc<dyn Fn()>,
    open_draw: Rc<dyn Fn(i64)>,
) {
    let button = gtk::Button::from_icon_name("camera-photo-symbolic");
    button.set_tooltip_text(Some("Take Screenshot…"));
    context.info.append_menu_action(&button, "Take Screenshot…");
    button.connect_clicked(move |button| {
        let anchor = context.info.action_anchor(button);
        let context = context.clone();
        let button = button.clone();
        let rebuild = rebuild_watches.clone();
        let open_draw = open_draw.clone();
        // Let the More drawer release its grab before showing the timer.
        glib::idle_add_local_once(move || {
            if anchor.is_mapped() && button.is_sensitive() {
                timer(&anchor, move |delay| {
                    if !button.is_sensitive() {
                        return;
                    }
                    button.set_sensitive(false);
                    let button = button.clone();
                    let context = context.clone();
                    let rebuild = rebuild.clone();
                    let open_draw = open_draw.clone();
                    glib::spawn_future_local(async move {
                        if let Err(error) = run(&context, delay, rebuild, open_draw).await {
                            let activity = context.operation_progress.activity();
                            activity
                                .begin(
                                    OperationKind::Other("screenshot".into()),
                                    "Screenshot",
                                    None,
                                )
                                .finish(&format!("Screenshot failed: {error:#}"));
                        }
                        button.set_sensitive(true);
                    });
                });
            }
        });
    });
}

fn timer(anchor: &gtk::Widget, take: impl Fn(u64) + 'static) {
    let picker = gtk::Popover::new();
    picker.set_parent(anchor);
    picker.set_position(gtk::PositionType::Top);
    picker.connect_closed(|p| p.unparent());
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let take = Rc::new(take);
    for (label, delay) in [("Now", 0), ("3 s", 3), ("5 s", 5), ("10 s", 10)] {
        let choice = gtk::Button::with_label(label);
        choice.add_css_class("flat");
        let picker = picker.downgrade();
        let take = take.clone();
        choice.connect_clicked(move |_| {
            if let Some(p) = picker.upgrade() {
                p.popdown();
                take(delay);
            }
        });
        row.append(&choice);
    }
    picker.set_child(Some(&row));
    picker.popup();
}

async fn run(
    context: &PhotoActionContext,
    delay: u64,
    rebuild: Rc<dyn Fn()>,
    open_draw: Rc<dyn Fn(i64)>,
) -> Result<()> {
    let Some(window) = context.window.upgrade() else {
        return Ok(());
    };
    let database = db::connection_path(&context.connection.borrow())?;
    window.set_visible(false);
    // Allow the compositor to remove the window even with no timer selected.
    glib::timeout_future(Duration::from_millis((delay * 1000).max(200))).await;
    let capture = portal::capture().await;
    window.present();
    let Some(uri) = capture? else {
        return Ok(());
    };
    let operation = context.operation_progress.activity().begin(
        OperationKind::Import,
        "Importing screenshot",
        Some(1),
    );
    let target = database.clone();
    let result = gio::spawn_blocking(move || {
        let pictures = dirs::picture_dir()
            .or_else(|| dirs::home_dir().map(|p| p.join("Pictures")))
            .context("Could not locate Pictures")?;
        let path = save(
            &uri,
            &pictures.join("Screenshots"),
            &chrono::Local::now().format("%Y-%m-%d %H-%M-%S").to_string(),
        )?;
        let id = crate::scanner::index_saved_photo(&target, &path)
            .with_context(|| format!("Saved {} but could not import it", path.display()))?;
        // Read the library-wide counts off the main thread.
        let sidebar = db::open_existing(&target)
            .and_then(|db| Ok((db::folders(&db)?, db::sidebar_counts(&db)?)));
        Ok::<_, anyhow::Error>((path, id, sidebar))
    })
    .await
    .unwrap_or_else(|_| Err(anyhow::anyhow!("Screenshot worker stopped")));
    let (path, id, sidebar) = match result {
        Ok(saved) => saved,
        Err(error) => {
            operation.finish(&format!("Screenshot failed: {error:#}"));
            return Ok(());
        }
    };
    operation.file(path, FileOutcome::Imported, String::new());
    operation.finish("Screenshot imported");
    if db::connection_path(&context.connection.borrow())? != database {
        return Ok(());
    }
    match sidebar {
        Ok((folders, counts)) => {
            if let Some(sidebar) = context.sidebar.borrow().as_ref() {
                crate::sidebar::refresh(sidebar, &folders, counts, context.on_unavailable.clone());
            }
            if folders.iter().any(|folder| folder.watched) {
                rebuild();
            }
        }
        Err(error) => eprintln!("Could not refresh screenshot folder: {error:#}"),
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
    // A long scan may have let the user start another edit meanwhile.
    if context
        .front
        .upgrade()
        .is_some_and(|f| !matches!(f.current(), Front::Editor | Front::Collage | Front::Compare))
    {
        open_draw(id);
    }
    Ok(())
}

fn save(uri: &str, directory: &Path, timestamp: &str) -> Result<PathBuf> {
    let source = gio::File::for_uri(uri)
        .path()
        .context("Expected a local screenshot URI")?;
    let bytes = fs::read(source)?;
    let format = image::guess_format(&bytes)?;
    let decoded = image::load_from_memory_with_format(&bytes, format)?;
    fs::create_dir_all(directory)?;
    // Only publish a complete PNG. A watcher must never read a partial file.
    let temp = directory.join(format!(".pic-{}.tmp", glib::uuid_string_random()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let result = (|| -> Result<PathBuf> {
        if format == image::ImageFormat::Png {
            file.write_all(&bytes)?; // Preserve the desktop's colour profile.
        } else {
            decoded.write_to(&mut file, image::ImageFormat::Png)?;
        }
        file.sync_all()?;
        for n in 0.. {
            let suffix = if n == 0 {
                String::new()
            } else {
                format!(" ({n})")
            };
            let path = directory.join(format!("Screenshot {timestamp}{suffix}.png"));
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

#[cfg(test)]
mod tests;
