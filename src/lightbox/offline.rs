// Offline state belongs to the current lightbox photo, never to a texture.
struct OfflinePresentation {
    badge: gtk::Button,
    corrupt_badge: gtk::Label,
    /// Shown instead of "!" when the source is reachable but the original
    /// file is gone (`source::availability`), as the gallery tile does.
    missing_badge: gtk::Button,
    notice: gtk::Label,
    /// The notice currently shows the RAW source provenance of the texture
    /// on screen, not an offline message.
    provenance_notice: Cell<bool>,
    /// An offline, missing or corrupt message is up; it outranks provenance.
    offline_message: Cell<bool>,
    retry_requested: Rc<Cell<bool>>,
    availability_revision: Rc<Cell<u64>>,
    tracked_photo: RefCell<Option<(PhotoObject, glib::SignalHandlerId)>>,
    unavailable: Rc<RefCell<Option<Box<dyn Fn(PhotoObject, gtk::Widget)>>>>,
}

impl OfflinePresentation {
    fn new(
        root: &gtk::Overlay,
        photos: Rc<RefCell<Vec<PhotoObject>>>,
        index: Rc<Cell<usize>>,
    ) -> Rc<Self> {
        let badge = gtk::Button::with_label("!");
        badge.add_css_class("offline-badge");
        badge.set_tooltip_text(Some("Original photo unavailable"));
        badge.set_halign(gtk::Align::Start);
        badge.set_valign(gtk::Align::Start);
        badge.set_margin_top(16);
        badge.set_margin_start(16);
        badge.set_visible(false);
        root.add_overlay(&badge);

        let corrupt_badge = gtk::Label::new(Some("Corrupt"));
        corrupt_badge.add_css_class("corrupt-badge");
        corrupt_badge.add_css_class("viewer-text-warning");
        corrupt_badge.set_halign(gtk::Align::Start);
        corrupt_badge.set_valign(gtk::Align::Start);
        corrupt_badge.set_margin_top(16);
        corrupt_badge.set_margin_start(16);
        corrupt_badge.set_can_target(false);
        corrupt_badge.set_visible(false);
        root.add_overlay(&corrupt_badge);

        let missing_badge = gtk::Button::with_label("Missing");
        missing_badge.add_css_class("missing-badge");
        missing_badge.add_css_class("viewer-text-warning");
        missing_badge.set_tooltip_text(Some("Original file missing"));
        missing_badge.set_halign(gtk::Align::Start);
        missing_badge.set_valign(gtk::Align::Start);
        missing_badge.set_margin_top(16);
        missing_badge.set_margin_start(16);
        missing_badge.set_visible(false);
        root.add_overlay(&missing_badge);

        let notice = gtk::Label::new(None);
        notice.add_css_class("osd");
        notice.set_halign(gtk::Align::Center);
        notice.set_valign(gtk::Align::End);
        notice.set_margin_bottom(16);
        notice.set_margin_start(16);
        notice.set_margin_end(16);
        notice.set_wrap(true);
        notice.set_can_target(false);
        notice.set_visible(false);
        root.add_overlay(&notice);

        let unavailable: Rc<RefCell<Option<Box<dyn Fn(PhotoObject, gtk::Widget)>>>> =
            Rc::new(RefCell::new(None));
        // "!" and Missing open the same Retry/reconnect popover.
        for button in [&badge, &missing_badge] {
            let handler = unavailable.clone();
            let photos = photos.clone();
            let index = index.clone();
            button.connect_clicked(move |button| {
                let photo = photos.borrow().get(index.get()).cloned();
                if let (Some(photo), Some(handler)) = (photo, handler.borrow().as_ref()) {
                    handler(photo, button.clone().upcast());
                }
            });
        }
        Rc::new(Self {
            badge,
            corrupt_badge,
            missing_badge,
            notice,
            provenance_notice: Cell::new(false),
            offline_message: Cell::new(false),
            retry_requested: Rc::new(Cell::new(false)),
            availability_revision: Rc::new(Cell::new(0)),
            tracked_photo: RefCell::new(None),
            unavailable,
        })
    }

    fn track(&self, photo: &PhotoObject) {
        if self
            .tracked_photo
            .borrow()
            .as_ref()
            .is_some_and(|(current, _)| current == photo)
        {
            return;
        }
        self.disconnect();
        // Readable = neither offline nor missing (`source::availability`);
        // either fact changing can make the original readable again.
        let available = Cell::new(photo.original_readable());
        let retry = self.retry_requested.clone();
        let revision = self.availability_revision.clone();
        let changed = move |photo: &PhotoObject| {
            let current = photo.original_readable();
            if available.replace(current) != current {
                revision.set(revision.get().wrapping_add(1));
                retry.set(true);
            }
        };
        let handler = photo.connect_notify_local(None, move |photo, spec| {
            if matches!(spec.name(), "original-available" | "original-missing") {
                changed(photo);
            }
        });
        self.tracked_photo.replace(Some((photo.clone(), handler)));
    }

