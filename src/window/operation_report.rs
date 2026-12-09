//! On-demand, paged view of a library's persisted operation outcomes.
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk4 as gtk;
use rusqlite::OptionalExtension;

use super::activity::ActivityId;

const PAGE_SIZE: i64 = 100;
type PathAction = Rc<dyn Fn(PathBuf)>;

struct ReportRow {
    path: PathBuf,
    outcome: String,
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
    library: PathBuf,
    id: ActivityId,
    offset: Cell<i64>,
    generation: Cell<u64>,
    search_serial: Cell<u64>,
    missing_retries: Cell<u8>,
    locate: Option<PathAction>,
    retry: Option<PathAction>,
    retry_supported: Cell<bool>,
    locate_supported: Cell<bool>,
}

pub(super) fn present(
    anchor: &impl IsA<gtk::Widget>,
    library: PathBuf,
    id: ActivityId,
    locate: Option<PathAction>,
    retry: Option<PathAction>,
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
    let status = gtk::DropDown::from_strings(&[
        "All results",
        "Imported",
        "Updated",
        "Skipped",
        "Created",
        "Exported",
        "Failed",
    ]);
    controls.append(&status);
    let copy = gtk::Button::with_label("Copy report");
    controls.append(&copy);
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
        library,
        id,
        offset: Cell::new(0),
        generation: Cell::new(0),
        search_serial: Cell::new(0),
        missing_retries: Cell::new(0),
        locate,
        retry,
        retry_supported: Cell::new(false),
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
    view.window.present();
    view.load(true);
    view.window.clone()
}

impl View {
    fn filter(&self) -> &'static str {
        match self.status.selected() {
            1 => "imported",
            2 => "updated",
            3 => "skipped",
            4 => "created",
            5 => "exported",
            6 => "failed",
            _ => "",
        }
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
        let filter = self.filter().to_owned();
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
                let mut statement = db.prepare("SELECT path,outcome,reason FROM operation_report_files
                    WHERE report_id=?1 AND (?2='' OR outcome=?2)
                      AND (?3='' OR instr(lower(path),lower(?3))>0 OR instr(lower(reason),lower(?3))>0)
                    ORDER BY path LIMIT ?4 OFFSET ?5")?;
                let rows = statement
                    .query_map(
                        rusqlite::params![id.0 as i64, filter, search, PAGE_SIZE + 1, offset],
                        |row| {
                            Ok(ReportRow {
                                path: PathBuf::from(row.get::<_, String>(0)?),
                                outcome: row.get(1)?,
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
                    view.locate_supported.set(page.kind != "export");
                    view.summary.set_text(&format!(
                        "{} · {}  |  {}  |  {} completed · {} skipped · {} failed",
                        page.name,
                        report_time(page.started_at),
                        page.finished_at
                            .map(report_time)
                            .unwrap_or_else(|| "In progress".into()),
                        page.completed,
                        page.skipped,
                        page.failed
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
        let title = gtk::Label::new(Some(&format!("{} · {}", name, row.outcome)));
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
        if row.outcome == "failed" && self.retry_supported.get() {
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
                let mut stmt = db.prepare("SELECT path,outcome,reason FROM operation_report_files WHERE report_id=?1 ORDER BY path")?;
                let rows = stmt.query_map([id.0 as i64], |row| {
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

#[cfg(test)]
mod tests {
    use super::*;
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
        let window = present(&anchor, path.clone(), ActivityId(1), None, None);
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
