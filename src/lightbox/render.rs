// Wheel and slider zoom share a render sized for the current presentation.
// Applying scale-sensitive edits at the screen resolution keeps sharpen and
// grain consistent as the user zooms; the native source is reserved for 1:1.
const ZOOM_RENDER_DEBOUNCE_MS: u64 = 60;

/// The zoom render: the photo at the size it is zoomed to.
impl ViewerPane {
    /// Zoomed between Fit and the maximum, with the viewer open.
    fn zoomed_on_screen(&self) -> bool {
        self.root.is_visible() && matches!(self.zoom.get(), ViewerZoom::Scale(_))
    }

    fn zoom_request_key(&self, photo: &PhotoObject) -> ViewerRequestKey {
        ViewerRequestKey::new(
            photo,
            viewer_zoom_decode_target(&self.root, photo.rotation(), self.layout_zoom()),
        )
    }

    /// Have the photo rendered at the size it is zoomed to, once the zoom
    /// rests. The layout stays as it is.
    fn ensure_zoom_texture(&self, photo: &PhotoObject) {
        if !self.zoomed_on_screen() {
            return;
        }
        let key = self.zoom_request_key(photo);
        let outdated = self
            .zoom_render_lease
            .borrow()
            .as_ref()
            .is_some_and(|active| active.key != key);
        if outdated {
            viewer_trace(format!(
                "request_cancel lane=zoom-render reason=target_changed uri={}",
                viewer_trace_uri(&key.pixels.path),
            ));
            self.cancel_zoom_render();
        }
        if self.show_cached_zoom_texture(&key) || !photo.original_readable() {
            return;
        }

        let generation = self.zoom_render_debounce.get().wrapping_add(1);
        self.zoom_render_debounce.set(generation);
        viewer_trace(format!(
            "request_debounce lane=zoom-render delay_ms={ZOOM_RENDER_DEBOUNCE_MS} target={}x{} uri={}",
            key.target_width,
            key.target_height,
            viewer_trace_uri(&key.pixels.path),
        ));
        let pane = self.clone();
        glib::timeout_add_local_once(
            Duration::from_millis(ZOOM_RENDER_DEBOUNCE_MS),
            move || {
                if pane.zoom_render_debounce.get() != generation || !pane.zoomed_on_screen() {
                    return;
                }
                if let Some(photo) = pane.current_photo().filter(|photo| key.shows(photo)) {
                    pane.start_zoom_texture(&photo);
                }
            },
        );
    }

    fn show_cached_zoom_texture(&self, key: &ViewerRequestKey) -> bool {
        let started = Instant::now();
        let texture = self.textures.get(key);
        viewer_trace(format!(
            "cache_lookup lane=zoom-render result={} elapsed_us={} target={}x{} uri={}",
            if texture.is_some() { "hit" } else { "miss" },
            started.elapsed().as_micros(),
            key.target_width,
            key.target_height,
            viewer_trace_uri(&key.pixels.path),
        ));
        if let Some(texture) = &texture {
            self.swap_zoom_texture(texture, "cache", key);
        }
        texture.is_some()
    }

    /// Other pixels at the size the picture already has.
    fn swap_zoom_texture(
        &self,
        texture: &gtk::gdk::MemoryTexture,
        source: &str,
        key: &ViewerRequestKey,
    ) {
        let request = self.picture.size_request();
        let started = Instant::now();
        self.picture.set_paintable(Some(texture));
        if self.picture.size_request() != request {
            self.picture.set_size_request(request.0, request.1);
        }
        self.picture.queue_draw();
        viewer_trace(format!(
            "zoom_texture_apply source={source} apply_ms={:.3} uri={} texture={}x{} target={}x{} request={request:?}",
            started.elapsed().as_secs_f64() * 1000.0,
            viewer_trace_uri(&key.pixels.path),
            texture.width(),
            texture.height(),
            key.target_width,
            key.target_height,
        ));
    }

    fn start_zoom_texture(&self, photo: &PhotoObject) {
        let key = self.zoom_request_key(photo);
        let uri = viewer_trace_uri(&key.pixels.path);
        if self.show_cached_zoom_texture(&key) {
            return;
        }
        if !photo.original_readable() {
            viewer_trace(format!(
                "request_skip lane=zoom-render reason=missing_source uri={uri}"
            ));
            return;
        }
        if self.native_quality_pending.replace(true) {
            viewer_trace(format!(
                "request_skip lane=zoom-render reason=pending uri={uri}"
            ));
            return;
        }

        let (request, lease, claim) = claim_viewer_request(&key, true);
        // The newest render of the photo in front may refill its retained pixels.
        set_viewer_retain_front(
            self.id,
            &key.pixels,
            Some(request.id),
        );
        viewer_trace(format!(
            "request lane=zoom-render action={} uri={uri} variant={}x{}",
            match claim {
                ViewerRequestClaim::New => "new",
                ViewerRequestClaim::JoinedForeground => "join",
                ViewerRequestClaim::PromotedPrefetch => "promote",
            },
            key.target_width,
            key.target_height,
        ));
        if matches!(claim, ViewerRequestClaim::New) {
            start_viewer_request(key, request.clone());
        }
        if let Some(previous) = self.zoom_render_lease.borrow_mut().replace(lease.clone()) {
            if previous.key != lease.key {
                previous.cancel();
            } else {
                previous.release();
            }
        }

        let pane = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let wait_started = Instant::now();
            let result = ViewerResultSlot::wait(request.result.clone()).await;
            viewer_trace(format!(
                "result_wait lane=zoom-render elapsed_ms={:.3} uri={uri}",
                wait_started.elapsed().as_secs_f64() * 1000.0,
            ));
            pane.native_quality_pending.set(false);
            let still_active = pane
                .zoom_render_lease
                .borrow()
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &lease));
            if still_active {
                pane.zoom_render_lease.borrow_mut().take();
            }
            pane.finish_zoom_texture(&lease, result);
            lease.release();
        });
    }

    fn finish_zoom_texture(&self, lease: &ViewerRequestLease, result: ViewerDecodeOutcome) {
        let Some(photo) = self.current_photo() else {
            return;
        };
        if lease.cancelled() {
            // Another size or photo was asked for while this one ran.
            self.ensure_zoom_texture(&photo);
            return;
        }
        let key = &lease.key;
        let Ok(result) = result else {
            return;
        };
        if !self.root.is_visible() {
            return;
        }
        if !key.shows(&photo) {
            self.ensure_zoom_texture(&photo);
            return;
        }
        let texture = viewer_result_texture(&result);
        if !result.stand_in {
            self.textures.keep(key.clone(), texture.clone());
        }
        if !self.zoomed_on_screen() {
            return;
        }
        if self.zoom_request_key(&photo) == *key {
            self.swap_zoom_texture(&texture, "decode", key);
        } else {
            self.start_zoom_texture(&photo);
        }
    }
}

fn notify_photo_changed(handler: &PhotoChangedHandler, photos: &[PhotoObject], index: usize) {
    let Some(photo) = photos.get(index) else {
        return;
    };
    if let Some(handler) = handler.borrow().as_ref() {
        handler(photo.clone());
    }
}

fn png_uses_theme_background(path: &str) -> bool {
    crate::image_format::for_path(path).is_some_and(|format| format.id == "png")
}

#[cfg(test)]
mod png_background_tests {
    use super::png_uses_theme_background;

    #[test]
    fn only_png_uses_the_theme_photo_background() {
        assert!(png_uses_theme_background("/photos/transparent.png"));
        assert!(png_uses_theme_background("/photos/transparent.PNG"));
        assert!(!png_uses_theme_background("/photos/opaque.jpg"));
        assert!(!png_uses_theme_background("/photos/camera.nef"));
    }
}

fn viewer_trace(message: impl std::fmt::Display) {
    if std::env::var_os("PICASA_TRACE").is_some() {
        static TRACE_STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let elapsed = TRACE_STARTED.get_or_init(std::time::Instant::now).elapsed();
        eprintln!(
            "PIC_VIEWER t_ms={} tid={:?} {message}",
            elapsed.as_millis(),
            std::thread::current().id()
        );
    }
}

