//! On-demand, paged view of a library's persisted operation outcomes.
use std::cell::{Cell, RefCell};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::OptionalExtension;

use super::activity::ActivityId;
use crate::operation_outcome::FileOutcome;

const PAGE_SIZE: i64 = 100;
const REPORT_FILE_QUERY: &str = "SELECT path,outcome,reason FROM operation_report_files
    WHERE report_id=?1 AND (?2='' OR outcome=?2)
      AND (?3='' OR instr(lower(path),lower(?3))>0 OR instr(lower(reason),lower(?3))>0)
    ORDER BY path";
type PathAction = Rc<dyn Fn(PathBuf)>;

fn retry_for_report<'a>(thumbnail: bool, scan_retry: &'a Option<PathAction>,
    thumbnail_retry: &'a Option<PathAction>) -> Option<&'a PathAction> {
    if thumbnail { thumbnail_retry.as_ref() } else { scan_retry.as_ref() }
}

#[derive(Clone)]
struct ReportSelection {
    status: Option<FileOutcome>,
    search: String,
}

struct ReportRow {
    path: PathBuf,
    outcome: FileOutcome,
    reason: String,
}

struct ReportPage {
    kind: String,
    name: String,
    started_at: i64,
    finished_at: Option<i64>,
    completed: i64,
    skipped: i64,
    failed: i64,
    rows: Vec<ReportRow>,
}

struct View {
    window: gtk::Window,
    summary: gtk::Label,
    list: gtk::Box,
    more: gtk::Button,
    search: gtk::SearchEntry,
    status: gtk::DropDown,
    export: gtk::Button,
    library: PathBuf,
    id: ActivityId,
    offset: Cell<i64>,
    generation: Cell<u64>,
    search_serial: Cell<u64>,
    missing_retries: Cell<u8>,
    locate: Option<PathAction>,
    retry: Option<PathAction>,
    thumbnail_retry: Option<PathAction>,
    retry_supported: Cell<bool>,
    thumbnail_report: Cell<bool>,
    locate_supported: Cell<bool>,
}

pub(super) fn present(
    anchor: &impl IsA<gtk::Widget>,
    library: PathBuf,
    id: ActivityId,
    locate: Option<PathAction>,
    retry: Option<PathAction>,
    thumbnail_retry: Option<PathAction>,
) -> gtk::Window {
    let window = gtk::Window::new();
    window.set_title(Some("Operation Report"));
    window.set_default_size(780, 600);
    window.set_transient_for(
        anchor
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok())
            .as_ref(),
    );
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    let summary = gtk::Label::new(Some("Loading report…"));
    summary.set_xalign(0.0);
    content.append(&summary);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search files"));
    search.set_hexpand(true);
    controls.append(&search);
    let status = gtk::DropDown::from_strings(FileOutcome::FILTER_LABELS);
    controls.append(&status);
    let copy = gtk::Button::with_label("Copy report");
    controls.append(&copy);
    let export = gtk::Button::with_label("Export");
    controls.append(&export);
    content.append(&controls);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_vexpand(true);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scroll.set_child(Some(&list));
    content.append(&scroll);
    let more = gtk::Button::with_label("Load more");
    more.set_visible(false);
    content.append(&more);
    window.set_child(Some(&content));
    let view = Rc::new(View {
        window,
        summary,
        list,
        more,
        search,
        status,
        export,
        library,
        id,
        offset: Cell::new(0),
        generation: Cell::new(0),
        search_serial: Cell::new(0),
        missing_retries: Cell::new(0),
        locate,
        retry,
        thumbnail_retry,
        retry_supported: Cell::new(false),
        thumbnail_report: Cell::new(false),
        locate_supported: Cell::new(false),
    });
    let retained = Rc::new(RefCell::new(Some(view.clone())));
    view.window.connect_close_request(move |_| {
        retained.borrow_mut().take();
        glib::Propagation::Proceed
    });
    let weak = Rc::downgrade(&view);
    view.search.connect_search_changed(move |_| {
        if let Some(view) = weak.upgrade() {
            let serial = view.search_serial.get().wrapping_add(1);
            view.search_serial.set(serial);
            let weak = Rc::downgrade(&view);
            glib::timeout_add_local_once(Duration::from_millis(150), move || {
                if let Some(view) = weak.upgrade() {
                    if view.search_serial.get() == serial {
                        view.load(true);
                    }
                }
            });
        }
    });
    let weak = Rc::downgrade(&view);
    view.status.connect_selected_notify(move |_| {
        if let Some(view) = weak.upgrade() {
            view.load(true);
        }
    });
    let weak = Rc::downgrade(&view);
    view.more.connect_clicked(move |_| {
        if let Some(view) = weak.upgrade() {
            view.load(false);
        }
    });
    let weak = Rc::downgrade(&view);
    copy.connect_clicked(move |_| {
        if let Some(view) = weak.upgrade() {
            view.copy_report();
        }
    });
    let weak = Rc::downgrade(&view);
    view.export.connect_clicked(move |_| {
        if let Some(view) = weak.upgrade() {
            view.export_clicked();
        }
    });
    view.window.present();
    view.load(true);
    view.window.clone()
}

