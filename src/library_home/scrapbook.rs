//! Native, data-backed scrapbook Library dashboard.
//! Kept separate from the normal Library layout so switching back to any
//! existing theme restores the original home without changing preferences.
use super::{Navigate, OpenPhoto, PhotoCommand, PreviewImage, Snapshot};
use crate::{db, photo_object::PhotoObject, sidebar::SidebarFilter};
use gtk4 as gtk;
use libadwaita::prelude::*;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

mod add_photos;

#[derive(Clone)]
pub(super) struct ScrapbookDashboard {
    pub root: gtk::Box,
    albums: gtk::Box,
    photos: gtk::Box,
    active_album: Rc<Cell<Option<i64>>>,
    album_loading: Rc<Cell<bool>>,
    request_album: Rc<dyn Fn(i64)>,
    title: gtk::Label,
    count: gtk::Label,
    cover: gtk::Picture,
    actions: gtk::Box,
    selected_cover: gtk::Picture,
    selected_name: gtk::Label,
    selected_metadata: gtk::Label,
    selected_tags: gtk::FlowBox,
    notes: gtk::TextBuffer,
    selected_id: Rc<Cell<Option<i64>>>,
    note_status: gtk::Label,
    inspector_actions: gtk::Box,
    database: PathBuf,
    edit_photo: PhotoCommand,
    export_photo: PhotoCommand,
}

fn scrapbook_asset(name: &str) -> PathBuf {
    crate::css::resolve_runtime_dir(std::path::Path::new("themes"))
        .join("scrapbook/assets")
        .join(name)
}

fn illustration(name: &str, class: &str, width: i32, height: i32) -> gtk::Picture {
    let image = gtk::Picture::for_filename(scrapbook_asset(name));
    image.add_css_class(class);
    image.set_content_fit(gtk::ContentFit::Contain);
    image.set_can_shrink(true);
    image.set_size_request(width, height);
    image.set_can_target(false);
    image
}

fn deco(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class(class);
    label.set_can_target(false);
    label
}

fn add_sheet(label: &str, class: &str) -> gtk::Label {
    let tag = gtk::Label::new(Some(label));
    tag.add_css_class(class);
    tag.set_halign(gtk::Align::Start);
    tag.set_valign(gtk::Align::Center);
    tag
}

fn section_button(label: &str, destination: SidebarFilter, navigate: &Navigate) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.add_css_class("scrapbook-section-action");
    let navigate = navigate.clone();
    button.connect_clicked(move |_| navigate(destination));
    button
}

fn photo_texture(image: &Arc<PreviewImage>) -> gtk::gdk::MemoryTexture {
    gtk::gdk::MemoryTexture::new(
        image.width,
        image.height,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(image.pixels.clone()),
        image.width as usize * 4,
    )
}