pub(crate) fn lightbox_open_trace(message: impl std::fmt::Display) {
    if std::env::var_os("PIC_LIGHTBOX_OPEN_TRACE").is_some() {
        static TRACE_STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let elapsed = TRACE_STARTED.get_or_init(std::time::Instant::now).elapsed();
        eprintln!(
            "PIC_LIGHTBOX_OPEN t_ms={} tid={:?} {message}",
            elapsed.as_millis(),
            std::thread::current().id()
        );
    }
}

fn zoom_trace(message: impl std::fmt::Display) {
    if std::env::var_os("PICASA_TRACE").is_some() {
        static TRACE_STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let elapsed = TRACE_STARTED.get_or_init(std::time::Instant::now).elapsed();
        eprintln!(
            "PIC_ZOOM t_ms={} tid={:?} {message}",
            elapsed.as_millis(),
            std::thread::current().id()
        );
    }
}

// Event callbacks can see the old allocation after an adjustment write. Pair
// those samples with after-paint samples to distinguish input math from the
// geometry GTK actually displayed. Only the first two pan updates are sampled.
fn trace_lightbox_geometry(
    root: &gtk::Overlay,
    picture: &gtk::Picture,
    scroll: &gtk::ScrolledWindow,
    stage: &str,
    pointer: Option<(f64, f64)>,
) {
    if std::env::var_os("PICASA_TRACE").is_none() {
        return;
    }
    let h = scroll.hadjustment();
    let v = scroll.vadjustment();
    let bounds = picture.compute_bounds(root);
    let viewport = scroll.child();
    let focus = root.root().and_then(|root| root.focus());
    let focus = focus.map(|widget| {
        format!(
            "{}:{} flags={:?}",
            widget.type_().name(),
            widget.widget_name(),
            widget.state_flags()
        )
    });
    zoom_trace(format!(
        "geometry stage={stage} frame={:?} pointer_viewport={pointer:?} h={:.2}/{:.2}/{:.2}/{:.2} v={:.2}/{:.2}/{:.2}/{:.2} picture_size={:?} picture_req={:?} align={:?}/{:?} expand={}/{} shrink={} fit={:?} intrinsic={:?} picture_root={bounds:?} picture_scroll={:?} origin_plus_adjustment={:?} viewport={:?} viewport_size={:?} viewport_root={:?} scroll_size={:?} scroll_root={:?} root_size={:?} focus={focus:?} picture_flags={:?} scroll_flags={:?} scroll_to_focus={:?}",
        root.frame_clock().map(|clock| clock.frame_counter()),
        h.value(), h.lower(), h.upper(), h.page_size(),
        v.value(), v.lower(), v.upper(), v.page_size(),
        (picture.width(), picture.height()), picture.size_request(), picture.halign(), picture.valign(),
        picture.hexpands(), picture.vexpands(), picture.can_shrink(), picture.content_fit(),
        picture_intrinsic_dimensions(picture), picture.compute_bounds(scroll),
        picture.compute_bounds(scroll).map(|b| (f64::from(b.x()) + h.value(), f64::from(b.y()) + v.value())),
        viewport.as_ref().map(|widget| widget.type_().name()),
        viewport.as_ref().map(|widget| (widget.width(), widget.height())),
        viewport.as_ref().and_then(|widget| widget.compute_bounds(root)),
        (scroll.width(), scroll.height()), scroll.compute_bounds(root), (root.width(), root.height()),
        picture.state_flags(), scroll.state_flags(),
        viewport.and_then(|widget| widget.downcast::<gtk::Viewport>().ok()).map(|viewport| viewport.is_scroll_to_focus()),
    ));
}

fn trace_lightbox_after_paint(
    root: &gtk::Overlay,
    picture: &gtk::Picture,
    scroll: &gtk::ScrolledWindow,
    stage: &'static str,
    pointer: Option<(f64, f64)>,
) {
    if std::env::var_os("PICASA_TRACE").is_none() {
        return;
    }
    let Some(clock) = root.frame_clock() else {
        return;
    };
    let root = root.downgrade();
    let picture = picture.downgrade();
    let scroll = scroll.downgrade();
    let handler = Rc::new(RefCell::new(None));
    let handler_for_callback = handler.clone();
    *handler.borrow_mut() = Some(clock.connect_after_paint(move |clock| {
        if let Some(id) = handler_for_callback.borrow_mut().take() {
            clock.disconnect(id);
        }
        if let (Some(root), Some(picture), Some(scroll)) =
            (root.upgrade(), picture.upgrade(), scroll.upgrade())
        {
            trace_lightbox_geometry(&root, &picture, &scroll, stage, pointer);
        }
    }));
    clock.request_phase(gtk::gdk::FrameClockPhase::AFTER_PAINT);
}

fn viewer_trace_uri(uri: &str) -> String {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return uri.to_owned();
    };
    // Stored share URIs normally contain no authority credentials, but trace
    // output must remain safe if a URI was supplied with userinfo.
    let safe_rest = rest
        .rsplit_once('@')
        .map(|(_, value)| value)
        .unwrap_or(rest);
    format!("{scheme}://{safe_rest}")
}

