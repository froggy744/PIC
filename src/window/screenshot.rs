//! Capture through the desktop, then open a catalogued photo in Draw.
mod portal;

use super::{activity::OperationKind, captured_photo, Front, PhotoActionContext};
use crate::{db, operation_outcome::FileOutcome};
use anyhow::{Context, Result};
use gtk4::{self as gtk, prelude::*};
use std::{
    cell::Cell,
    fs,
    io::Write,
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
    // Kept until PIC closes.
    let include_pic = Rc::new(Cell::new(false));
    button.connect_clicked(move |button| {
        let anchor = context.info.action_anchor(button);
        let context = context.clone();
        let button = button.clone();
        let rebuild = rebuild_watches.clone();
        let open_draw = open_draw.clone();
        let include_pic = include_pic.clone();
        // Let the More drawer release its grab before showing the timer.
        glib::idle_add_local_once(move || {
            if anchor.is_mapped() && button.is_sensitive() {
                timer(&anchor, include_pic.clone(), move |delay| {
                    if !button.is_sensitive() {
                        return;
                    }
                    button.set_sensitive(false);
                    let button = button.clone();
                    let context = context.clone();
                    let rebuild = rebuild.clone();
                    let open_draw = open_draw.clone();
                    let hide = !include_pic.get();
                    glib::spawn_future_local(async move {
                        if let Err(error) = run(&context, delay, hide, rebuild, open_draw).await {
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

fn timer(anchor: &gtk::Widget, include_pic: Rc<Cell<bool>>, take: impl Fn(u64) + 'static) {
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
    let include = gtk::CheckButton::with_label("Include PIC");
    include.set_tooltip_text(Some("Keep PIC on the screen, so that it is in the picture"));
    include.set_active(include_pic.get());
    include.connect_toggled(move |include| include_pic.set(include.is_active()));
    let choices = gtk::Box::new(gtk::Orientation::Vertical, 4);
    choices.append(&row);
    choices.append(&include);
    picker.set_child(Some(&choices));
    picker.popup();
}

async fn run(
    context: &PhotoActionContext,
    delay: u64,
    hide: bool,
    rebuild: Rc<dyn Fn()>,
    open_draw: Rc<dyn Fn(i64)>,
) -> Result<()> {
    let Some(window) = context.window.upgrade() else {
        return Ok(());
    };
    let database = db::connection_path(&context.connection.borrow())?;
    if hide {
        window.set_visible(false);
    }
    // Allow the compositor to remove the window, or only the timer's popover,
    // even with no timer selected.
    glib::timeout_future(Duration::from_millis((delay * 1000).max(200))).await;
    let capture = portal::capture().await;
    // A window that stayed may have been closed meanwhile.
    if hide {
        window.present();
    }
    let Some(uri) = capture? else {
        return Ok(());
    };
    let operation = context.operation_progress.activity().begin(
        OperationKind::Import,
        "Importing screenshot",
        Some(1),
    );
    let saved = gio::spawn_blocking(move || {
        save(
            &uri,
            &captured_photo::folder("Screenshots")?,
            &captured_photo::timestamp(),
        )
    })
    .await
    .unwrap_or_else(|_| Err(anyhow::anyhow!("Screenshot worker stopped")));
    let added = match saved {
        Ok(path) => captured_photo::add_to_library(context, &rebuild, database, path.clone())
            .await
            .map(|id| (path, id)),
        Err(error) => Err(error),
    };
    let (path, id) = match added {
        Ok(added) => added,
        Err(error) => {
            operation.finish(&format!("Screenshot failed: {error:#}"));
            return Ok(());
        }
    };
    operation.file(path, FileOutcome::Imported, String::new());
    operation.finish("Screenshot imported");
    let Some(id) = id else {
        return Ok(());
    };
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
    let name = format!("Screenshot {timestamp}");
    captured_photo::publish(directory, &name, "png", |file| {
        if format == image::ImageFormat::Png {
            file.write_all(&bytes)?; // Preserve the desktop's colour profile.
        } else {
            decoded.write_to(file, image::ImageFormat::Png)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests;