/// Map normal mouse-wheel motion to the horizontal scrollbar while the pointer
/// is over an album/photo shelf. Trackpads keep horizontal gestures as-is.
fn install_horizontal_wheel(scroller: &gtk::ScrolledWindow) {
    let scroll = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE,
    );
    // Capture before GtkScrolledWindow's own vertical wheel handler so
    // a mouse wheel pans this shelf instead of scrolling the Library page.
    scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
    let adjustment = scroller.hadjustment();
    scroll.connect_scroll(move |_, dx, dy| {
        let delta = if dx.abs() > 0.01 { dx } else { dy };
        if delta.abs() <= 0.01 {
            return glib::Propagation::Proceed;
        }
        let min = adjustment.lower();
        let max = (adjustment.upper() - adjustment.page_size()).max(min);
        if max <= min {
            return glib::Propagation::Proceed;
        }
        let next = (adjustment.value() + delta * 68.0).clamp(min, max);
        if (next - adjustment.value()).abs() > 0.01 {
            adjustment.set_value(next);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    scroller.add_controller(scroll);
}

fn set_photo(picture: &gtk::Picture, image: Option<&Arc<PreviewImage>>) {
    picture.set_paintable(
        image
            .map(|img| photo_texture(img).upcast::<gtk::gdk::Paintable>())
            .as_ref(),
    );
}

impl ScrapbookDashboard {
    pub(super) fn new(
        navigate: &Navigate,
        database: PathBuf,
        request_album: Rc<dyn Fn(i64)>,
        edit_photo: PhotoCommand,
        export_photo: PhotoCommand,
    ) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("scrapbook-only");
        root.add_css_class("scrapbook-dashboard");
        root.set_visible(false);
        root.set_hexpand(true);
        let canvas = gtk::Box::new(gtk::Orientation::Vertical, 18);
        canvas.add_css_class("scrapbook-dashboard-canvas");
        canvas.set_hexpand(true);
        canvas.set_margin_start(22);
        canvas.set_margin_end(22);
        canvas.set_margin_top(18);
        canvas.set_margin_bottom(30);

        let hero = gtk::Box::new(gtk::Orientation::Horizontal, 20);
        hero.add_css_class("scrapbook-masthead");
        hero.set_height_request(184);
        hero.set_hexpand(true);
        hero.set_valign(gtk::Align::Center);
        let identity = gtk::Box::new(gtk::Orientation::Vertical, 2);
        identity.add_css_class("scrapbook-masthead-identity");
        identity.set_hexpand(true);
        identity.set_valign(gtk::Align::Center);
        let heading = deco("Library", "scrapbook-masthead-title");
        heading.set_halign(gtk::Align::Start);
        let heading_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        heading_row.append(&heading);
        let rays = illustration("doodle-rays.svg", "scrapbook-hero-rays", 53, 51);
        rays.set_valign(gtk::Align::Start);
        heading_row.append(&rays);
        identity.append(&heading_row);
        identity.append(&add_sheet(
            "Your creative photo workspace",
            "scrapbook-masthead-subtitle",
        ));
        hero.append(&identity);

        let note = gtk::Box::new(gtk::Orientation::Vertical, 3);
        note.add_css_class("scrapbook-checklist");
        note.set_valign(gtk::Align::Center);
        let note_pin = illustration("pin.svg", "scrapbook-checklist-pin", 30, 29);
        note_pin.set_halign(gtk::Align::Center);
        note.append(&note_pin);
        for text in [
            "☑  Organise projects",
            "☑  Tag and annotate",
            "☐  Curate and share  ♡",
        ] {
            note.append(&add_sheet(text, "scrapbook-checklist-line"));
        }
        hero.append(&note);

        let polaroid = gtk::Overlay::new();
        polaroid.add_css_class("scrapbook-masthead-photo");
        polaroid.set_valign(gtk::Align::Center);
        polaroid.set_halign(gtk::Align::End);
        polaroid.set_size_request(166, 132);
        let cover = gtk::Picture::new();
        cover.set_content_fit(gtk::ContentFit::Cover);
        cover.set_can_shrink(true);
        // GtkFixed does not propagate expand to its children. The actual
        // album thumbnail must request the same viewport size or the hero
        // displays only the camera sticker on blank paper.
        cover.set_size_request(166, 132);
        cover.set_hexpand(false);
        cover.set_vexpand(false);
        // Fixed-size clipping avoids portrait album covers increasing the
        // hero height when the user switches albums.
        let photo_stage = gtk::Fixed::new();
        photo_stage.set_size_request(166, 132);
        photo_stage.set_overflow(gtk::Overflow::Hidden);
        photo_stage.put(&cover, 0.0, 0.0);
        polaroid.set_child(Some(&photo_stage));
        let paper_clip = deco("✦", "scrapbook-hero-sparkle");
        paper_clip.set_halign(gtk::Align::End);
        paper_clip.set_valign(gtk::Align::Start);
        polaroid.add_overlay(&paper_clip);
        let camera_sticker = illustration("camera-sticker.svg", "scrapbook-hero-camera", 80, 61);
        camera_sticker.set_halign(gtk::Align::End);
        camera_sticker.set_valign(gtk::Align::End);
        camera_sticker.set_margin_end(0);
        polaroid.add_overlay(&camera_sticker);
        hero.append(&polaroid);
        canvas.append(&hero);

        let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        title_row.set_valign(gtk::Align::Center);
        title_row.append(&add_sheet("Albums", "scrapbook-sheet-heading"));
        title_row.append(&section_button(
            "View all albums",
            SidebarFilter::Albums,
            navigate,
        ));
        canvas.append(&title_row);

        // Physical album cards always form one horizontal scrapbook shelf.
        // FlowBox wrapped the 4th card to a second line on 1366-1550 px,
        // pushing the photo gallery off-screen. A horizontal scrolling shelf
        // preserves the reference composition while still working at 1366 px.
        let albums = gtk::Box::new(gtk::Orientation::Horizontal, 15);
        albums.add_css_class("scrapbook-albums-row");
        albums.set_halign(gtk::Align::Start);
        albums.set_valign(gtk::Align::Start);
        let album_scroller = gtk::ScrolledWindow::new();
        album_scroller.add_css_class("scrapbook-album-scroller");
        album_scroller.set_policy(gtk::PolicyType::Always, gtk::PolicyType::Never);
        album_scroller.set_overlay_scrolling(false);
        album_scroller.set_propagate_natural_height(true);
        album_scroller.set_propagate_natural_width(false);
        album_scroller.set_hexpand(true);
        album_scroller.set_child(Some(&albums));
        install_horizontal_wheel(&album_scroller);
        canvas.append(&album_scroller);

        let gallery = gtk::Box::new(gtk::Orientation::Vertical, 14);
        gallery.add_css_class("scrapbook-gallery-sheet");
        let gallery_head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        gallery_head.add_css_class("scrapbook-gallery-header");
        gallery_head.set_valign(gtk::Align::Center);
        let folder = gtk::Image::from_icon_name("folder-pictures-symbolic");
        folder.add_css_class("scrapbook-gallery-folder");
        folder.set_pixel_size(22);
        gallery_head.append(&folder);
        let title = gtk::Label::new(Some("Recently Added"));
        title.add_css_class("scrapbook-gallery-title");
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        gallery_head.append(&title);
        let count = gtk::Label::new(Some("0 photos"));
        count.add_css_class("scrapbook-gallery-count");
        gallery_head.append(&count);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        actions.set_halign(gtk::Align::End);
        actions.add_css_class("scrapbook-gallery-actions");
        gallery_head.append(&actions);
        gallery.append(&gallery_head);

        let photos = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        photos.add_css_class("scrapbook-photo-grid");
        photos.set_halign(gtk::Align::Start);
        photos.set_valign(gtk::Align::Start);
        let photos_scroller = gtk::ScrolledWindow::new();
        photos_scroller.add_css_class("scrapbook-photo-scroller");
        photos_scroller.set_policy(gtk::PolicyType::Always, gtk::PolicyType::Never);
        photos_scroller.set_overlay_scrolling(false);
        photos_scroller.set_propagate_natural_width(false);
        photos_scroller.set_propagate_natural_height(true);
        photos_scroller.set_hexpand(true);
        photos_scroller.set_child(Some(&photos));
        install_horizontal_wheel(&photos_scroller);
        gallery.append(&photos_scroller);
        canvas.append(&gallery);
        // A native GTK paned divider allows dragging and keyboard resizing.
        // Its initial position is intentionally unconstrained by the minimum
        // photo strip width, matching the adjustable left sidebar behaviour.
        let split = gtk::Paned::new(gtk::Orientation::Horizontal);
        split.add_css_class("scrapbook-library-paned");
        split.set_hexpand(true);
        split.set_vexpand(true);
        split.set_wide_handle(true);
        split.set_shrink_start_child(false);
        split.set_shrink_end_child(false);
        // Absorb desktop-width changes in the photo canvas while keeping
        // the inspector's chosen width stable after the user drags.
        split.set_resize_start_child(true);
        split.set_resize_end_child(false);
        split.set_start_child(Some(&canvas));

        // The right-hand inspector is part of the Library scrapbook, so the
        // reference's paper/Polaroid/notes column exists even on Library Home.
        let inspector = gtk::Box::new(gtk::Orientation::Vertical, 12);
        inspector.add_css_class("scrapbook-home-inspector");
        inspector.set_size_request(220, -1);
        inspector.set_valign(gtk::Align::Start);
        // The inspector has independent scrolling: changing photos updates
        // labels but does not jump back to the top, even when Notes is below
        // the visible fold.
        let inspector_scroll = gtk::ScrolledWindow::new();
        inspector_scroll.add_css_class("scrapbook-inspector-scroller");
        inspector_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        inspector_scroll.set_propagate_natural_height(false);
        inspector_scroll.set_vexpand(true);
        let selected_header = add_sheet("Selected Photo", "scrapbook-home-inspector-title");
        inspector.append(&selected_header);
        let selected_cover = gtk::Picture::new();
        selected_cover.add_css_class("scrapbook-home-inspector-cover");
        selected_cover.set_content_fit(gtk::ContentFit::Cover);
        selected_cover.set_can_shrink(true);
        selected_cover.set_size_request(190, 132);
        inspector.append(&selected_cover);
        let selected_name = gtk::Label::new(Some("Select a photo"));
        selected_name.add_css_class("scrapbook-home-inspector-name");
        selected_name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        selected_name.set_max_width_chars(25);
        selected_name.set_xalign(0.0);
        inspector.append(&selected_name);
        let selected_metadata = gtk::Label::new(Some("Your photo details appear here"));
        selected_metadata.add_css_class("scrapbook-home-inspector-metadata");
        selected_metadata.set_xalign(0.0);
        selected_metadata.set_wrap(true);
        inspector.append(&selected_metadata);

        inspector.append(&add_sheet("Tags", "scrapbook-home-paper-label"));
        let selected_tags = gtk::FlowBox::new();
        selected_tags.add_css_class("scrapbook-home-tags");
        selected_tags.set_selection_mode(gtk::SelectionMode::None);
        selected_tags.set_min_children_per_line(1);
        selected_tags.set_max_children_per_line(3);
        selected_tags.set_column_spacing(4);
        selected_tags.set_row_spacing(4);
        inspector.append(&selected_tags);

        inspector.append(&add_sheet("Notes", "scrapbook-home-paper-label"));
        let note_frame = gtk::Box::new(gtk::Orientation::Vertical, 5);
        note_frame.add_css_class("scrapbook-home-note");
        let note_editor = gtk::TextView::new();
        note_editor.set_wrap_mode(gtk::WrapMode::WordChar);
        note_editor.set_size_request(184, 70);
        note_editor.add_css_class("scrapbook-home-note-editor");
        let notes = note_editor.buffer();
        note_frame.append(&note_editor);
        let note_status = gtk::Label::new(None);
        note_status.add_css_class("scrapbook-note-status");
        note_status.set_halign(gtk::Align::Start);
        note_frame.append(&note_status);
        let save = gtk::Button::with_label("Save note");
        save.add_css_class("scrapbook-home-note-save");
        save.set_halign(gtk::Align::End);
        note_frame.append(&save);
        inspector.append(&note_frame);

        inspector.append(&add_sheet("Actions", "scrapbook-home-paper-label"));
        let inspector_actions = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        inspector_actions.add_css_class("scrapbook-home-actions");
        inspector.append(&inspector_actions);
        inspector_scroll.set_child(Some(&inspector));
        split.set_end_child(Some(&inspector_scroll));
        // Persist the inspector's width, not the paned position: the latter
        // is the left photo canvas width, so restoring it made the inspector
        // absorb all remaining space on typical window sizes.
        const INSPECTOR_WIDTH_KEY: &str = "scrapbook-library-inspector-width";
        let saved_width = db::open_existing(&database)
            .ok()
            .and_then(|connection| db::setting(&connection, INSPECTOR_WIDTH_KEY).ok().flatten())
            .and_then(|value| value.parse::<i32>().ok());
        if let Some(width) = saved_width {
            let split_for_map = split.clone();
            let restored = Rc::new(Cell::new(false));
            let restored_for_map = restored.clone();
            split.connect_map(move |_| {
                if restored_for_map.replace(true) {
                    return;
                }
                let split_for_idle = split_for_map.clone();
                glib::idle_add_local_once(move || {
                    let available = split_for_idle.width();
                    if available > 0 {
                        let inspector_width = width.clamp(180, 420);
                        split_for_idle.set_position((available - inspector_width).max(0));
                    }
                });
            });
        }
        // With no saved width GTK allocates the natural ~220px inspector
        // width. Store the inspector width after dragging stops, rather than
        // the left canvas position or every intermediate divider position.
        let split_change_generation = Rc::new(Cell::new(0_u64));
        {
            let db_path = database.clone();
            let generation = split_change_generation.clone();
            split.connect_position_notify(move |split| {
                let seq = generation.get().wrapping_add(1);
                generation.set(seq);
                let available = split.width();
                let current = available - split.position();
                let db_path = db_path.clone();
                let generation = generation.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                    if generation.get() != seq || !(180..=420).contains(&current) {
                        return;
                    }
                    if let Ok(connection) = db::open_existing(&db_path) {
                        let _ =
                            db::set_setting(&connection, INSPECTOR_WIDTH_KEY, &current.to_string());
                    }
                });
            });
        }
        root.append(&split);

        let dashboard = Self {
            root,
            albums,
            photos,
            title,
            count,
            cover,
            actions,
            active_album: Rc::new(Cell::new(None)),
            album_loading: Rc::new(Cell::new(false)),
            request_album,
            selected_cover,
            selected_name,
            selected_metadata,
            selected_tags,
            notes,
            selected_id: Rc::new(Cell::new(None)),
            note_status,
            inspector_actions,
            database,
            edit_photo,
            export_photo,
        };
        let dashboard_for_save = dashboard.clone();
        save.connect_clicked(move |_| {
            let Some(id) = dashboard_for_save.selected_id.get() else {
                return;
            };
            let (start, end) = dashboard_for_save.notes.bounds();
            let value = dashboard_for_save.notes.text(&start, &end, true);
            let result = db::open_existing(&dashboard_for_save.database)
                .and_then(|connection| db::scrapbook_set_note(&connection, id, value.as_str()));
            match result {
                Ok(()) => dashboard_for_save.note_status.set_label("Saved ✓"),
                Err(error) => dashboard_for_save
                    .note_status
                    .set_label(&format!("{error}")),
            }
        });
        dashboard
    }

    pub(super) fn active_album(&self) -> Option<i64> {
        self.active_album.get()
    }

    pub(super) fn reset_album(&self) {
        self.active_album.set(None);
        self.album_loading.set(false);
        self.selected_id.set(None);
    }

    pub(super) fn album_is_loading(&self) -> bool {
        self.album_loading.get()
    }

    pub(super) fn accepts_snapshot(&self, snapshot: &Snapshot) -> bool {
        self.active_album.get().is_none()
            || self.active_album.get() == snapshot.data.scrapbook_album_id
    }

    pub(super) fn populate(&self, snapshot: &Snapshot, navigate: &Navigate, open: &OpenPhoto) {
        self.active_album.set(snapshot.data.scrapbook_album_id);
        self.album_loading.set(false);
        while let Some(child) = self.albums.first_child() {
            self.albums.remove(&child);
        }
        while let Some(child) = self.photos.first_child() {
            self.photos.remove(&child);
        }
        while let Some(child) = self.actions.first_child() {
            self.actions.remove(&child);
        }
        // The Library album shelf is independent: every available album
        // scrolls horizontally here. Clicking a cover replaces the strip below.
        for (index, (album, photo)) in snapshot.data.scrapbook_albums.iter().enumerate() {
            let item = album_tile(
                &album.name,
                album.photo_count,
                photo
                    .as_ref()
                    .and_then(|item| snapshot.images.get(&item.id)),
                index,
            );
            let id = album.id;
            if Some(id) == self.active_album.get() {
                item.add_css_class("scrapbook-active-album");
            }
            let dashboard = self.clone();
            let name = album.name.clone();
            let count = album.photo_count;
            item.connect_clicked(move |_| {
                if dashboard.active_album.get() == Some(id) {
                    return;
                }
                dashboard.active_album.set(Some(id));
                dashboard.album_loading.set(true);
                dashboard.clear_selected_photo();
                dashboard.title.set_text(&name);
                dashboard.count.set_text(&format!("{count} photos"));
                while let Some(child) = dashboard.photos.first_child() {
                    dashboard.photos.remove(&child);
                }
                dashboard
                    .photos
                    .append(&add_sheet("Loading album photos…", "scrapbook-empty"));
                (dashboard.request_album)(id);
            });
            self.albums.append(&item);
        }

        let add_album = gtk::Button::new();
        add_album.add_css_class("scrapbook-create-album");
        add_album.set_tooltip_text(Some("New album"));
        let add_body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        add_body.set_halign(gtk::Align::Center);
        add_body.set_valign(gtk::Align::Center);
        add_body.append(&deco("+", "scrapbook-create-plus"));
        add_body.append(&deco("Create Album", "scrapbook-create-caption"));
        add_album.set_child(Some(&add_body));
        let dashboard = self.clone();
        add_album.connect_clicked(move |button| {
            let Some(parent) = button
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok())
            else {
                return;
            };
            let dialog = libadwaita::AlertDialog::new(
                Some("Create Album"),
                Some("Your new scrapbook album will appear here, ready for photos."),
            );
            let entry = gtk::Entry::new();
            entry.set_placeholder_text(Some("Album name"));
            entry.set_max_length(120);
            dialog.set_extra_child(Some(&entry));
            dialog.add_response("cancel", "Cancel");
            dialog.add_response("create", "Create Album");
            dialog.set_response_appearance("create", libadwaita::ResponseAppearance::Suggested);
            dialog.set_response_enabled("create", false);
            {
                let dialog = dialog.downgrade();
                entry.connect_changed(move |entry| {
                    if let Some(dialog) = dialog.upgrade() {
                        dialog.set_response_enabled("create", !entry.text().trim().is_empty());
                    }
                });
            }
            let dashboard_for_create = dashboard.clone();
            let parent_for_create = parent.clone();
            dialog.connect_response(Some("create"), move |_, _| {
                let result = db::open_existing(&dashboard_for_create.database)
                    .and_then(|connection| db::create_album(&connection, entry.text().as_str()));
                match result {
                    Ok(album) => {
                        dashboard_for_create.active_album.set(Some(album.id));
                        dashboard_for_create.album_loading.set(true);
                        dashboard_for_create.clear_selected_photo();
                        dashboard_for_create.title.set_text(&album.name);
                        dashboard_for_create.count.set_text("0 photos");
                        (dashboard_for_create.request_album)(album.id);
                    }
                    Err(error) => {
                        let error_dialog = libadwaita::AlertDialog::new(
                            Some("Could not create album"),
                            Some(&error.to_string()),
                        );
                        error_dialog.add_response("ok", "OK");
                        error_dialog.present(Some(&parent_for_create));
                    }
                }
            });
            dialog.present(Some(&parent));
        });
        self.albums.append(&add_album);

        self.title.set_label(&snapshot.data.scrapbook_title);
        self.count
            .set_label(&format!("{} photos", snapshot.data.scrapbook_total));
        let id = snapshot.data.scrapbook_album_id;
        self.actions.append(&section_button(
            "View photos",
            id.map(SidebarFilter::Album).unwrap_or(SidebarFilter::All),
            navigate,
        ));
        let featured_smart = snapshot
            .data
            .scrapbook_albums
            .iter()
            .any(|(album, _)| Some(album.id) == id && album.is_smart());
        if let Some(album_id) = id.filter(|_| !featured_smart) {
            let add = gtk::Button::with_label("+ Add photos");
            add.add_css_class("scrapbook-section-action");
            add.set_tooltip_text(Some(
                "Add photos from library",
            ));
            let dashboard = self.clone();
            add.connect_clicked(move |_| {
                add_photos::open(
                    dashboard.root.upcast_ref(),
                    dashboard.database.clone(),
                    album_id,
                    dashboard.request_album.clone(),
                );
            });
            self.actions.append(&add);
        }

        let feature_photo = snapshot
            .data
            .scrapbook_albums
            .iter()
            .find(|(album, _)| Some(album.id) == id)
            .and_then(|(_, photo)| photo.as_ref())
            .or_else(|| snapshot.data.scrapbook_photos.first());
        set_photo(
            &self.cover,
            feature_photo.and_then(|item| snapshot.images.get(&item.id)),
        );

        let objects: Vec<_> = snapshot
            .data
            .scrapbook_photos
            .iter()
            .map(PhotoObject::from_photo)
            .collect();
        for (index, photo) in snapshot.data.scrapbook_photos.iter().enumerate() {
            let image = snapshot.images.get(&photo.id);
            let tile = photo_tile(
                &crate::source::filename(&photo.path),
                image,
                photo.favorite,
                photo.rating,
                photo.width.unwrap_or_default() < photo.height.unwrap_or_default(),
            );
            tile.set_tooltip_text(Some(&photo.path));
            let photo_grid = self.photos.clone();
            let inspector = self.clone();
            let actual_photo = photo.clone();
            let actual_image = image.cloned();
            // The clicked tile comes in as the argument: a strong copy of
            // the tile in its own handler would keep every replaced tile
            // (and its preview) alive after each refill.
            tile.connect_clicked(move |selected| {
                inspector.select_photo(&actual_photo, actual_image.as_ref());
                let mut child = photo_grid.first_child();
                while let Some(widget) = child {
                    widget.remove_css_class("scrapbook-photo-selected");
                    if let Some(button) = widget.first_child() {
                        button.remove_css_class("scrapbook-photo-selected");
                    }
                    child = widget.next_sibling();
                }
                selected.add_css_class("scrapbook-photo-selected");
            });
            let gesture = gtk::GestureClick::new();
            gesture.set_button(1);
            gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
            let open = open.clone();
            let objects = objects.clone();
            gesture.connect_pressed(move |gesture, presses, _, _| {
                if presses == 2 {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    open(objects.clone(), index, false);
                }
            });
            tile.add_controller(gesture);
            self.photos.append(&tile);
        }
        if snapshot.data.scrapbook_photos.is_empty() {
            self.clear_selected_photo();
            self.photos.append(&add_sheet(
                "This album has no photos yet. Use Add photos to begin.",
                "scrapbook-empty",
            ));
        } else {
            let selected = snapshot
                .data
                .scrapbook_photos
                .iter()
                .find(|photo| Some(photo.id) == self.selected_id.get())
                .unwrap_or(&snapshot.data.scrapbook_photos[0]);
            self.select_photo(selected, snapshot.images.get(&selected.id));
        }
    }

    fn clear_selected_photo(&self) {
        self.selected_id.set(None);
        self.selected_cover
            .set_paintable(None::<&gtk::gdk::Paintable>);
        self.selected_name.set_text("No photo selected");
        self.selected_metadata
            .set_text("Choose a photo from this album");
        self.notes.set_text("");
        self.note_status.set_text("");
        while let Some(child) = self.selected_tags.first_child() {
            self.selected_tags.remove(&child);
        }
        while let Some(child) = self.inspector_actions.first_child() {
            self.inspector_actions.remove(&child);
        }
    }

    fn refresh_tags(&self) {
        while let Some(child) = self.selected_tags.first_child() {
            self.selected_tags.remove(&child);
        }
        let Some(photo_id) = self.selected_id.get() else {
            return;
        };
        let details = db::open_existing(&self.database)
            .and_then(|connection| db::scrapbook_details(&connection, photo_id));
        let (tags, _) = details.unwrap_or_default();
        for tag in tags {
            let chip = gtk::Button::with_label(&format!("{tag} ×"));
            chip.add_css_class("scrapbook-tag-chip");
            chip.set_tooltip_text(Some("Remove tag"));
            let dashboard = self.clone();
            chip.connect_clicked(move |_| {
                let result = db::open_existing(&dashboard.database)
                    .and_then(|connection| db::scrapbook_remove_tag(&connection, photo_id, &tag));
                if let Err(error) = result {
                    eprintln!("PIC scrapbook tag: {error:#}");
                }
                dashboard.refresh_tags();
                let _ = dashboard
                    .root
                    .activate_action(crate::window::REFRESH_SMART_ALBUM_COUNTS_ACTION, None);
            });
            self.selected_tags.insert(&chip, -1);
        }
        let add = gtk::Button::with_label("+ Add tag");
        add.add_css_class("scrapbook-tag-add");
        let dashboard = self.clone();
        add.connect_clicked(move |button| {
            let dialog = libadwaita::AlertDialog::new(
                Some("New scrapbook tag"),
                Some("Choose a short label for this photo."),
            );
            let entry = gtk::Entry::new();
            entry.set_placeholder_text(Some("Tag name"));
            entry.set_max_length(40);
            let selector = gtk::Box::new(gtk::Orientation::Vertical, 7);
            // Both an existing-tag dropdown and free text: no duplicate
            // spelling required, but new tags are always possible.
            let existing = db::open_existing(&dashboard.database)
                .and_then(|connection| db::scrapbook_existing_tags(&connection))
                .unwrap_or_default();
            if !existing.is_empty() {
                let mut labels = vec!["Choose an existing tag…".to_string()];
                labels.extend(existing);
                let names: Vec<&str> = labels.iter().map(String::as_str).collect();
                let dropdown = gtk::DropDown::from_strings(&names);
                dropdown.add_css_class("scrapbook-existing-tags");
                dropdown.set_tooltip_text(Some("Choose an existing tag"));
                let entry_for_dropdown = entry.clone();
                dropdown.connect_selected_notify(move |dropdown| {
                    let index = dropdown.selected() as usize;
                    if let Some(name) = labels.get(index).filter(|_| index > 0) {
                        entry_for_dropdown.set_text(name);
                    }
                });
                selector.append(&dropdown);
            }
            selector.append(&entry);
            dialog.set_extra_child(Some(&selector));
            dialog.add_response("cancel", "Cancel");
            dialog.add_response("add", "Add tag");
            let dashboard_for_response = dashboard.clone();
            dialog.connect_response(None, move |_, response| {
                if response == "add" {
                    let result = db::open_existing(&dashboard_for_response.database).and_then(
                        |connection| {
                            db::scrapbook_add_tag(&connection, photo_id, entry.text().as_str())
                        },
                    );
                    if let Err(error) = result {
                        eprintln!("PIC scrapbook tag: {error:#}");
                    }
                    dashboard_for_response.refresh_tags();
                    let _ = dashboard_for_response
                        .root
                        .activate_action(crate::window::REFRESH_SMART_ALBUM_COUNTS_ACTION, None);
                }
            });
            let parent = button
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok());
            dialog.present(parent.as_ref());
        });
        self.selected_tags.insert(&add, -1);
    }

    fn select_photo(&self, photo: &db::Photo, image: Option<&Arc<PreviewImage>>) {
        let previous_id = self.selected_id.replace(Some(photo.id));
        set_photo(&self.selected_cover, image);
        self.selected_name
            .set_label(&crate::source::filename(&photo.path));
        let date = photo.taken_at.as_deref().unwrap_or("Date unknown");
        let dims = match (photo.width, photo.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => format!("{w} × {h}"),
            _ => "Dimensions unknown".to_string(),
        };
        let aperture = photo
            .aperture
            .map(|value| format!("f/{value:.1}"))
            .unwrap_or_else(|| "—".to_string());
        self.selected_metadata.set_label(&format!(
            "▣  {date}\n▧  {dims}\n◉  {aperture}   •   ISO {}\n⌖  {}",
            photo
                .iso
                .map(|value| value.to_string())
                .unwrap_or_else(|| "—".to_string()),
            photo.folder_path.as_deref().unwrap_or("Local library")
        ));
        if previous_id != Some(photo.id) {
            self.note_status.set_label("");
            let (_, note) = db::open_existing(&self.database)
                .and_then(|connection| db::scrapbook_details(&connection, photo.id))
                .unwrap_or_default();
            self.notes.set_text(&note);
        }
        self.refresh_tags();
        while let Some(child) = self.inspector_actions.first_child() {
            self.inspector_actions.remove(&child);
        }
        // The Library index owns real photo actions, not navigation
        // shortcuts disguised as actions. These match the regular inspector:
        // Edit, Add to Album, Export.
        let action_button = |label: &str, icon_name: &str| {
            let button = gtk::Button::new();
            button.add_css_class("scrapbook-inspector-action");
            let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
            content.set_halign(gtk::Align::Center);
            let icon = gtk::Image::from_icon_name(icon_name);
            icon.set_pixel_size(21);
            content.append(&icon);
            content.append(&gtk::Label::new(Some(label)));
            button.set_child(Some(&content));
            button
        };
        let edit = action_button("Edit", "document-edit-symbolic");
        let edit_photo = self.edit_photo.clone();
        let photo_id = photo.id;
        edit.connect_clicked(move |_| edit_photo(photo_id));
        self.inspector_actions.append(&edit);

        let album = action_button("Album", "folder-new-symbolic");
        album.set_tooltip_text(Some("Add to Album"));
        let database = self.database.clone();
        let dashboard_for_album = self.clone();
        album.connect_clicked(move |button| {
            let Ok(connection) = db::open_existing(&database) else {
                return;
            };
            // Smart Albums choose their own photos and are never destinations.
            let Ok(albums) = db::manual_albums(&connection) else {
                return;
            };
            let dialog = libadwaita::AlertDialog::new(
                Some("Add Photo to Album"),
                Some("Choose the album for this photo. The original file is unchanged."),
            );
            let labels: Vec<String> = albums.iter().map(|album| album.name.clone()).collect();
            if labels.is_empty() {
                dialog.set_body("No albums exist yet. Create an album in the Library first.");
                dialog.add_response("ok", "OK");
            } else {
                let names: Vec<&str> = labels.iter().map(String::as_str).collect();
                let chooser = gtk::DropDown::from_strings(&names);
                dialog.set_extra_child(Some(&chooser));
                dialog.add_response("cancel", "Cancel");
                dialog.add_response("add", "Add Photo");
                dialog.set_response_appearance("add", libadwaita::ResponseAppearance::Suggested);
                let database_for_action = database.clone();
                let dashboard_after_add = dashboard_for_album.clone();
                dialog.connect_response(Some("add"), move |_, _| {
                    let index = chooser.selected() as usize;
                    if let Some(destination) = albums.get(index) {
                        if let Ok(connection) = db::open_existing(&database_for_action) {
                            match db::add_photos_to_album(&connection, destination.id, &[photo_id])
                            {
                                Ok(_) => {
                                    // Refresh the independent Library shelf
                                    // rather than navigating to Albums.
                                    if let Some(active_id) = dashboard_after_add.active_album() {
                                        (dashboard_after_add.request_album)(active_id);
                                    }
                                }
                                Err(error) => {
                                    eprintln!("PIC Scrapbook: add-to-album failed: {error:#}");
                                }
                            }
                        }
                    }
                });
            }
            let parent = button
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok());
            dialog.present(parent.as_ref());
        });
        self.inspector_actions.append(&album);

        let export = action_button("Export", "document-save-symbolic");
        let export_photo = self.export_photo.clone();
        export.connect_clicked(move |_| export_photo(photo_id));
        self.inspector_actions.append(&export);
    }
}