fn start_viewer_request(key: ViewerRequestKey, request: Arc<ViewerRequest>) {
    let request_for_worker = request.clone();
    let worker_key = key.clone();
    if std::thread::Builder::new()
        .name("lightbox-decode".to_string())
        .spawn(move || {
            let queued = std::time::Instant::now();
            let gate = VIEWER_DECODE_GATE
                .get_or_init(|| DecodeSemaphore::new(MAX_CONCURRENT_VIEWER_DECODES));
            let foreground = || request_for_worker.foreground.load(Ordering::Acquire);
            // Passing by: a photo that takes long waits until the user gets
            // to it or rests beside it.
            let passing = || {
                request_for_worker.has_consumers()
                    && !foreground()
                    && !request_for_worker.at_rest.load(Ordering::Acquire)
            };
            if passing()
                && (crate::edit::original_view::always_develops(&worker_key.pixels.edit_recipe)
                    || !crate::thumbnail::viewer_fit_is_quick(
                        &worker_key.pixels.path,
                        worker_key.target_width,
                        worker_key.target_height,
                    ))
            {
                while passing() {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            let Some(_permit) = gate.acquire_while(
                || request_for_worker.has_consumers(),
                || usize::from(!foreground()),
            ) else {
                finish_viewer_request(
                    &worker_key,
                    &request_for_worker,
                    Err(Arc::from("cancelled at decode gate")),
                );
                return;
            };
            if !request_for_worker.has_consumers()
                || (worker_key.pixels.path.contains("://")
                    && viewer_foreground_pending()
                    && !foreground())
            {
                finish_viewer_request(
                    &worker_key,
                    &request_for_worker,
                    Err(Arc::from("cancelled before decode")),
                );
                return;
            }
            viewer_trace(format!(
                "decode_start uri={} variant={}x{} queue_ms={}",
                viewer_trace_uri(&worker_key.pixels.path),
                worker_key.target_width,
                worker_key.target_height,
                queued.elapsed().as_millis(),
            ));
            lightbox_open_trace(format!(
                "decode_start uri={} variant={}x{} queue_ms={}",
                viewer_trace_uri(&worker_key.pixels.path),
                worker_key.target_width,
                worker_key.target_height,
                queued.elapsed().as_millis(),
            ));
            let started = std::time::Instant::now();
            let recipe = crate::edit::EditRecipe::decode(&worker_key.pixels.edit_recipe);
            let lane_request = request_for_worker.clone();
            let cancelled_request = request_for_worker.clone();
            let read_context = crate::source::ViewerReadContext::new(
                move || {
                    if lane_request.foreground.load(Ordering::Acquire) {
                        crate::source::ViewerReadLane::Foreground
                    } else {
                        crate::source::ViewerReadLane::Prefetch
                    }
                },
                move || !cancelled_request.has_consumers(),
                Some(crate::source::ViewerSourceFingerprint {
                    mtime: worker_key.pixels.mtime,
                    size_bytes: worker_key.pixels.size_bytes,
                }),
            );
            viewer_trace(format!(
                "recipe uri={} target={}x{} rotation={} straighten={:.3} crop={:.4},{:.4},{:.4},{:.4} exposure={:.3} contrast={:.3} clarity={:.3} sharpen={:.3} grain={:.3} overlays={} text_layers={}",
                viewer_trace_uri(&worker_key.pixels.path),
                worker_key.target_width,
                worker_key.target_height,
                worker_key.pixels.rotation,
                recipe.straighten,
                recipe.crop.left,
                recipe.crop.top,
                recipe.crop.right,
                recipe.crop.bottom,
                recipe.exposure,
                recipe.contrast,
                recipe.clarity,
                recipe.sharpen,
                recipe.grain,
                recipe.overlays.len(),
                recipe.text_layers.len(),
            ));
            let base_decode_started = std::time::Instant::now();
            let cancelled = || !request_for_worker.has_consumers();
            let active = || request_for_worker.has_consumers();
            let retention = crate::thumbnail::ViewerRetention {
                owner: request_for_worker.id,
                active: &active,
            };
            // A Scene2 RAW (candidate 45.6): where its camera JPEG falls
            // short, the sensor developed with the RAW stage; the display
            // stages then get the recipe without it, so nothing applies twice.
            let is_raw = crate::image_format::uses(
                std::path::Path::new(&worker_key.pixels.path),
                crate::image_format::DecoderKind::Raw,
            );
            let scene2 = recipe.scene2_settings(is_raw).map(|settings| {
                crate::thumbnail::decode_scene2_for_viewer_float(
                    &worker_key.pixels.path,
                    &settings,
                    // Fit recolours the camera JPEG instead: developing
                    // takes seconds, and the wheel waits for the photo.
                    crate::edit::original_view::always_develops(&worker_key.pixels.edit_recipe),
                    worker_key.target_width,
                    worker_key.target_height,
                    // A neighbour must not push out the frame of the photo
                    // on screen, which Edit starts from.
                    if request_for_worker.foreground.load(Ordering::Acquire) {
                        crate::develop::DevelopIntent::Foreground
                    } else {
                        crate::develop::DevelopIntent::Background
                    },
                    &cancelled,
                )
            });
            let from_camera_jpeg = matches!(scene2, Some(Ok(None)));
            let mut recipe = match &scene2 {
                Some(Ok(Some(_))) => recipe.display_stage(),
                _ => recipe,
            };
            let mut stand_in = false;
            let result = match scene2 {
                Some(Ok(Some(image))) => Ok((crate::edit::render::RenderFrame::Float(image), crate::thumbnail::SourceProvenance::Decoded)),
                Some(Err(error)) => Err(error),
                _ => crate::thumbnail::decode_for_viewer_with_provenance(
                    &worker_key.pixels.path,
                    worker_key.target_width,
                    worker_key.target_height,
                    Some(&read_context),
                    Some(&retention),
                    crate::develop::DevelopIntent::Foreground,
                    &cancelled,
                ).map(|(mut image, provenance)| {
                    crate::thumbnail::renew_transparent_thumbnail(
                        &worker_key.pixels.path,
                        worker_key.pixels.mtime,
                        worker_key.pixels.size_bytes,
                        &image,
                    );
                    if from_camera_jpeg {
                        let recoloured = crate::thumbnail::recolour_camera_jpeg(
                            image,
                            &worker_key.pixels.path,
                            worker_key.pixels.mtime,
                            worker_key.pixels.size_bytes,
                            std::mem::take(&mut recipe),
                        );
                        image = recoloured.image;
                        recipe = recoloured.recipe;
                        stand_in = recoloured.stand_in;
                    }
                    (crate::edit::render::RenderFrame::Bytes(image), provenance)
                }),
            }
            .and_then(|(image, provenance)| {
                if cancelled() {
                    anyhow::bail!("viewer request cancelled after base decode");
                }
                viewer_trace(format!(
                    "stage=base_decode elapsed_ms={:.3} size={}x{} uri={}",
                    base_decode_started.elapsed().as_secs_f64() * 1000.0,
                    image.width(),
                    image.height(),
                    viewer_trace_uri(&worker_key.pixels.path),
                ));
                let mut observer = ViewerRenderTrace {
                    cancelled: &cancelled,
                    rotation: worker_key.pixels.rotation,
                    uri: viewer_trace_uri(&worker_key.pixels.path),
                };
                let size = crate::edit::render::RenderSize {
                    source_long_edge: worker_key.pixels.source_long_edge,
                    max_edge: 0,
                };
                let image = crate::edit::render::render_sized(
                    image,
                    worker_key.pixels.rotation,
                    &recipe,
                    size,
                    &mut observer,
                )
                .ok_or_else(|| anyhow::anyhow!("viewer request cancelled during render"))?;
                let pack_started = std::time::Instant::now();
                let width = image.width();
                let height = image.height();
                let pixels = glib::Bytes::from_owned(image.into_raw());
                viewer_trace(format!(
                    "stage=pack_pixels elapsed_ms={:.3} bytes={} size={}x{} uri={}",
                    pack_started.elapsed().as_secs_f64() * 1000.0,
                    pixels.len(),
                    width,
                    height,
                    viewer_trace_uri(&worker_key.pixels.path),
                ));
                Ok(Arc::new(ViewerDecodeResult {
                    width,
                    height,
                    pixels,
                    provenance,
                    stand_in,
                }))
            })
            .map_err(|error| Arc::from(error.to_string()));
            viewer_trace(format!(
                "decode_done uri={} variant={}x{} elapsed_ms={} outcome={} decoded={}",
                viewer_trace_uri(&worker_key.pixels.path),
                worker_key.target_width,
                worker_key.target_height,
                started.elapsed().as_millis(),
                if result.is_ok() { "ok" } else { "error" },
                result.as_ref().map(|image| format!("{}x{}", image.width, image.height))
                    .unwrap_or_else(|error: &Arc<str>| error.to_string()),
            ));
            lightbox_open_trace(format!(
                "decode_complete uri={} variant={}x{} elapsed_ms={} outcome={} decoded={}",
                viewer_trace_uri(&worker_key.pixels.path),
                worker_key.target_width,
                worker_key.target_height,
                started.elapsed().as_millis(),
                if result.is_ok() { "ok" } else { "error" },
                result.as_ref().map(|image| format!("{}x{}", image.width, image.height))
                    .unwrap_or_else(|error: &Arc<str>| error.to_string()),
            ));
            finish_viewer_request(&worker_key, &request_for_worker, result);
        })
        .is_err()
    {
        finish_viewer_request(
            &key,
            &request,
            Err(Arc::from("could not start lightbox decode thread")),
        );
    }
}

/// The display texture for a decode result. Its source provenance is
/// attached to the texture, so every cache that keeps the texture (display,
/// native 1:1, zoom) keeps it too, and the pane's notice follows whatever
/// texture is on screen (candidate 44).
fn viewer_result_texture(result: &ViewerDecodeResult) -> gtk::gdk::MemoryTexture {
    let texture = gtk::gdk::MemoryTexture::new(
        result.width as i32,
        result.height as i32,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &result.pixels,
        result.width as usize * 4,
    );
    tag_texture_provenance(&texture, &result.provenance);
    texture
}

/// Show the photo's Fit picture if it is still kept: another photo, or back
/// from a zoom. False leaves the picture as it is, never a blurry thumbnail.
/// Full-resolution effects such as sharpening and grain are scale-sensitive;
/// scaling the native render in GTK does not match the dedicated fit render.
fn restore_fit_texture(
    picture: &gtk::Picture,
    photo: &PhotoObject,
    root: &gtk::Overlay,
    textures: &ViewerTextures,
) -> bool {
    let (target_width, target_height, _, _, _, _) =
        viewer_decode_target(root, photo.rotation(), false);
    let key = ViewerRequestKey::new(photo, (target_width, target_height));
    let Some(texture) = textures.get(&key) else {
        return false;
    };
    set_fit_geometry_from_intrinsic(
        picture,
        photo,
        root,
        0.0,
        texture.width(),
        texture.height(),
    );
    picture.set_can_shrink(true);
    picture.set_paintable(Some(&texture));
    true
}

thread_local! {
    // Only one lightbox exists, so the pending prefetch timer and cancel token
    // live in thread-local state rather than on every navigation closure.
    // Neighbour prefetch belongs to the lightbox's navigation, not to a
    // `ViewerPane`.
    static PREFETCH_SOURCE: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    static PREFETCH_CANCEL: RefCell<Vec<Arc<ViewerRequestLease>>> = const { RefCell::new(Vec::new()) };
    // What the user is stepping towards: these loads outlive a step.
    static PREFETCH_WANTED: RefCell<Vec<ViewerRequestKey>> = const { RefCell::new(Vec::new()) };
    // The RAW being developed ahead, and the flag that stops it.
    static DEVELOP_AHEAD: RefCell<Option<(PhotoPixels, Arc<AtomicBool>)>> = const { RefCell::new(None) };
}

/// How long the user rests on a RAW before it is developed ahead.
const DEVELOP_AHEAD_REST: Duration = Duration::from_millis(500);

/// Cancel the pending prefetch timer and every in-flight prefetch decode,
/// for instance when the lightbox closes.
fn cancel_lightbox_prefetch() {
    PREFETCH_WANTED.with(|wanted| wanted.borrow_mut().clear());
    cancel_lightbox_prefetch_except(None);
}

/// Cancel speculative leases except those the user steps towards
/// (`PREFETCH_WANTED`) and the exact request that the foreground
/// is about to claim. Retaining that lease makes foreground promotion safe:
/// cancelling the old prefetch cannot discard the selected image's result.
/// The 1:1 pixels of the photo in `keep` go on too.
fn cancel_lightbox_prefetch_except(keep: Option<&ViewerRequestKey>) {
    PREFETCH_SOURCE.with(|slot| {
        if let Some(source) = slot.borrow_mut().take() {
            source.remove();
        }
    });
    PREFETCH_CANCEL.with(|slot| {
        slot.borrow_mut().retain(|lease| {
            let wanted = keep == Some(&lease.key)
                || keep.is_some_and(|keep| {
                    lease.key.is_native() && lease.key.pixels == keep.pixels
                })
                || PREFETCH_WANTED.with(|wanted| wanted.borrow().contains(&lease.key));
            if !wanted {
                lease.cancel();
            }
            wanted && !lease.released.load(Ordering::Acquire)
        });
    });
}

impl ViewerPane {
    /// After the user settles on a photo, warm both immediate neighbors in the
    /// display-texture RAM cache, prioritizing the direction of movement. Delayed
    /// so rapid stepping does not schedule a decode per keypress, and cancelled on
    /// the next navigation or when the viewer closes.
    fn prefetch_neighbours(&self, direction: i32) {
        let shown = self.current_photo().map(|photo| self.fit_key(&photo));
        cancel_lightbox_prefetch_except(shown.as_ref());
        self.develop_ahead();
        if !self.root.is_visible() {
            return;
        }
        let pane = self.clone();
        let current = self.index.get();
        let generation = self.load_generation.get();
        let source = glib::timeout_add_local(Duration::from_millis(250), move || {
            let left = !pane.root.is_visible() || !pane.is_current(generation);
            // Do not launch either neighbor until the requested photo has
            // completed its foreground decode. This timer is NOT a navigation
            // delay: the selected decode started immediately.
            if !left && viewer_foreground_pending() {
                return glib::ControlFlow::Continue;
            }
            PREFETCH_SOURCE.with(|slot| {
                slot.borrow_mut().take();
            });
            if left {
                return glib::ControlFlow::Break;
            }
            let photos = pane.photos.borrow();
            let previous = current.checked_sub(1);
            let next = current.checked_add(1).filter(|&index| index < photos.len());
            // Prefer the direction of travel, but warm *both* immediate neighbors.
            // No folder-wide prefetch: at most two speculative viewer decodes.
            let targets = if direction < 0 {
                [previous, next]
            } else {
                [next, previous]
            };
            let targets: Vec<usize> = targets.into_iter().flatten().collect();
            // Stepping is over: of the photos ahead only the neighbours stay.
            let neighbours = targets.iter().map(|&place| pane.fit_key(&photos[place]));
            PREFETCH_WANTED.with(|wanted| wanted.replace(neighbours.collect()));
            cancel_lightbox_prefetch_except(shown.as_ref());
            PREFETCH_WANTED.with(|wanted| wanted.borrow_mut().clear());
            for target in targets {
                pane.prefetch_display_texture(&photos[target], true);
            }
            glib::ControlFlow::Break
        });
        PREFETCH_SOURCE.with(|slot| {
            slot.borrow_mut().replace(source);
        });
    }

    /// The photos the user reaches next by stepping on in `direction`. Loads
    /// of these go on when the next photo is shown; all others end.
    fn want_ahead(&self, direction: i32) -> Vec<PhotoObject> {
        static COUNT: OnceLock<usize> = OnceLock::new();
        let count = *COUNT.get_or_init(|| {
            photos_ahead(std::thread::available_parallelism().map_or(1, usize::from))
        });
        let photos = self.photos.borrow();
        let ahead: Vec<PhotoObject> =
            places_ahead(self.index.get(), direction, photos.len(), count)
                .into_iter()
                .map(|place| photos[place].clone())
                // A share serves one read at a time.
                .filter(|photo| !photo.path().contains("://"))
                .collect();
        let keys = ahead.iter().map(|photo| self.fit_key(photo)).collect();
        PREFETCH_WANTED.with(|wanted| wanted.replace(keys));
        ahead
    }

    /// Load the photos of [`Self::want_ahead`] at once, beside the one the
    /// user waits for. Resting is not needed: held arrow keys never rest.
    fn load_ahead(&self, ahead: &[PhotoObject]) {
        if self.root.is_visible() {
            for photo in ahead {
                self.prefetch_display_texture(photo, false);
            }
        }
    }

    /// The pixels Fit shows of `photo` in this pane.
    fn fit_key(&self, photo: &PhotoObject) -> ViewerRequestKey {
        let (width, height, ..) = viewer_decode_target(&self.root, photo.rotation(), false);
        ViewerRequestKey::new(photo, (width, height))
    }
}

impl ViewerPane {
    /// Develop the RAW the user rests on, which Fit shows from its camera
    /// JPEG: Edit then starts from a finished frame instead of waiting a
    /// second or two for it, and 1:1 shows its pixels at once
    /// ([`Self::render_native_ahead`]). Pressed earlier, they share the work
    /// in progress (`develop::cache`, [`claim_viewer_request`]). Moving to
    /// another photo or closing the viewer stops it. Local files only: a
    /// network one is read whole.
    fn develop_ahead(&self) {
        let photo = self.current_photo().filter(|photo| {
            self.develops_ahead.get()
                && self.root.is_visible()
                && photo.original_readable()
                && !photo.corrupt()
        });
        let settings = photo.as_ref().and_then(|photo| {
            let path = photo.path();
            let raw = crate::image_format::uses(&path, crate::image_format::DecoderKind::Raw);
            (raw && !path.contains("://"))
                .then(|| crate::edit::EditRecipe::decode_for_photo(&photo.edit_recipe(), true))
                .and_then(|recipe| recipe.scene2_settings(true))
                .map(|settings| (PhotoPixels::of(photo), settings))
        });
        let stop = Arc::new(AtomicBool::new(false));
        let started = DEVELOP_AHEAD.with(|slot| {
            let mut slot = slot.borrow_mut();
            let wanted = settings.as_ref().map(|(pixels, _)| pixels);
            if wanted.is_some() && slot.as_ref().map(|(pixels, _)| pixels) == wanted {
                return false;
            }
            let next = wanted.map(|pixels| (pixels.clone(), stop.clone()));
            if let Some((_, previous)) = std::mem::replace(&mut *slot, next) {
                previous.store(true, Ordering::Relaxed);
            }
            true
        });
        let Some((pixels, settings)) = settings.filter(|_| started) else {
            return;
        };
        let pane = self.clone();
        glib::timeout_add_local(DEVELOP_AHEAD_REST, move || {
            if stop.load(Ordering::Relaxed) {
                return glib::ControlFlow::Break;
            }
            if viewer_foreground_pending() {
                return glib::ControlFlow::Continue;
            }
            let (path, stopped) = (pixels.path.clone(), stop.clone());
            let develop = gtk::gio::spawn_blocking(move || {
                // One at a time: a stopped develop first finishes its stage.
                static ONE: Mutex<()> = Mutex::new(());
                let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
                let stopped =
                    || stopped.load(Ordering::Relaxed) || !crate::full_resolution::active();
                if stopped() {
                    return false;
                }
                let begun = std::time::Instant::now();
                let result =
                    crate::develop::camera_image_for(std::path::Path::new(&path), &settings, &stopped);
                viewer_trace(format!(
                    "develop_ahead ok={} elapsed_ms={} uri={}",
                    result.is_ok(),
                    begun.elapsed().as_millis(),
                    viewer_trace_uri(&path),
                ));
                result.is_ok() && !stopped()
            });
            let (pane, pixels, stop) = (pane.clone(), pixels.clone(), stop.clone());
            glib::MainContext::default().spawn_local(async move {
                if develop.await.unwrap_or(false) && !stop.load(Ordering::Relaxed) {
                    pane.render_native_ahead(&pixels);
                }
            });
            glib::ControlFlow::Break
        });
    }

    /// Make every pixel of the photo on screen from its finished develop, so
    /// that 1:1 has them. They go when the photo does.
    fn render_native_ahead(&self, pixels: &PhotoPixels) {
        let photo = self.current_photo().filter(|photo| {
            self.root.is_visible()
                && PhotoPixels::of(photo) == *pixels
                && self.textures.native(photo).is_none()
                && !photo_fits_lightbox(
                    photo,
                    &self.picture,
                    self.picture_viewport.width(),
                    self.picture_viewport.height(),
                    surface_scale(&self.picture_viewport),
                )
        });
        if let Some(photo) = photo {
            let target = viewer_decode_target(&self.root, photo.rotation(), true);
            self.prefetch_texture(ViewerRequestKey::new(&photo, (target.0, target.1)), true);
        }
    }
}

impl ViewerPane {
    /// Decode a neighbor photo into the display cache without touching the visible
    /// picture. Uses the shared decode gate so a burst of prefetches cannot spawn
    /// unbounded full-resolution RAW decodes, and bails out as soon as its cancel
    /// token is set. `at_rest`: the user rests, so it may be one that takes long.
    fn prefetch_display_texture(&self, photo: &PhotoObject, at_rest: bool) {
        if photo.original_readable() {
            self.prefetch_texture(self.fit_key(photo), at_rest);
        }
    }

    fn prefetch_texture(&self, key: ViewerRequestKey, at_rest: bool) {
        if self.is_native() {
            return;
        }
        let textures = self.textures.clone();
        let path = key.pixels.path.clone();
        let (target_width, target_height) = (key.target_width, key.target_height);
        if textures.get(&key).is_some() {
            viewer_trace(format!(
                "cache_hit lane=prefetch uri={}",
                viewer_trace_uri(&path)
            ));
            return;
        }
        let loading = PREFETCH_CANCEL.with(|slot| {
            let leases = slot.borrow();
            let lease = leases
                .iter()
                .find(|lease| lease.key == key && !lease.released.load(Ordering::Acquire));
            if let Some(lease) = lease.filter(|_| at_rest) {
                lease.request.at_rest.store(true, Ordering::Release);
            }
            lease.is_some()
        });
        if loading {
            return;
        }
        let (request, lease, claim) = claim_viewer_request(&key, false);
        if at_rest {
            request.at_rest.store(true, Ordering::Release);
        }
        viewer_trace(format!(
            "request lane=prefetch action={} uri={} variant={}x{}",
            match claim {
                ViewerRequestClaim::New => "new",
                ViewerRequestClaim::JoinedForeground => "join",
                ViewerRequestClaim::PromotedPrefetch => "promote",
            },
            viewer_trace_uri(&path),
            target_width,
            target_height,
        ));
        PREFETCH_CANCEL.with(|slot| slot.borrow_mut().push(lease.clone()));
        if matches!(claim, ViewerRequestClaim::New) {
            start_viewer_request(key, request.clone());
        }
        let cache_path = path.clone();
        let pane = self.clone();

        glib::MainContext::default().spawn_local(async move {
            let result = ViewerResultSlot::wait(request.result.clone()).await;
            if lease.cancelled() {
                viewer_trace(format!(
                    "display_discard lane=prefetch uri={} reason=cancelled",
                    viewer_trace_uri(&cache_path),
                ));
                lease.release();
                return;
            }
            let Ok(result) = result else {
                lease.release();
                return;
            };
            let texture = viewer_result_texture(&result);
            if lease.key.is_native() {
                // Only of the photo on screen: these are 100 MB.
                if pane.current_photo().is_some_and(|photo| lease.key.shows(&photo)) {
                    textures.keep_native(lease.key.pixels.clone(), texture);
                }
            } else if !result.stand_in {
                textures.keep(lease.key.clone(), texture);
            }
            lease.release();
        });
    }
}

fn set_fit_geometry_from_intrinsic(
    picture: &gtk::Picture,
    photo: &PhotoObject,
    root: &gtk::Overlay,
    zoom: f64,
    intrinsic_width: i32,
    intrinsic_height: i32,
) {
    let (native_width, native_height) = presentation_native_dimensions(photo);
    let (width, height) = fitted_picture_dimensions(
        native_width,
        native_height,
        intrinsic_width,
        intrinsic_height,
        root.width(),
        root.height(),
        zoom,
        surface_scale(picture),
    );
    picture.set_size_request(width, height);
}

/// The dimensions the viewer scales from, and whether they came from the
/// catalog. Database dimensions are frequently described in a different
/// orientation than the decoded texture (EXIF rotation applied to the pixels
/// but not to the stored width/height), so the texture's aspect decides which
/// axis is which. Every scale computation in the viewer must agree on this or
/// the slider's 100% mark drifts away from the rendered size.
fn presentation_source_dimensions(
    native_width: i64,
    native_height: i64,
    intrinsic_width: i32,
    intrinsic_height: i32,
    one_to_one: bool,
) -> (f64, f64, bool) {
    let intrinsic_valid = intrinsic_width > 0 && intrinsic_height > 0;
    let native_valid = native_width > 0 && native_height > 0;

    let (mut source_width, mut source_height) = if one_to_one && intrinsic_valid {
        (f64::from(intrinsic_width), f64::from(intrinsic_height))
    } else if native_valid {
        (native_width as f64, native_height as f64)
    } else if intrinsic_valid {
        (f64::from(intrinsic_width), f64::from(intrinsic_height))
    } else {
        (1.0, 1.0)
    };

    if native_valid
        && intrinsic_valid
        && (source_width > source_height) != (intrinsic_width > intrinsic_height)
    {
        std::mem::swap(&mut source_width, &mut source_height);
    }

    (source_width, source_height, native_valid)
}

fn presentation_fit_scale_from_source(
    source_width: f64,
    source_height: f64,
    viewport_width: i32,
    viewport_height: i32,
    surface_scale: f64,
) -> f64 {
    let surface_scale = surface_scale.max(f64::EPSILON);
    let available_width = f64::from((viewport_width - VIEWER_PADDING).max(1)) * surface_scale;
    let available_height = f64::from((viewport_height - VIEWER_PADDING).max(1)) * surface_scale;
    let fit_scale =
        (available_width / source_width.max(1.0)).min(available_height / source_height.max(1.0));
    // Scale is measured in physical display pixels per source pixel. Fit
    // never enlarges the decoded image, and unknown catalog dimensions fall
    // back to the paintable dimensions.
    fit_scale.min(1.0).max(f64::EPSILON)
}

fn presentation_fit_scale(
    photo: &PhotoObject,
    viewport_width: i32,
    viewport_height: i32,
    intrinsic_width: i32,
    intrinsic_height: i32,
    surface_scale: f64,
) -> f64 {
    let (native_width, native_height) = presentation_native_dimensions(photo);
    let (source_width, source_height, _) = presentation_source_dimensions(
        native_width,
        native_height,
        intrinsic_width,
        intrinsic_height,
        false,
    );
    presentation_fit_scale_from_source(
        source_width,
        source_height,
        viewport_width,
        viewport_height,
        surface_scale,
    )
}

/// Return the physical-pixel scale of the GTK surface hosting this widget.
/// Widget::scale_factor() rounds fractional monitor scales, so use the GDK
/// surface value whenever the widget is attached to a native surface.
fn surface_scale<W: IsA<gtk::Widget>>(widget: &W) -> f64 {
    let widget: &gtk::Widget = widget.as_ref();
    widget
        .native()
        .and_then(|native| native.surface())
        .map(|surface| surface.scale())
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or_else(|| f64::from(widget.scale_factor().max(1)))
}

fn presentation_native_dimensions_from_values(
    raw_width: i64,
    raw_height: i64,
    rotation: i32,
    edit_recipe: &str,
) -> (i64, i64) {
    // Preserve "unknown" catalogue dimensions as unknown. The previous
    // max(1) coercion turned a missing 0x0 metadata record into a seemingly
    // valid 1x1 native image. presentation_source_dimensions() would then
    // prefer that bogus 1x1 value over the decoded paintable (for example
    // 4000x3000), collapsing slider geometry to 1x1/2x2 and making the
    // Lightbox jump while zooming.
    if raw_width <= 1 || raw_height <= 1 {
        return (0, 0);
    }

    let (mut width, mut height) = (raw_width as u32, raw_height as u32);
    if matches!(rotation.rem_euclid(360), 90 | 270) {
        std::mem::swap(&mut width, &mut height);
    }
    let recipe = crate::edit::EditRecipe::decode(edit_recipe);
    let (width, height) = crate::edit::render::estimated_output_dimensions(width, height, &recipe);
    (i64::from(width), i64::from(height))
}

fn photo_fits_lightbox(
    photo: &PhotoObject,
    picture: &gtk::Picture,
    viewport_width: i32,
    viewport_height: i32,
    surface_scale: f64,
) -> bool {
    let native = presentation_native_dimensions(photo);
    let known = native.0 > 0 && native.1 > 0;
    let (width, height) = if known {
        (native.0 as f64, native.1 as f64)
    } else {
        let (width, height) = picture_intrinsic_dimensions(picture);
        (f64::from(width), f64::from(height))
    };
    let scale = surface_scale.max(f64::EPSILON);
    let viewport_width = f64::from(viewport_width.max(1)) * scale;
    let viewport_height = f64::from(viewport_height.max(1)) * scale;
    let margin = if known { 1.0 } else { 0.9 };
    width <= viewport_width * margin && height <= viewport_height * margin
}

fn presentation_native_dimensions(photo: &PhotoObject) -> (i64, i64) {
    presentation_native_dimensions_from_values(
        photo.width(),
        photo.height(),
        photo.rotation(),
        &photo.edit_recipe(),
    )
}

#[cfg(test)]
mod presentation_dimension_tests {
    use super::{
        presentation_native_dimensions_from_values, presentation_source_dimensions,
    };

    #[test]
    fn missing_catalog_dimensions_fall_back_to_decoded_texture() {
        let (native_width, native_height) =
            presentation_native_dimensions_from_values(0, 0, 0, "");
        assert_eq!((native_width, native_height), (0, 0));

        let (source_width, source_height, native_valid) =
            presentation_source_dimensions(native_width, native_height, 4000, 3000, false);
        assert!(!native_valid);
        assert_eq!((source_width, source_height), (4000.0, 3000.0));
    }

    #[test]
    fn one_by_one_sentinel_is_not_treated_as_real_photo_size() {
        let (native_width, native_height) =
            presentation_native_dimensions_from_values(1, 1, 0, "");
        assert_eq!((native_width, native_height), (0, 0));
    }
}

fn reset_viewport(viewport: &gtk::ScrolledWindow) {
    let horizontal = viewport.hadjustment();
    let vertical = viewport.vadjustment();
    horizontal.set_value(horizontal.lower());
    vertical.set_value(vertical.lower());
}

/// Scroll position that centres the child in the viewport after its scroll
/// range changed.
///
/// `GtkViewport` publishes its new range before it allocates the child at
/// `-value`, so writing the corrected value from the range-change handler
/// lands in the same layout pass: the child is placed once, at the right
/// offset, and the frame that shows the new geometry already matches it. No
/// deferred correction, so there is nothing to overshoot and settle.
///
/// The value is derived from the new range alone. Carrying the previous
/// centre-relative offset across steps was tried and is wrong for a zoom
/// control: a pan inherited from an earlier gesture persists for the whole
/// drag, and because the offset is only ever re-expressed in whole pixels it
/// unwinds at a fraction of a pixel per step rather than being corrected, so
/// the photo stays visibly off centre long after the pan. Zooming is expected
/// to re-centre; dragging the image afterwards re-pans it.
///
/// With no carried state there is nothing to accumulate, so the only error
/// left is the snap of the scroll origin to an integer logical pixel, at most
/// half a pixel, at any magnification.
/// The content point at the centre of `adjustment`'s page, 0..1 of its
/// range; 0.5 when the content fits.
fn normalised_viewport_center(adjustment: &gtk::Adjustment) -> f64 {
    normalised_center(
        adjustment.value(),
        adjustment.page_size(),
        adjustment.lower(),
        adjustment.upper(),
    )
}

fn normalised_center(value: f64, page_size: f64, lower: f64, upper: f64) -> f64 {
    let range = upper - lower;
    if range <= page_size + 1.0 || range <= 0.0 {
        return 0.5;
    }
    ((value - lower + page_size / 2.0) / range).clamp(0.0, 1.0)
}

/// The scroll value that puts content point `center` (0..1) at the centre
/// of the page, clamped to the scrollable range.
fn value_for_normalised_center(center: f64, page_size: f64, lower: f64, upper: f64) -> f64 {
    let max = (upper - page_size).max(lower);
    (lower + center.clamp(0.0, 1.0) * (upper - lower) - page_size / 2.0).clamp(lower, max)
}

fn set_normalised_viewport_center(adjustment: &gtk::Adjustment, center: f64) {
    let value = value_for_normalised_center(
        center,
        adjustment.page_size(),
        adjustment.lower(),
        adjustment.upper(),
    );
    if (adjustment.value() - value).abs() > 0.5 {
        adjustment.set_value(value);
    }
}

#[cfg(test)]
mod normalised_center_tests {
    use super::*;

    #[test]
    fn viewport_centres_are_normalised_and_round_trip() {
        // Content 4000 wide, page 1000: the middle is 0.5 at value 1500.
        assert_eq!(normalised_center(1500.0, 1000.0, 0.0, 4000.0), 0.5);
        assert_eq!(normalised_center(0.0, 1000.0, 0.0, 4000.0), 0.125);
        assert_eq!(normalised_center(3000.0, 1000.0, 0.0, 4000.0), 0.875);
        // Fitting content has no pan: always the middle.
        assert_eq!(normalised_center(0.0, 1000.0, 0.0, 800.0), 0.5);
        assert_eq!(value_for_normalised_center(0.5, 1000.0, 0.0, 4000.0), 1500.0);
        // Clamped to the scrollable range at both ends.
        assert_eq!(value_for_normalised_center(0.0, 1000.0, 0.0, 4000.0), 0.0);
        assert_eq!(value_for_normalised_center(1.0, 1000.0, 0.0, 4000.0), 3000.0);
        // The same normalised point in a photo of another size.
        let center = normalised_center(500.0, 1000.0, 0.0, 4000.0);
        assert_eq!(value_for_normalised_center(center, 1000.0, 0.0, 8000.0), 1500.0);
    }
}

fn centered_scroll_value(upper: f64, page_size: f64, lower: f64) -> f64 {
    let max_scroll = upper - page_size;
    if max_scroll <= lower {
        return lower;
    }
    // Ties are broken to even. An odd overflow puts the exact centre on x.5,
    // and rounding halves away from zero would bias every step the same way.
    (upper * 0.5 - page_size * 0.5)
        .round_ties_even()
        .clamp(lower, max_scroll)
}

fn zoom_axis_origin(content_size: f64, page_size: f64) -> f64 {
    ((page_size - content_size) * 0.5).max(0.0)
}

fn zoom_axis_value_at_pointer(
    old_content_size: f64,
    new_content_size: f64,
    old_value: f64,
    old_lower: f64,
    old_page_size: f64,
    new_lower: f64,
    new_page_size: f64,
    pointer: f64,
) -> f64 {
    let old_size = old_content_size.max(1.0);
    let source_at_pointer = (old_value - old_lower + pointer
        - zoom_axis_origin(old_size, old_page_size))
        .clamp(0.0, old_size);
    let source_fraction = source_at_pointer / old_size;
    let new_size = new_content_size.max(1.0);
    let wanted = new_lower
        + source_fraction * new_size
        + zoom_axis_origin(new_size, new_page_size)
        - pointer;
    wanted.clamp(new_lower, (new_lower + new_size - new_page_size).max(new_lower))
}

fn capture_viewport_zoom_anchor(
    picture: &gtk::Picture,
    viewport: &gtk::ScrolledWindow,
    pointer: Option<(f64, f64)>,
) -> ViewportZoomAnchor {
    let (requested_width, requested_height) = picture.size_request();
    let old_width = if requested_width > 0 { requested_width } else { picture.width() };
    let old_height = if requested_height > 0 { requested_height } else { picture.height() };
    let (pointer_x, pointer_y) = pointer.unwrap_or_else(|| {
        (
            viewport.width().max(1) as f64 * 0.5,
            viewport.height().max(1) as f64 * 0.5,
        )
    });
    let horizontal = viewport.hadjustment();
    let vertical = viewport.vadjustment();
    ViewportZoomAnchor {
        old_width: old_width.max(1),
        old_height: old_height.max(1),
        old_h_value: horizontal.value(),
        old_v_value: vertical.value(),
        old_h_lower: horizontal.lower(),
        old_v_lower: vertical.lower(),
        old_h_page: horizontal.page_size(),
        old_v_page: vertical.page_size(),
        pointer_x,
        pointer_y,
    }
}

fn apply_viewport_zoom_anchor(
    picture: &gtk::Picture,
    viewport: &gtk::ScrolledWindow,
    anchor: ViewportZoomAnchor,
) {
    let (new_width, new_height) = picture.size_request();
    let horizontal = viewport.hadjustment();
    let vertical = viewport.vadjustment();
    let h_value = zoom_axis_value_at_pointer(
        f64::from(anchor.old_width),
        f64::from(new_width.max(1)),
        anchor.old_h_value,
        anchor.old_h_lower,
        anchor.old_h_page,
        horizontal.lower(),
        horizontal.page_size(),
        anchor.pointer_x,
    );
    let v_value = zoom_axis_value_at_pointer(
        f64::from(anchor.old_height),
        f64::from(new_height.max(1)),
        anchor.old_v_value,
        anchor.old_v_lower,
        anchor.old_v_page,
        vertical.lower(),
        vertical.page_size(),
        anchor.pointer_y,
    );
    horizontal.set_value(h_value);
    vertical.set_value(v_value);
    zoom_trace(format!(
        "pointer_anchor pointer=({:.1},{:.1}) from={}x{} to={}x{} scroll=({:.1},{:.1})",
        anchor.pointer_x,
        anchor.pointer_y,
        anchor.old_width,
        anchor.old_height,
        new_width,
        new_height,
        horizontal.value(),
        vertical.value(),
    ));
}

/// Install explicit picture geometry and its matching centered scroll ranges before
/// GTK allocates the GtkViewport child. The viewport configures adjustments
/// during allocation, but its `changed` handlers run after it places the
/// child; centering only from that handler leaves stale child bounds until a
/// later adjustment write (such as the first drag) queues another allocation.
fn fit_centered_picture(
    picture: &gtk::Picture,
    viewport: &gtk::ScrolledWindow,
    photos: &[PhotoObject],
    index: usize,
    viewport_width: i32,
    viewport_height: i32,
    zoom: f64,
    source: &str,
) {
    fit_picture(
        picture,
        photos,
        index,
        viewport_width,
        viewport_height,
        zoom,
        source,
    );
    let (picture_width, picture_height) = picture.size_request();
    prime_viewport_for_picture_size(viewport, picture_width, picture_height);
}

/// Wire one viewport axis to the centring rule above. GtkViewport can emit
/// `changed` after it places its child during allocation, so this handler
/// centres range changes only after that placement. Geometry-writing paths
/// prime the new range before their queued allocation instead.
fn prime_viewport_for_picture_size(
    viewport: &gtk::ScrolledWindow,
    picture_width: i32,
    picture_height: i32,
) {
    fn prime_axis(adjustment: &gtk::Adjustment, content_size: i32) {
        let page_size = adjustment.page_size();
        if page_size <= 0.0 {
            return;
        }

        let lower = adjustment.lower();
        let upper = f64::from(content_size.max(1)).max(page_size + lower);
        let value = centered_scroll_value(upper, page_size, lower);

        let range_changed = (adjustment.upper() - upper).abs() > 0.5
            || (adjustment.page_size() - page_size).abs() > f64::EPSILON;
        if range_changed {
            adjustment.configure(
                value,
                lower,
                upper,
                adjustment.step_increment(),
                adjustment.page_increment(),
                page_size,
            );
        } else if (adjustment.value() - value).abs() > 0.5 {
            adjustment.set_value(value);
        }
    }

    prime_axis(&viewport.hadjustment(), picture_width);
    prime_axis(&viewport.vadjustment(), picture_height);
}

fn install_viewport_anchor(adjustment: &gtk::Adjustment) {
    adjustment.connect_changed(move |adjustment| {
        zoom_trace(format!(
            "adjustment_changed before value={:.1} lower={:.1} upper={:.1} page={:.1} step={:.1} page_inc={:.1}",
            adjustment.value(),
            adjustment.lower(),
            adjustment.upper(),
            adjustment.page_size(),
            adjustment.step_increment(),
            adjustment.page_increment(),
        ));
        let value = centered_scroll_value(
            adjustment.upper(),
            adjustment.page_size(),
            adjustment.lower(),
        );
        if (adjustment.value() - value).abs() > f64::EPSILON {
            adjustment.set_value(value);
        }
        zoom_trace(format!(
            "viewport_anchor value={:.1} upper={:.1} page={:.1} target={:.1}",
            adjustment.value(),
            adjustment.upper(),
            adjustment.page_size(),
            value
        ));
        // GtkViewport measures, updates the range, then allocates the child at
        // -value in the same pass, so the child is only ever placed once.
    });
}

fn picture_intrinsic_dimensions(picture: &gtk::Picture) -> (i32, i32) {
    let Some(paintable) = picture.paintable() else {
        return (0, 0);
    };
    (paintable.intrinsic_width(), paintable.intrinsic_height())
}

fn viewer_decode_target(
    root: &gtk::Overlay,
    rotation: i32,
    one_to_one: bool,
) -> (u32, u32, i32, i32, i32, bool) {
    let allocated_width = root.width() - VIEWER_PADDING;
    let allocated_height = root.height() - VIEWER_PADDING;
    let fallback = allocated_width <= 0 || allocated_height <= 0;
    let (logical_width, logical_height) = if fallback {
        // A hidden overlay normally retains its window allocation. This only
        // applies on the very first frame before GTK has allocated the window.
        (1024, 768)
    } else {
        (allocated_width, allocated_height)
    };
    let scale_factor = root.scale_factor().max(1);
    // RAW catalog dimensions are frequently absent and can describe the
    // sensor rather than its embedded display preview. Use an unbounded 1:1
    // request and let decode_for_viewer clamp it to the actual source it
    // discovers. Falling back to the viewport made 1:1 indistinguishable
    // from fit-to-window for DNG and many NEF files.
    let mut target_width = if one_to_one {
        u32::MAX
    } else {
        (logical_width as u32).saturating_mul(scale_factor as u32)
    };
    let mut target_height = if one_to_one {
        u32::MAX
    } else {
        (logical_height as u32).saturating_mul(scale_factor as u32)
    };
    // decode_for_viewer applies EXIF orientation; user rotation happens in
    // this module afterward, so swap its input bounds for a quarter-turn.
    if matches!(rotation.rem_euclid(360), 90 | 270) {
        std::mem::swap(&mut target_width, &mut target_height);
    }
    (
        target_width.max(1),
        target_height.max(1),
        logical_width,
        logical_height,
        scale_factor,
        fallback,
    )
}

fn viewer_zoom_decode_target(root: &gtk::Overlay, rotation: i32, zoom: f64) -> (u32, u32) {
    let (base_width, base_height, _, _, _, _) = viewer_decode_target(root, rotation, false);
    let zoom = zoom.max(1.0);
    let scale = |value: u32| (f64::from(value) * zoom).round().clamp(1.0, u32::MAX as f64) as u32;
    (scale(base_width), scale(base_height))
}

/// The viewer worker's cancellation and its `stage=` trace lines.
struct ViewerRenderTrace<'a, C: Fn() -> bool> {
    cancelled: &'a C,
    rotation: i32,
    uri: String,
}

impl<C: Fn() -> bool> crate::edit::render::RenderObserver for ViewerRenderTrace<'_, C> {
    fn cancelled(&self) -> bool {
        (self.cancelled)()
    }

    fn stage_done(
        &mut self,
        stage: crate::edit::render::RenderStage,
        elapsed: std::time::Duration,
        (width, height): (u32, u32),
    ) {
        use crate::edit::render::RenderStage;
        let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
        let uri = &self.uri;
        match stage {
            RenderStage::LibraryRotation => viewer_trace(format!(
                "stage=library_rotation elapsed_ms={elapsed_ms:.3} size={width}x{height} rotation={} uri={uri}",
                self.rotation,
            )),
            RenderStage::Geometry => viewer_trace(format!(
                "stage=geometry elapsed_ms={elapsed_ms:.3} size={width}x{height} uri={uri}"
            )),
            RenderStage::Fit => viewer_trace(format!(
                "stage=fit elapsed_ms={elapsed_ms:.3} size={width}x{height} uri={uri}"
            )),
            RenderStage::Tone => viewer_trace(format!(
                "stage=tone elapsed_ms={elapsed_ms:.3} size={width}x{height} uri={uri}"
            )),
            RenderStage::Overlays => viewer_trace(format!(
                "stage=overlays elapsed_ms={elapsed_ms:.3} size={width}x{height} uri={uri}"
            )),
        }
    }
}

