//! The About page's update rows: what the **Update check** found, and the
//! switch that turns the daily check off.

use gtk4 as gtk;
use gtk4::prelude::*;

use super::{append_row, open_link, settings_list};
use crate::update_check::{notice, Status, RELEASE_PAGE};

const CHECK: &str = "Check now";
const GET: &str = "Get it";

pub(crate) fn update_rows() -> gtk::ListBox {
    let updates = notice::shared();
    let list = settings_list();

    let action = gtk::Button::with_label(CHECK);
    let status = append_row(&list, "Updates", Some(""), Some(action.upcast_ref()))
        .expect("the row has a subtitle");
    updates.follow(&action, {
        let status = status.clone();
        move |action, updates| {
            let (text, label) = match updates.status() {
                _ if updates.asking() => ("Checking…".to_owned(), CHECK),
                Status::NeverChecked => ("Not checked yet.".to_owned(), CHECK),
                Status::UpToDate => ("PIC is up to date.".to_owned(), CHECK),
                Status::Publishing { version } => (
                    format!(
                        "PIC {version} is out, but the file for your package is not ready yet."
                    ),
                    CHECK,
                ),
                Status::Available { version, advice } => {
                    (format!("PIC {version} is available. {advice}"), GET)
                }
            };
            status.set_text(&text);
            action.set_label(label);
            action.set_sensitive(!updates.asking());
            if status.is_mapped() {
                updates.mark_seen();
            }
        }
    });
    action.connect_clicked(move |action| {
        let updates = notice::shared();
        if matches!(updates.status(), Status::Available { .. }) {
            open_link(action, RELEASE_PAGE);
            return;
        }
        let status = status.downgrade();
        updates.ask(move |failure| {
            if let (Some(reason), Some(status)) = (failure, status.upgrade()) {
                eprintln!("Could not check for updates: {reason}");
                status.set_text(
                    "Could not reach GitHub. Check your internet connection and try again.",
                );
            }
        });
    });

    let automatic = gtk::Switch::new();
    automatic.set_active(updates.automatic());
    automatic.connect_active_notify(|switch| notice::shared().set_automatic(switch.is_active()));
    append_row(
        &list,
        "Check for updates automatically",
        Some("Asks GitHub once a day. Nothing about you or your photos is sent."),
        Some(automatic.upcast_ref()),
    );

    list.connect_map(|_| notice::shared().mark_seen());
    list
}
