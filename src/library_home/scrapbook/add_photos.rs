//! Native multi-photo picker for an inline Scrapbook Library album.
//! Searches the entire indexed library, paginates thumbnails and preserves
//! checked selections across search/pages. No importing, copying or moving.
use crate::{db, thumbnail, thumbnail_display};
use gtk4 as gtk;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

const PAGE_SIZE: usize = 72;

/// One page of the search, with its thumbnails decoded.
struct Page {
    /// How many photos match.
    total: usize,
    index: usize,
    photos: Vec<(db::Photo, Option<Thumbnail>)>,
}

struct Thumbnail {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

impl Page {
    fn count(&self) -> usize {
        self.total.div_ceil(PAGE_SIZE).max(1)
    }

    /// Reads the library and decodes: for a worker.
    fn load(
        database: &Path,
        search: &str,
        in_album: &HashSet<i64>,
        index: usize,
    ) -> anyhow::Result<Self> {
        let connection = db::open_existing(database)?;
        let search = Some(search.trim()).filter(|search| !search.is_empty());
        let mut matches = db::photos_limited(&connection, None, false, search, -1)?;
        matches.retain(|photo| !in_album.contains(&photo.id));
        let mut page = Self {
            total: matches.len(),
            index: 0,
            photos: Vec::new(),
        };
        page.index = index.min(page.count() - 1);
        page.photos = matches
            .into_iter()
            .skip(page.index * PAGE_SIZE)
            .take(PAGE_SIZE)
            .map(|photo| {
                let thumbnail = Thumbnail::load(&photo);
                (photo, thumbnail)
            })
            .collect();
        Ok(page)
    }
}

impl Thumbnail {
    fn load(photo: &db::Photo) -> Option<Self> {
        let cache_path = thumbnail::cache_path(&photo.path, photo.mtime, photo.size_bytes).ok()?;
        let request = thumbnail_display::request_for(
            cache_path.to_string_lossy().into_owned(),
            photo.path.clone(),
            photo.mtime.unwrap_or_default(),
            photo.size_bytes.unwrap_or_default(),
            photo.rotation,
            photo.edit_recipe.clone(),
            photo.width.unwrap_or_default(),
            photo.height.unwrap_or_default(),
            false,
        );
        match thumbnail_display::load_edited_display_thumbnail(
            &request,
            thumbnail::DevelopMiss::Queue,
        ) {
            thumbnail_display::DisplayOutcome::Loaded {
                width,
                height,
                pixels,
                ..
            } => Some(Self {
                width,
                height,
                pixels,
            }),
            _ => None,
        }
    }

    fn texture(self) -> gtk::gdk::MemoryTexture {
        gtk::gdk::MemoryTexture::new(
            self.width,
            self.height,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_owned(self.pixels),
            self.width as usize * 4,
        )
    }
}

/// Owned by the dialog's Add handler; every widget handler holds it weakly,
/// so closing the dialog frees it and its thumbnails.
struct Picker {
    database: PathBuf,
    in_album: Arc<HashSet<i64>>,
    selected: RefCell<HashSet<i64>>,
    search: RefCell<String>,
    page: Cell<usize>,
    generation: Cell<u64>,
    results: gtk::FlowBox,
    count: gtk::Label,
    page_info: gtk::Label,
    previous: gtk::Button,
    next: gtk::Button,
    dialog: glib::WeakRef<adw::AlertDialog>,
}

impl Picker {
    fn update_count(&self) {
        let count = self.selected.borrow().len();
        self.count.set_label(&format!("{count} selected"));
        if let Some(dialog) = self.dialog.upgrade() {
            dialog.set_response_enabled("add", count > 0);
        }
    }

    /// Load the current page in the background; what is shown stays until then.
    fn refresh(self: &Rc<Self>) {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        let database = self.database.clone();
        let search = self.search.borrow().clone();
        let in_album = self.in_album.clone();
        let index = self.page.get();
        let picker = Rc::downgrade(self);
        crate::background_job::run(
            move || Page::load(&database, &search, &in_album, index),
            move |page| {
                let Some(picker) = picker.upgrade() else {
                    return;
                };
                if picker.generation.get() == generation {
                    picker.show(page);
                }
            },
        );
    }

