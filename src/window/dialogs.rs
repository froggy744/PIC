/// The dialog opens at once and fills in: a large folder's photos and one file
/// check per photo take long, longest on a slow or sleeping drive.
fn show_folder_statistics(
    parent: &gtk::Widget,
    connection: Rc<RefCell<Connection>>,
    folder: db::Folder,
) {
    let dialog = adw::AlertDialog::builder()
        .heading(format!("{} statistics", folder.name))
        .body(format!("{}\n\nCounting photos\u{2026}", folder.path))
        .close_response("close")
        .build();
    dialog.add_response("close", "Close");
    dialog.present(Some(parent));
    let database = db::connection_path(&connection.borrow());
    let shown = dialog.downgrade();
    let path = folder.path.clone();
    crate::background_job::run(
        move || folder_statistics(&db::open_existing(&database?)?, &folder),
        move |body| {
            if let Some(dialog) = shown.upgrade() {
                dialog.set_body(&body.unwrap_or_else(|error| {
                    format!("{path}\n\nCould not count the photos: {error}")
                }));
            }
        },
    );
}

fn folder_statistics(connection: &Connection, folder: &db::Folder) -> anyhow::Result<String> {
    let photos = db::photos(connection, Some(folder.id), false, None)?;
    let direct_photos = photos
        .iter()
        .filter(|photo| photo.folder_id == Some(folder.id))
        .count();
    let available = photos
        .iter()
        .filter(|photo| crate::source::cached_file_available(&photo.path))
        .count();
    let total_bytes: u64 = photos
        .iter()
        .filter_map(|photo| photo.size_bytes)
        .filter_map(|size| u64::try_from(size).ok())
        .sum();
    Ok(format!(
        "{}\n\nTotal photos: {}\nPhotos directly in this folder: {}\nSubfolders: {}\nOriginals available: {}\nOriginals unavailable: {}\nTotal file size: {}",
        folder.path,
        photos.len(),
        direct_photos,
        folder.subfolder_count,
        available,
        photos.len().saturating_sub(available),
        format_folder_bytes(total_bytes),
    ))
}


fn format_folder_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub(crate) fn debug_log(message: &str) {
    use std::io::Write;
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/tmp/pic-ui-debug.log")
    else {
        return;
    };
    let _ = writeln!(file, "{message}");
}

fn install_close_confirmation(
    window: &adw::ApplicationWindow,
    save_session: Rc<dyn Fn()>,
) {
    let close_confirmation_open = Rc::new(Cell::new(false));
    let close_confirmation_allowed = Rc::new(Cell::new(false));
    let close_confirmation_open_for_request = close_confirmation_open.clone();
    let close_confirmation_allowed_for_request = close_confirmation_allowed.clone();
    window.connect_close_request(move |window| {
        if close_confirmation_allowed_for_request.get() {
            return glib::Propagation::Proceed;
        }
        if close_confirmation_open_for_request.replace(true) {
            return glib::Propagation::Stop;
        }

        let dialog = adw::AlertDialog::builder()
            .heading("Close PIC?")
            .body("Are you sure you want to close the application?")
            .default_response("cancel")
            .close_response("cancel")
            .build();
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("close", "Close PIC");
        dialog.set_response_appearance("close", adw::ResponseAppearance::Destructive);

        let window_for_response = window.clone();
        let save_session_for_response = save_session.clone();
        let close_confirmation_open_for_response = close_confirmation_open_for_request.clone();
        let close_confirmation_allowed_for_response = close_confirmation_allowed_for_request.clone();
        dialog.connect_response(None, move |dialog, response| {
            close_confirmation_open_for_response.set(false);
            if response == "close" {
                save_session_for_response();
                close_confirmation_allowed_for_response.set(true);
                window_for_response.close();
            } else {
                dialog.close();
            }
        });
        dialog.present(Some(window));
        glib::Propagation::Stop
    });

}

#[cfg(test)]
mod folder_statistics_tests {
    use super::*;

    #[test]
    fn statistics_count_subfolders_and_what_can_be_opened() {
        let root = std::env::temp_dir().join(format!("pic-statistics-{}", std::process::id()));
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.jpg"), "x").unwrap();
        let path = root.to_string_lossy();
        let connection = db::open(&root.join("library.db")).unwrap();
        connection
            .execute_batch(&format!(
                "INSERT INTO folders(id,path,name,parent_id) VALUES
                    (1,'{path}','photos',NULL),(2,'{path}/sub','sub',1);
                 INSERT INTO photos(path,folder_id,size_bytes) VALUES
                    ('{path}/a.jpg',1,1024),('{path}/sub/gone.jpg',2,1024);"
            ))
            .unwrap();
        let folders = db::folders(&connection).unwrap();
        let folder = folders.iter().find(|folder| folder.id == 1).unwrap();
        let text = folder_statistics(&connection, folder).unwrap();
        for line in [
            "Total photos: 2",
            "Photos directly in this folder: 1",
            "Originals available: 1",
            "Originals unavailable: 1",
            "Total file size: 2.0 KB",
        ] {
            assert!(text.lines().any(|shown| shown == line), "{line} in {text}");
        }
        drop(connection);
        std::fs::remove_dir_all(root).unwrap();
    }
}