fn fit_picture(
    picture: &gtk::Picture,
    photos: &[PhotoObject],
    index: usize,
    viewport_width: i32,
    viewport_height: i32,
    zoom: f64,
    source: &str,
) {
    let Some(photo) = photos.get(index) else {
        return;
    };

    if viewport_width <= 0 || viewport_height <= 0 {
        return;
    }

    let paintable = picture.paintable();
    let intrinsic_width = paintable
        .as_ref()
        .map(gtk::gdk::Paintable::intrinsic_width)
        .unwrap_or(0);
    let intrinsic_height = paintable
        .as_ref()
        .map(gtk::gdk::Paintable::intrinsic_height)
        .unwrap_or(0);
    let (native_width, native_height) = presentation_native_dimensions(photo);
    let (fitted_width, fitted_height) = fitted_picture_dimensions(
        native_width,
        native_height,
        intrinsic_width,
        intrinsic_height,
        viewport_width,
        viewport_height,
        zoom,
        surface_scale(picture),
    );
    if zoom == 0.0 {
        zoom_trace(format!(
            "fit_mode source={source} viewport={}x{} picture_req={:?} alloc={}x{} intrinsic={}x{} target={}x{}",
            viewport_width,
            viewport_height,
            picture.size_request(),
            picture.width(),
            picture.height(),
            intrinsic_width,
            intrinsic_height,
            fitted_width,
            fitted_height,
        ));
        picture.set_can_shrink(true);
        picture.set_hexpand(false);
        picture.set_vexpand(false);
        picture.set_halign(gtk::Align::Center);
        picture.set_valign(gtk::Align::Center);
        if picture.size_request() != (fitted_width, fitted_height) {
            picture.set_size_request(fitted_width, fitted_height);
        }
        return;
    }

    // Explicit zoom/1:1 presentation may overflow the viewport. Do not
    // centre an overflowing GtkPicture with widget alignment *and* centre it
    // again with the ScrolledWindow adjustments: those are two competing
    // origins and rapid slider updates make the child visibly oscillate.
    //
    // Axes that still fit may use normal GTK centring. Overflowing axes are
    // anchored at Start and the adjustment is the single owner of centring.
    picture.set_hexpand(false);
    picture.set_vexpand(false);

    picture.set_halign(if fitted_width > viewport_width {
        gtk::Align::Start
    } else {
        gtk::Align::Center
    });
    picture.set_valign(if fitted_height > viewport_height {
        gtk::Align::Start
    } else {
        gtk::Align::Center
    });

    // A zoom control sitting at one of its stops still reports a value on every
    // tick, and GTK re-queues a layout for any set_size_request even when the
    // request is unchanged. Re-laying out the same geometry makes the picture
    // re-rasterise at the device scale, which flickers for as long as the
    // control is held still, so an already-correct size is left alone.
    let already_applied = picture.size_request() == (fitted_width, fitted_height);

    if std::env::var_os("PICASA_TRACE").is_some() {
        zoom_trace(format!(
            "fit_picture source={source} index={} zoom={zoom:.5} viewport={}x{} intrinsic={}x{} native={}x{} target={}x{} current_alloc={}x{} applied={}",
            index,
            viewport_width,
            viewport_height,
            intrinsic_width,
            intrinsic_height,
            native_width,
            native_height,
            fitted_width,
            fitted_height,
            picture.width(),
            picture.height(),
            !already_applied,
        ));
    }
    if !already_applied {
        zoom_trace(format!(
            "size_request_write source={source} from={:?} to={}x{} alloc={}x{}",
            picture.size_request(),
            fitted_width,
            fitted_height,
            picture.width(),
            picture.height(),
        ));
        picture.set_size_request(fitted_width, fitted_height);
    } else {
        zoom_trace(format!(
            "size_request_skip source={source} request={:?} alloc={}x{}",
            picture.size_request(),
            picture.width(),
            picture.height(),
        ));
    }
}