    fn show(self: &Rc<Self>, page: Result<Page, String>) {
        while let Some(child) = self.results.first_child() {
            self.results.remove(&child);
        }
        let page = match page {
            Ok(page) => page,
            Err(error) => {
                self.page_info
                    .set_label(&format!("Could not search photos: {error}"));
                return;
            }
        };
        let page_count = page.count();
        self.page.set(page.index);
        self.previous.set_sensitive(page.index > 0);
        self.next.set_sensitive(page.index + 1 < page_count);
        self.page_info.set_label(&format!(
            "{} available photos  •  Page {} of {}",
            page.total,
            page.index + 1,
            page_count,
        ));
        for (photo, thumbnail) in page.photos {
            let button = gtk::ToggleButton::new();
            button.add_css_class("scrapbook-photo-picker-tile");
            button.set_size_request(124, 124);
            button.set_active(self.selected.borrow().contains(&photo.id));
            button.set_tooltip_text(Some(&photo.path));
            let tile = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let preview = gtk::Picture::new();
            preview.set_content_fit(gtk::ContentFit::Cover);
            preview.set_can_shrink(true);
            preview.set_size_request(116, 82);
            preview.add_css_class("scrapbook-picker-thumb");
            if let Some(thumbnail) = thumbnail {
                preview.set_paintable(Some(&thumbnail.texture()));
            }
            tile.append(&preview);
            let name = gtk::Label::new(Some(&crate::source::filename(&photo.path)));
            name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            name.set_max_width_chars(17);
            name.add_css_class("scrapbook-picker-name");
            tile.append(&name);
            button.set_child(Some(&tile));
            let photo_id = photo.id;
            let picker = Rc::downgrade(self);
            button.connect_toggled(move |button| {
                let Some(state) = picker.upgrade() else {
                    return;
                };
                if button.is_active() {
                    state.selected.borrow_mut().insert(photo_id);
                } else {
                    state.selected.borrow_mut().remove(&photo_id);
                }
                state.update_count();
            });
            self.results.insert(&button, -1);
        }
        if page.total == 0 {
            let empty = gtk::Label::new(Some("No matching photos outside this album."));
            empty.add_css_class("dim-label");
            empty.set_margin_top(28);
            empty.set_margin_bottom(28);
            self.results.insert(&empty, -1);
        }
        self.update_count();
    }
}

pub(super) fn open(
    anchor: &gtk::Widget,
    database: PathBuf,
    album_id: i64,
    after_add: Rc<dyn Fn(i64)>,
) {
    let Some(parent) = anchor
        .root()
        .and_then(|root| root.downcast::<gtk::Window>().ok())
    else {
        return;
    };
    let connection = match db::open_existing(&database) {
        Ok(connection) => connection,
        Err(error) => {
            eprintln!("PIC Scrapbook: cannot open photo picker: {error:#}");
            return;
        }
    };
    let in_album: HashSet<i64> = match db::photos_in_album(&connection, album_id, None) {
        Ok(photos) => photos.into_iter().map(|photo| photo.id).collect(),
        Err(error) => {
            eprintln!("PIC Scrapbook: cannot load album: {error:#}");
            return;
        }
    };
    let dialog = adw::AlertDialog::new(
        Some("Add Photos to Album"),
        Some("Select photos from PIC's library. Originals are never moved or copied."),
    );
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("add", "Add selected photos");
    dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("add", false);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 9);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.set_margin_top(10);
    body.set_margin_bottom(10);

    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search all library filenames…"));
    body.append(&search);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let count = gtk::Label::new(Some("0 selected"));
    count.add_css_class("scrapbook-picker-count");
    count.set_hexpand(true);
    count.set_xalign(0.0);
    let page_info = gtk::Label::new(None);
    page_info.add_css_class("dim-label");
    header.append(&count);
    header.append(&page_info);
    body.append(&header);
    let results = gtk::FlowBox::new();
    results.add_css_class("scrapbook-picker-grid");
    results.set_selection_mode(gtk::SelectionMode::None);
    results.set_min_children_per_line(3);
    results.set_max_children_per_line(4);
    results.set_row_spacing(8);
    results.set_column_spacing(8);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_size_request(520, 330);
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_child(Some(&results));
    body.append(&scroller);

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    footer.set_halign(gtk::Align::Center);
    let previous = gtk::Button::with_label("← Previous");
    let next = gtk::Button::with_label("Next →");
    footer.append(&previous);
    footer.append(&next);
    body.append(&footer);
    let picker = Rc::new(Picker {
        database: database.clone(),
        in_album: Arc::new(in_album),
        selected: RefCell::default(),
        search: RefCell::default(),
        page: Cell::new(0),
        generation: Cell::new(0),
        results,
        count,
        page_info,
        previous: previous.clone(),
        next: next.clone(),
        dialog: dialog.downgrade(),
    });
    {
        let picker = Rc::downgrade(&picker);
        search.connect_search_changed(move |entry| {
            let Some(this) = picker.upgrade() else {
                return;
            };
            this.search.replace(entry.text().to_string());
            this.page.set(0);
            let generation = this.generation.get().wrapping_add(1);
            this.generation.set(generation);
            let picker = picker.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(160), move || {
                if let Some(picker) = picker.upgrade() {
                    if picker.generation.get() == generation {
                        picker.refresh();
                    }
                }
            });
        });
    }
    for (button, step) in [(previous, -1), (next, 1)] {
        let picker = Rc::downgrade(&picker);
        button.connect_clicked(move |_| {
            if let Some(picker) = picker.upgrade() {
                picker
                    .page
                    .set(picker.page.get().saturating_add_signed(step));
                picker.refresh();
            }
        });
    }
    picker.page_info.set_label("Loading photos…");
    picker.previous.set_sensitive(false);
    picker.next.set_sensitive(false);
    picker.refresh();
    dialog.set_extra_child(Some(&body));
    dialog.connect_response(Some("add"), move |_, _| {
        let ids: Vec<i64> = picker.selected.borrow().iter().copied().collect();
        if ids.is_empty() {
            return;
        }
        match db::open_existing(&database)
            .and_then(|connection| db::add_photos_to_album(&connection, album_id, &ids))
        {
            Ok(_) => after_add(album_id),
            Err(error) => eprintln!("PIC Scrapbook: could not add photos: {error:#}"),
        }
    });
    dialog.present(Some(&parent));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The picker shows the photos outside the album, and closing it frees it
    /// with its thumbnails.
    #[test]
    #[ignore = "requires a GTK display"]
    fn the_picker_lists_other_photos_and_is_freed_when_closed() {
        adw::init().unwrap();
        let folder = std::env::temp_dir().join(format!("pic-picker-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let database = folder.join("library.db");
        let connection = db::open(&database).unwrap();
        let album = db::create_album(&connection, "Trip").unwrap();
        connection
            .execute_batch(
                "INSERT INTO photos(id,path) VALUES (1,'/p/a.jpg'),(2,'/p/b.jpg'),(3,'/p/c.jpg')",
            )
            .unwrap();
        db::add_photos_to_album(&connection, album.id, &[1]).unwrap();
        let anchor = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let window = adw::Window::builder()
            .default_width(900)
            .default_height(800)
            .content(&anchor)
            .build();
        window.present();
        let wait = |done: &dyn Fn() -> bool| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !done() && std::time::Instant::now() < until {
                glib::MainContext::default().iteration(false);
            }
            done()
        };
        fn tiles(widget: &gtk::Widget) -> usize {
            let mut count = usize::from(widget.has_css_class("scrapbook-photo-picker-tile"));
            let mut child = widget.first_child();
            while let Some(widget) = child {
                count += tiles(&widget);
                child = widget.next_sibling();
            }
            count
        }
        open(anchor.upcast_ref(), database, album.id, Rc::new(|_| {}));
        assert!(wait(&|| window
            .visible_dialog()
            .is_some_and(|dialog| tiles(dialog.upcast_ref()) == 2)));
        let dialog = window.visible_dialog().unwrap().downgrade();
        dialog.upgrade().unwrap().force_close();
        assert!(
            wait(&|| dialog.upgrade().is_none()),
            "the closed picker is kept in memory"
        );
        drop(connection);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