    fn disconnect(&self) {
        if let Some((photo, handler)) = self.tracked_photo.borrow_mut().take() {
            photo.disconnect(handler);
        }
        self.retry_requested.set(false);
        self.availability_revision
            .set(self.availability_revision.get().wrapping_add(1));
    }

    fn online(&self) {
        self.offline_message.set(false);
        self.badge.set_visible(false);
        self.missing_badge.set_visible(false);
        self.corrupt_badge.set_visible(false);
        // A provenance notice describes the texture still on screen; it
        // changes when the next texture is shown.
        if !self.provenance_notice.get() {
            self.notice.set_visible(false);
        }
    }

    /// Whether an unreadable-original badge ("!" or Missing) is up.
    fn unavailable_shown(&self) -> bool {
        self.badge.is_visible() || self.missing_badge.is_visible()
    }

    /// Show "!" for an offline source, Missing for a gone file; returns
    /// whether the file is missing.
    fn show_unavailable_badge(&self, photo: &PhotoObject) -> bool {
        let missing =
            photo.availability() == crate::source::availability::Availability::Missing;
        self.offline_message.set(true);
        self.provenance_notice.set(false);
        self.badge.set_visible(!missing);
        self.missing_badge.set_visible(missing);
        self.corrupt_badge.set_visible(false);
        missing
    }

    fn cached(&self, photo: &PhotoObject, thumbnail: bool) {
        let missing = self.show_unavailable_badge(photo);
        self.notice.set_valign(gtk::Align::End);
        self.notice.set_label(match (thumbnail, missing) {
            (true, false) => "Cached thumbnail — original unavailable",
            (false, false) => "Cached image — original unavailable",
            (true, true) => "Cached thumbnail — original file missing",
            (false, true) => "Cached image — original file missing",
        });
        self.notice.set_visible(true);
    }

    fn missing(&self, photo: &PhotoObject) {
        let missing = self.show_unavailable_badge(photo);
        self.notice.set_valign(gtk::Align::Center);
        self.notice.set_label(if missing {
            "Original file missing — no cached preview"
        } else {
            "Original unavailable — no cached preview"
        });
        self.notice.set_visible(true);
    }

    /// Say where the texture now on screen came from: a RAW shown from its
    /// camera JPEG gets a notice, anything else clears it. Offline and
    /// corrupt messages take precedence.
    fn show_provenance(&self, provenance: &crate::thumbnail::SourceProvenance) {
        if self.offline_message.get() {
            return;
        }
        match provenance.notice(crate::thumbnail::NoticeSurface::Viewer) {
            Some(notice) => {
                self.notice.set_valign(gtk::Align::End);
                self.notice.set_label(&notice);
                self.notice.set_visible(true);
                self.provenance_notice.set(true);
            }
            None if self.provenance_notice.replace(false) => self.notice.set_visible(false),
            None => {}
        }
    }

    fn corrupt(&self) {
        self.offline_message.set(true);
        self.provenance_notice.set(false);
        self.badge.set_visible(false);
        self.missing_badge.set_visible(false);
        self.corrupt_badge.set_visible(true);
        self.notice.set_valign(gtk::Align::Center);
        self.notice.set_label("The original photo cannot be decoded");
        self.notice.set_visible(true);
    }
}

const TEXTURE_PROVENANCE_KEY: &str = "pic-source-provenance";

/// Attach a camera-JPEG fallback provenance to a viewer texture.
fn tag_texture_provenance(
    texture: &gtk::gdk::MemoryTexture,
    provenance: &crate::thumbnail::SourceProvenance,
) {
    if provenance.is_camera_jpeg_fallback() {
        // SAFETY: only this file reads or writes this key, always as a
        // `SourceProvenance`.
        unsafe { texture.set_data(TEXTURE_PROVENANCE_KEY, provenance.clone()) };
    }
}

/// The provenance attached to the texture on screen (`Decoded` if none).
fn texture_provenance(
    paintable: Option<&gtk::gdk::Paintable>,
) -> crate::thumbnail::SourceProvenance {
    paintable
        .and_then(|paintable| {
            // SAFETY: see `tag_texture_provenance`.
            unsafe { paintable.data::<crate::thumbnail::SourceProvenance>(TEXTURE_PROVENANCE_KEY) }
                .map(|value| unsafe { value.as_ref() }.clone())
        })
        .unwrap_or_default()
}

impl Drop for OfflinePresentation {
    fn drop(&mut self) {
        self.disconnect();
    }
}