impl View {
    fn export_clicked(self: &Rc<Self>) {
        let filtered = ReportSelection {
            status: self.filter(),
            search: self.search.text().to_string(),
        };
        if filtered.status.is_none() && filtered.search.is_empty() {
            self.choose_csv_path(ReportSelection {
                status: None,
                search: String::new(),
            });
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some("Export report"),
            Some("Choose which results to export."),
        );
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("all", "All results");
        dialog.add_response("filtered", "Filtered results");
        dialog.set_default_response(Some("all"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        dialog.choose(
            Some(&self.window),
            None::<&gio::Cancellable>,
            move |response| {
                if let Some(view) = weak.upgrade() {
                    match response.as_str() {
                        "all" => view.choose_csv_path(ReportSelection {
                            status: None,
                            search: String::new(),
                        }),
                        "filtered" => view.choose_csv_path(filtered.clone()),
                        _ => {}
                    }
                }
            },
        );
    }

    fn choose_csv_path(self: &Rc<Self>, selection: ReportSelection) {
        let weak = Rc::downgrade(self);
        crate::save_dialog::choose_export_save_path(
            &self.window,
            "Export Operation Report",
            "Export",
            &format!("operation-report-{}.csv", self.id.0),
            Some("csv"),
            None,
            Rc::new(move |destination, _confirmed_replace| {
                if let Some(view) = weak.upgrade() {
                    view.export_csv(destination, selection.clone());
                }
            }),
        );
    }

    fn export_csv(self: &Rc<Self>, destination: PathBuf, selection: ReportSelection) {
        self.export.set_sensitive(false);
        self.export.set_label("Exporting…");
        let library = self.library.clone();
        let id = self.id;
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = write_report_csv(&library, id, &destination, &selection)
                .map_err(|error| error.to_string());
            let _ = sender.send(result);
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(40), move || {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let Ok(result) = receiver.try_recv() else {
                return glib::ControlFlow::Continue;
            };
            view.export.set_sensitive(true);
            match result {
                Ok(_) => {
                    view.export.set_label("Exported");
                    let weak = Rc::downgrade(&view);
                    glib::timeout_add_local_once(Duration::from_secs(2), move || {
                        if let Some(view) = weak.upgrade() {
                            view.export.set_label("Export");
                        }
                    });
                }
                Err(error) => {
                    view.export.set_label("Export");
                    let dialog =
                        adw::AlertDialog::new(Some("Could not export report"), Some(&error));
                    dialog.add_response("close", "Close");
                    dialog.present(Some(&view.window));
                }
            }
            glib::ControlFlow::Break
        });
    }

    fn filter(&self) -> Option<FileOutcome> {
        FileOutcome::filter_at(self.status.selected())
    }

    fn load(self: &Rc<Self>, reset: bool) {
        if reset {
            self.missing_retries.set(0);
            self.offset.set(0);
            while let Some(child) = self.list.first_child() {
                self.list.remove(&child);
            }
        }
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        let offset = self.offset.get();
        let library = self.library.clone();
        let id = self.id;
        let search = self.search.text().to_string();
        let filter = self.filter().map(|outcome| outcome.key().to_owned()).unwrap_or_default();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| -> rusqlite::Result<Option<ReportPage>> {
                let db = crate::db::open_existing(&library)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
                let header: Option<(String, String, i64, Option<i64>, i64, i64)> = db.query_row(
                    "SELECT kind,name,started_at,finished_at,completed,failed FROM operation_reports WHERE id=?1",
                    [id.0 as i64], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?))).optional()?;
                let Some((kind, name, started_at, finished_at, completed, failed)) = header else {
                    return Ok(None);
                };
                let skipped: i64 = db.query_row("SELECT COUNT(*) FROM operation_report_files WHERE report_id=?1 AND outcome='skipped'", [id.0 as i64], |row| row.get(0))?;
                let mut statement =
                    db.prepare(&format!("{REPORT_FILE_QUERY} LIMIT ?4 OFFSET ?5"))?;
                let rows = statement
                    .query_map(
                        rusqlite::params![id.0 as i64, filter, search, PAGE_SIZE + 1, offset],
                        |row| {
                            Ok(ReportRow {
                                path: PathBuf::from(row.get::<_, String>(0)?),
                                outcome: FileOutcome::from_key(&row.get::<_, String>(1)?),
                                reason: row.get(2)?,
                            })
                        },
                    )?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(Some(ReportPage {
                    kind,
                    name,
                    started_at,
                    finished_at,
                    completed,
                    skipped,
                    failed,
                    rows,
                }))
            })();
            let _ = sender.send(result);
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(40), move || {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if view.generation.get() != generation {
                return glib::ControlFlow::Break;
            }
            let Ok(result) = receiver.try_recv() else {
                return glib::ControlFlow::Continue;
            };
            match result {
                Ok(Some(mut page)) => {
                    view.retry_supported.set(matches!(
                        page.kind.as_str(),
                        "import" | "refresh" | "thumbnail"
                    ));
                    view.thumbnail_report.set(page.kind == "thumbnail");
                    view.locate_supported.set(page.kind != "export");
                    view.summary.set_text(&format!(
                        "{} · {}  |  {}  |  {} completed · {} skipped · {} failed",
                        page.name,
                        report_time(page.started_at),
                        page.finished_at
                            .filter(|end| *end != page.started_at)
                            .map(report_time)
                            .unwrap_or_else(|| "In progress".into()),
                        super::format_count(page.completed.max(0) as usize),
                        super::format_count(page.skipped.max(0) as usize),
                        super::format_count(page.failed.max(0) as usize)
                    ));
                    let has_more = page.rows.len() > PAGE_SIZE as usize;
                    page.rows.truncate(PAGE_SIZE as usize);
                    let count = page.rows.len();
                    for row in page.rows {
                        view.append_row(row);
                    }
                    view.offset.set(offset + count as i64);
                    view.more.set_visible(has_more);
                }
                Ok(None) => {
                    if view.missing_retries.get() < 5 {
                        view.missing_retries.set(view.missing_retries.get() + 1);
                        let weak = Rc::downgrade(&view);
                        glib::timeout_add_local_once(Duration::from_millis(100), move || {
                            if let Some(view) = weak.upgrade() {
                                view.load(false);
                            }
                        });
                    } else {
                        view.summary.set_text("Report unavailable");
                    }
                }
                Err(error) => view
                    .summary
                    .set_text(&format!("Could not load report: {error}")),
            }
            glib::ControlFlow::Break
        });
    }

    fn append_row(&self, row: ReportRow) {
        if row.outcome.is_failed() {
            self.append_failed_row(row);
            return;
        }
        let item = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        item.set_margin_top(5);
        item.set_margin_bottom(5);
        let description = gtk::Box::new(gtk::Orientation::Vertical, 2);
        description.set_hexpand(true);
        let name = row
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = gtk::Label::new(Some(&format!("{} · {}", name, row.outcome.key())));
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        description.append(&title);
        let path = row.path.to_string_lossy().into_owned();
        let detail = gtk::Label::new(Some(&if row.reason.is_empty() {
            path.clone()
        } else {
            format!("{} · {}", path, row.reason)
        }));
        detail.set_xalign(0.0);
        detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
        detail.set_tooltip_text(Some(&path));
        detail.add_css_class("dim-label");
        description.append(&detail);
        item.append(&description);
        if let Some(locate) = self.locate.as_ref().filter(|_| self.locate_supported.get()) {
            let button = gtk::Button::from_icon_name("find-location-symbolic");
            button.add_css_class("flat");
            button.set_tooltip_text(Some("Locate in library"));
            let path = row.path.clone();
            let locate = locate.clone();
            button.connect_clicked(move |_| locate(path.clone()));
            item.append(&button);
        }
        let folder = gtk::Button::from_icon_name("folder-open-symbolic");
        folder.add_css_class("flat");
        folder.set_tooltip_text(Some("Open containing folder"));
        let parent = row.path.parent().map(PathBuf::from);
        folder.connect_clicked(move |_| {
            if let Some(parent) = &parent {
                let _ = gio::AppInfo::launch_default_for_uri(
                    &crate::source::file(&parent.to_string_lossy()).uri(),
                    None::<&gio::AppLaunchContext>,
                );
            }
        });
        item.append(&folder);
        let copy = gtk::Button::from_icon_name("edit-copy-symbolic");
        copy.add_css_class("flat");
        copy.set_tooltip_text(Some("Copy path"));
        // The display is always present for a realized report window.
        let copied_path = row.path.to_string_lossy().into_owned();
        copy.connect_clicked(move |button| button.clipboard().set_text(&copied_path));
        item.append(&copy);
        if row.outcome.is_failed() && self.retry_supported.get() {
            if let Some(retry) = &self.retry {
                let button = gtk::Button::from_icon_name("view-refresh-symbolic");
                button.add_css_class("flat");
                button.set_tooltip_text(Some("Retry failed"));
                let path = row.path.clone();
                let retry = retry.clone();
                button.connect_clicked(move |_| retry(path.clone()));
                item.append(&button);
            }
        }
        self.list.append(&item);
        self.list
            .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }

    fn append_failed_row(&self, row: ReportRow) {
        let item = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        item.set_margin_top(5);
        item.set_margin_bottom(5);
        let details = gtk::Box::new(gtk::Orientation::Vertical, 4);
        details.set_hexpand(true);
        let name = gtk::Label::new(Some(&row.path.file_name().map(|value| value.to_string_lossy()).unwrap_or_default()));
        name.set_xalign(0.0);
        details.append(&name);
        super::append_failure_details(&details, &row.path, &row.reason);
        item.append(&details);
        let status = gtk::Label::new(Some("Failed"));
        status.add_css_class("error");
        item.append(&status);
        if self.retry_supported.get() {
            if let Some(retry) = retry_for_report(self.thumbnail_report.get(),
                &self.retry, &self.thumbnail_retry) {
                let button = gtk::Button::with_label("Retry");
                button.add_css_class("flat");
                button.set_size_request(-1, 32);
                let path = row.path.clone(); let retry = retry.clone();
                button.connect_clicked(move |_| retry(path.clone()));
                item.append(&button);
            }
        }
        self.list.append(&item);
        self.list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }

    fn copy_report(self: &Rc<Self>) {
        let library = self.library.clone();
        let id = self.id;
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = (|| -> rusqlite::Result<String> {
                let db = crate::db::open_existing(&library)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
                let header: (String, i64, i64, i64) = db.query_row(
                    "SELECT name,started_at,completed,failed FROM operation_reports WHERE id=?1",
                    [id.0 as i64],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )?;
                let mut text = format!(
                    "{} · {} · {} completed · {} failed\n",
                    header.0,
                    report_time(header.1),
                    header.2,
                    header.3
                );
                let mut stmt = db.prepare(REPORT_FILE_QUERY)?;
                let rows = stmt.query_map(rusqlite::params![id.0 as i64, "", ""], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?;
                for row in rows {
                    let (path, outcome, reason) = row?;
                    text.push_str(&format!("{outcome}\t{path}\t{reason}\n"));
                }
                Ok(text)
            })();
            let _ = sender.send(result);
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(40), move || {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let Ok(result) = receiver.try_recv() else {
                return glib::ControlFlow::Continue;
            };
            if let Ok(text) = result {
                view.window.clipboard().set_text(&text);
            }
            glib::ControlFlow::Break
        });
    }
}