fn album_tile(
    name: &str,
    count: i64,
    image: Option<&Arc<PreviewImage>>,
    index: usize,
) -> gtk::Button {
    let button = gtk::Button::new();
    button.add_css_class("scrapbook-album-tile");
    button.add_css_class(match index % 3 {
        0 => "scrapbook-lavender",
        1 => "scrapbook-peach",
        _ => "scrapbook-sage",
    });
    button.set_halign(gtk::Align::Start);
    let overlay = gtk::Overlay::new();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 5);
    body.set_size_request(200, -1);
    body.add_css_class("scrapbook-album-body");
    let photo = gtk::Picture::new();
    photo.set_size_request(172, 132);
    photo.set_can_shrink(true);
    photo.set_content_fit(gtk::ContentFit::Cover);
    photo.add_css_class("scrapbook-polaroid");
    set_photo(&photo, image);
    body.append(&photo);
    let title = gtk::Label::new(Some(name));
    title.add_css_class("scrapbook-album-title");
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_max_width_chars(22);
    title.set_xalign(0.0);
    body.append(&title);
    body.append(&add_sheet("Photo collection", "scrapbook-album-subtitle"));
    overlay.set_child(Some(&body));
    let sticker = deco(&count.to_string(), "scrapbook-count-sticker");
    sticker.set_halign(gtk::Align::End);
    sticker.set_valign(gtk::Align::End);
    sticker.set_margin_end(0);
    sticker.set_margin_bottom(46);
    overlay.add_overlay(&sticker);
    let tape = illustration("washi-pink.svg", "scrapbook-album-washi", 83, 25);
    tape.set_halign(gtk::Align::Center);
    tape.set_valign(gtk::Align::Start);
    overlay.add_overlay(&tape);
    let pin = illustration("pin.svg", "scrapbook-album-pin", 30, 36);
    pin.set_halign(gtk::Align::Center);
    pin.set_valign(gtk::Align::Start);
    overlay.add_overlay(&pin);
    button.set_child(Some(&overlay));
    crate::photo_zoom::follow_pointer(&button, &photo);
    button
}