fn load_cached_lightbox_preview(
    request: &crate::thumbnail_display::DisplayRequest,
) -> Option<ViewerDecodeResult> {
    if let crate::thumbnail_display::DisplayOutcome::Loaded {
        width,
        height,
        pixels,
        ..
    } = crate::thumbnail_display::load_cached_display_thumbnail(request)
    {
        return Some(ViewerDecodeResult {
            width: width as u32,
            height: height as u32,
            pixels: glib::Bytes::from_owned(pixels),
            provenance: Default::default(),
        });
    }
    None
}

// Called for known offline photos, or after a failed original decode. All file
// probes and cached JPEG decoding run on a worker; this never generates cache
// entries or reads an original for a photo already known to be offline.
fn show_offline_preview(
    picture: &gtk::Picture,
    photo: PhotoObject,
    root: &gtk::Overlay,
    zoom: Rc<Cell<ViewerZoom>>,
    generation: Rc<Cell<u64>>,
    expected_generation: u64,
    offline: Rc<OfflinePresentation>,
    known_offline: bool,
    navigation_ready: Option<Rc<Cell<bool>>>,
    navigation_settled: Option<Rc<dyn Fn()>>,
) {
    picture.set_paintable(gtk::gdk::Paintable::NONE);
    picture.set_filename(Option::<&str>::None);
    picture.set_size_request(1, 1);
    if known_offline {
        offline.cached(&photo, true);
    }
    let expected_availability_revision = offline.availability_revision.get();
    let path = photo.path();
    let request = crate::thumbnail_display::request_for(
        photo.cached_thumbnail_path().unwrap_or_default(),
        path.clone(),
        photo.mtime(),
        photo.size_bytes(),
        photo.rotation(),
        photo.edit_recipe(),
        photo.width(),
        photo.height(),
        true,
    );
    let picture = picture.clone();
    let root = root.clone();
    glib::MainContext::default().spawn_local(async move {
        let result = gio::spawn_blocking(move || {
            if !known_offline && crate::source::file_available(&path) {
                return None;
            }
            Some(load_cached_lightbox_preview(&request))
        })
        .await;
        if generation.get() != expected_generation || !root.is_visible() {
            return;
        }
        apply_offline_preview_result(
            &picture,
            &photo,
            &root,
            zoom.get().layout(photo_fit_scale(&photo, &picture, &root)),
            &offline,
            known_offline,
            expected_availability_revision,
            result.unwrap_or_else(|_| known_offline.then_some(None)),
        );
        if let Some(ready) = navigation_ready {
            ready.set(true);
        }
        if let Some(settled) = navigation_settled {
            settled();
        }
    });
}

fn apply_offline_preview_result(
    picture: &gtk::Picture,
    photo: &PhotoObject,
    root: &gtk::Overlay,
    zoom: f64,
    offline: &OfflinePresentation,
    known_offline: bool,
    expected_availability_revision: u64,
    result: Option<Option<ViewerDecodeResult>>,
) {
    // Availability can change before the next frame advances the viewer
    // generation. A late cache completion must not undo that reconnection.
    if photo.original_readable()
        && (known_offline || offline.availability_revision.get() != expected_availability_revision)
    {
        offline.retry_requested.set(true);
        return;
    }
    match result {
        Some(preview) => {
            // A photo already known to be offline was not looked for: its
            // source may be back by now, which does not make it Missing.
            if !known_offline {
                crate::lightbox::record_unreadable_original(&photo);
            }
            offline.retry_requested.set(false);
            if let Some(preview) = preview {
                let texture = gtk::gdk::MemoryTexture::new(
                    preview.width as i32,
                    preview.height as i32,
                    gtk::gdk::MemoryFormat::R8g8b8a8,
                    &preview.pixels,
                    preview.width as usize * 4,
                );
                picture.set_paintable(Some(&texture));
                set_fit_geometry_from_intrinsic(
                    &picture,
                    &photo,
                    &root,
                    zoom.max(0.0),
                    texture.width(),
                    texture.height(),
                );
                offline.cached(&photo, true);
            } else {
                offline.missing(&photo);
            }
        }
        _ if known_offline => offline.missing(&photo),
        _ => offline.corrupt(),
    }
}

/// The viewer could not read the original: record it as Missing when its
/// source is reachable (the file itself is gone), else as Offline. The
/// gallery badge and the Files checks read the same facts through
/// `source::availability`, so the viewer cannot turn a Missing photo into
/// an offline one.
pub(crate) fn record_unreadable_original(photo: &PhotoObject) {
    let folder_id = photo.folder_id();
    if crate::source::folder_available((folder_id != 0).then_some(folder_id)) {
        photo.set_original_missing(true);
    } else {
        photo.set_original_available(false);
    }
}