fn report_time(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%d %b %Y, %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| timestamp.to_string())
}

fn csv_timestamp(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default()
}

fn write_csv_row(output: &mut impl Write, fields: &[&str]) -> std::io::Result<()> {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            output.write_all(b",")?;
        }
        output.write_all(b"\"")?;
        for character in field.chars() {
            if character == '"' {
                output.write_all(b"\"\"")?;
            } else {
                let mut bytes = [0; 4];
                output.write_all(character.encode_utf8(&mut bytes).as_bytes())?;
            }
        }
        output.write_all(b"\"")?;
    }
    output.write_all(b"\r\n")
}

fn write_report_csv(
    library: &std::path::Path,
    id: ActivityId,
    destination: &std::path::Path,
    selection: &ReportSelection,
) -> anyhow::Result<usize> {
    use anyhow::Context;
    let db = crate::db::open_existing(library)?;
    let (operation, started_at, finished_at): (String, i64, Option<i64>) = db
        .query_row(
            "SELECT name,started_at,finished_at FROM operation_reports WHERE id=?1",
            [id.0 as i64],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .context("operation report is unavailable")?;
    let temporary = destination.with_file_name(format!(
        ".{}.{}.{}.tmp",
        destination
            .file_name()
            .unwrap_or_default()
            .to_string_lossy(),
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let result = (|| -> anyhow::Result<usize> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .with_context(|| format!("could not create {}", temporary.display()))?;
        let mut output = BufWriter::new(file);
        write_csv_row(
            &mut output,
            &[
                "filename",
                "full_path",
                "status",
                "reason",
                "operation",
                "library",
                "started_at",
                "finished_at",
            ],
        )?;
        let library_text = library.to_string_lossy();
        let started = csv_timestamp(started_at);
        let finished = finished_at.map(csv_timestamp).unwrap_or_default();
        let mut statement = db.prepare(REPORT_FILE_QUERY)?;
        let rows = statement.query_map(
            rusqlite::params![id.0 as i64,
                selection.status.as_ref().map_or("", FileOutcome::key), selection.search],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )?;
        let mut count = 0;
        for row in rows {
            let (path, status, reason) = row?;
            let filename = std::path::Path::new(&path)
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_default();
            write_csv_row(
                &mut output,
                &[
                    filename.as_ref(),
                    &path,
                    &status,
                    &reason,
                    &operation,
                    library_text.as_ref(),
                    &started,
                    &finished,
                ],
            )?;
            count += 1;
        }
        output.flush()?;
        drop(output);
        std::fs::rename(&temporary, destination)
            .with_context(|| format!("could not save {}", destination.display()))?;
        Ok(count)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_report_retry_targets_photo_instead_of_scan_root() {
        let scan_calls = Rc::new(Cell::new(0));
        let thumbnail_calls = Rc::new(RefCell::new(Vec::new()));
        let scan: Option<PathAction> = Some(Rc::new({
            let scan_calls = scan_calls.clone();
            move |_| scan_calls.set(scan_calls.get() + 1)
        }));
        let thumbnail: Option<PathAction> = Some(Rc::new({
            let thumbnail_calls = thumbnail_calls.clone();
            move |path| thumbnail_calls.borrow_mut().push(path)
        }));
        retry_for_report(true, &scan, &thumbnail).unwrap()(PathBuf::from("/photos/failed.jpg"));
        assert_eq!(*thumbnail_calls.borrow(), vec![PathBuf::from("/photos/failed.jpg")]);
        assert_eq!(scan_calls.get(), 0);
        retry_for_report(false, &scan, &thumbnail).unwrap()(PathBuf::from("/photos/failed.jpg"));
        assert_eq!(scan_calls.get(), 1);
    }

    #[test]
    fn csv_export_streams_all_rows_and_applies_filters_with_utf8_escaping() {
        let root = std::env::temp_dir().join(format!(
            "pic-report-csv-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let library = root.join("library.db");
        let db = crate::db::open(&library).unwrap();
        db.execute("INSERT INTO operation_reports(id,kind,name,started_at,finished_at) VALUES(1,'import','Import',100,101)", []).unwrap();
        for index in 0..125 {
            db.execute("INSERT INTO operation_report_files(report_id,path,outcome,reason) VALUES(1,?1,'imported','')",
                [format!("/photos/photo-{index:03}.jpg")]).unwrap();
        }
        let special = "/photos/café,\"bad\".jpg";
        db.execute("INSERT INTO operation_report_files(report_id,path,outcome,reason) VALUES(1,?1,'failed',?2)",
            rusqlite::params![special, "line 1\n\"reason\", line 2"]).unwrap();
        let all = root.join("all.csv");
        assert_eq!(
            write_report_csv(
                &library,
                ActivityId(1),
                &all,
                &ReportSelection {
                    status: None,
                    search: String::new()
                }
            )
            .unwrap(),
            126
        );
        let text = std::fs::read_to_string(&all).unwrap();
        assert!(text.starts_with("\"filename\",\"full_path\",\"status\""));
        assert!(text.contains("café,\"\"bad\"\".jpg"));
        assert!(text.contains("line 1\n\"\"reason\"\", line 2"));
        assert_eq!(text.matches("\r\n").count(), 127);
        let filtered = root.join("filtered.csv");
        assert_eq!(
            write_report_csv(
                &library,
                ActivityId(1),
                &filtered,
                &ReportSelection {
                    status: Some(FileOutcome::Failed),
                    search: "café".into()
                }
            )
            .unwrap(),
            1
        );
        let filtered_text = std::fs::read_to_string(&filtered).unwrap();
        assert!(filtered_text.contains("café"));
        assert!(!filtered_text.contains("photo-000.jpg"));
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn report_window_loads_persisted_files() {
        gtk::init().unwrap();
        let path =
            std::env::temp_dir().join(format!("pic-report-window-{}.db", std::process::id()));
        let db = crate::db::open(&path).unwrap();
        db.execute("INSERT INTO operation_reports(id,kind,name,started_at,finished_at,summary,completed,failed) VALUES(1,'import','Import',100,101,'done',1,1)", []).unwrap();
        db.execute("INSERT INTO operation_report_files(report_id,path,outcome,reason) VALUES(1,'/photos/a.jpg','imported','')", []).unwrap();
        db.execute("INSERT INTO operation_report_files(report_id,path,outcome,reason) VALUES(1,'/photos/b.jpg','failed','bad data')", []).unwrap();
        let anchor = gtk::Window::new();
        anchor.present();
        let window = present(&anchor, path.clone(), ActivityId(1), None, None, None);
        let mut widgets = vec![window.clone().upcast::<gtk::Widget>()];
        let mut export_after_copy = false;
        while let Some(widget) = widgets.pop() {
            if let Ok(button) = widget.clone().downcast::<gtk::Button>() {
                if button.label().as_deref() == Some("Copy report") {
                    export_after_copy = button
                        .next_sibling()
                        .and_then(|next| next.downcast::<gtk::Button>().ok())
                        .is_some_and(|next| next.label().as_deref() == Some("Export"));
                }
            }
            let mut child = widget.first_child();
            while let Some(next) = child {
                child = next.next_sibling();
                widgets.push(next);
            }
        }
        assert!(export_after_copy, "Export follows Copy report");
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < until {
            while glib::MainContext::default().pending() {
                glib::MainContext::default().iteration(false);
            }
            let mut widgets = vec![window.clone().upcast::<gtk::Widget>()];
            let mut labels = Vec::new();
            while let Some(widget) = widgets.pop() {
                if let Ok(label) = widget.clone().downcast::<gtk::Label>() {
                    labels.push(label.text().to_string());
                }
                let mut child = widget.first_child();
                while let Some(next) = child {
                    child = next.next_sibling();
                    widgets.push(next);
                }
            }
            if labels.iter().any(|text| text.contains("bad data")) {
                assert!(labels.iter().any(|text| text.contains("a.jpg")));
                let mut widgets = vec![window.clone().upcast::<gtk::Widget>()];
                while let Some(widget) = widgets.pop() {
                    if let Ok(status) = widget.clone().downcast::<gtk::DropDown>() {
                        status.set_selected(6);
                    }
                    if let Ok(search) = widget.clone().downcast::<gtk::SearchEntry>() {
                        search.set_text("b.jpg");
                    }
                    let mut child = widget.first_child();
                    while let Some(next) = child {
                        child = next.next_sibling();
                        widgets.push(next);
                    }
                }
                let until = std::time::Instant::now() + Duration::from_secs(2);
                let mut filtered_ok = false;
                while std::time::Instant::now() < until {
                    while glib::MainContext::default().pending() {
                        glib::MainContext::default().iteration(false);
                    }
                    let mut widgets = vec![window.clone().upcast::<gtk::Widget>()];
                    let mut filtered = Vec::new();
                    while let Some(widget) = widgets.pop() {
                        if let Ok(label) = widget.clone().downcast::<gtk::Label>() {
                            filtered.push(label.text().to_string());
                        }
                        let mut child = widget.first_child();
                        while let Some(next) = child {
                            child = next.next_sibling();
                            widgets.push(next);
                        }
                    }
                    if filtered.iter().any(|text| text.contains("bad data"))
                        && !filtered.iter().any(|text| text.contains("a.jpg"))
                    {
                        filtered_ok = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(
                    filtered_ok,
                    "status and search filters should hide the imported file"
                );
                window.close();
                anchor.close();
                drop(db);
                let _ = std::fs::remove_file(path);
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("report rows were not displayed");
    }
}