fn fitted_picture_dimensions(
    native_width: i64,
    native_height: i64,
    intrinsic_width: i32,
    intrinsic_height: i32,
    viewport_width: i32,
    viewport_height: i32,
    zoom: f64,
    surface_scale: f64,
) -> (i32, i32) {
    let (source_width, source_height, _) = presentation_source_dimensions(
        native_width,
        native_height,
        intrinsic_width,
        intrinsic_height,
        zoom < 0.0,
    );
    let fit_scale = presentation_fit_scale_from_source(
        source_width,
        source_height,
        viewport_width,
        viewport_height,
        surface_scale,
    );
    // Zoom scale is physical display pixels per source pixel. Convert to GTK
    // logical dimensions only after choosing the physical scale so 1:1 stays
    // one source pixel per physical display pixel on HiDPI and fractional
    // scale surfaces. Fit and slider zoom remain relative to the same scale.
    let physical_scale = if zoom < 0.0 {
        1.0
    } else if zoom == 0.0 {
        fit_scale
    } else {
        fit_scale * zoom
    };
    let logical_scale = physical_scale / surface_scale.max(f64::EPSILON);

    (
        (source_width * logical_scale).round().max(1.0) as i32,
        (source_height * logical_scale).round().max(1.0) as i32,
    )
}
