//! The recovery window: what PIC shows when the last library cannot be opened
//! at startup. It asks again until a library opens or the user closes it.

use gtk4 as gtk;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::db::{self, LibraryArrival};

pub(crate) fn present(application: &adw::Application, error: &str) {
    // Startup recovery needs an application-owned parent even though the
    // normal main window cannot be built until a database is open. Keeping
    // this small window alive also gives native choosers a valid transient
    // parent instead of triggering GtkDialog's unparented-dialog warning.
    let parent = adw::ApplicationWindow::builder()
        .application(application)
        .title("PIC")
        .default_width(520)
        .default_height(320)
        .build();
    parent.present();
    ask(application, &parent, error);
}

fn ask(application: &adw::Application, parent: &adw::ApplicationWindow, error: &str) {
    let dialog = adw::AlertDialog::builder()
        .heading("Could not open the photo library")
        .body(format!(
            "{error}\n\nChoose another PIC database, create a new library, or close the app."
        ))
        .close_response("close")
        .build();
    dialog.add_response("close", "Close");
    dialog.add_response("create", "Create New Library");
    dialog.add_response("choose", "Choose Database…");
    dialog.set_response_appearance("choose", adw::ResponseAppearance::Suggested);
    let application = application.clone();
    let parent_for_response = parent.clone();
    let error = error.to_owned();
    dialog.connect_response(None, move |_, response| {
        let parent = &parent_for_response;
        match response {
            "create" => bring_in(
                &application,
                parent,
                LibraryArrival::Create {
                    name: "Default Library".into(),
                    description: String::new(),
                },
            ),
            "choose" => choose(&application, parent, &error),
            _ => parent.close(),
        }
    });
    dialog.present(Some(parent));
}

fn choose(application: &adw::Application, parent: &adw::ApplicationWindow, error: &str) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("SQLite databases"));
    filter.add_pattern("*.db");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let chooser = gtk::FileDialog::builder()
        .title("Open PIC Database")
        .accept_label("Open")
        .filters(&filters)
        .modal(true)
        .build();
    let application = application.clone();
    let parent_for_result = parent.clone();
    let error = error.to_owned();
    chooser.open(Some(parent), None::<&gio::Cancellable>, move |result| {
        match result.ok().and_then(|file| file.path()) {
            Some(path) => bring_in(&application, &parent_for_result, LibraryArrival::Open(path)),
            // Nothing chosen: back to the question.
            None => ask(&application, &parent_for_result, &error),
        }
    });
}

fn bring_in(
    application: &adw::Application,
    parent: &adw::ApplicationWindow,
    request: LibraryArrival,
) {
    let application = application.clone();
    let parent = parent.clone();
    crate::background_job::run(
        move || db::select_library(&request.bring_in()?.id),
        move |result| match result {
            Ok((_library, connection)) => {
                crate::window::build(&application, connection).present();
                parent.close();
            }
            Err(error) => {
                eprintln!("Could not open the chosen photo library: {error}");
                ask(&application, &parent, &error);
            }
        },
    );
}