fn photo_tile(
    name: &str,
    image: Option<&Arc<PreviewImage>>,
    favorite: bool,
    rating: i32,
    _tall: bool,
) -> gtk::Button {
    let button = gtk::Button::new();
    button.add_css_class("scrapbook-photo-tile");
    button.set_halign(gtk::Align::Start);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
    body.set_size_request(154, -1);
    let frame = gtk::Overlay::new();
    frame.add_css_class("scrapbook-photo-frame");
    let photo = gtk::Picture::new();
    // Fixed 124 px display height independent of portrait/landscape ratio.
    // ContentFit::Cover crops the preview rather than stretching it.
    photo.set_size_request(154, 124);
    photo.set_height_request(124);
    photo.set_vexpand(false);
    photo.set_content_fit(gtk::ContentFit::Cover);
    photo.set_can_shrink(true);
    set_photo(&photo, image);
    // Crop portrait and landscape previews into the same fixed 154 × 124
    // viewport, without changing their underlying aspect ratio.
    let crop = gtk::Fixed::new();
    crop.set_size_request(154, 124);
    crop.set_overflow(gtk::Overflow::Hidden);
    crop.put(&photo, 0.0, 0.0);
    frame.set_child(Some(&crop));
    if favorite {
        let heart = deco("♥", "scrapbook-photo-heart");
        heart.set_halign(gtk::Align::End);
        heart.set_valign(gtk::Align::End);
        frame.add_overlay(&heart);
    }
    if rating > 0 {
        let stars = deco(&format!("★ {rating}"), "scrapbook-photo-rating");
        stars.set_halign(gtk::Align::Start);
        stars.set_valign(gtk::Align::End);
        frame.add_overlay(&stars);
    }
    body.append(&frame);
    let caption = gtk::Label::new(Some(name));
    caption.add_css_class("scrapbook-photo-caption");
    caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
    caption.set_max_width_chars(20);
    caption.set_xalign(0.0);
    body.append(&caption);
    button.set_child(Some(&body));
    crate::photo_zoom::follow_pointer(&button, &photo);
    button
}
