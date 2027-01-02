/// How long the window must keep its size before the photo is decoded for it.
const RESIZE_SETTLE_MS: u64 = 150;

/// Told whether the photo could be decoded, once that is known.
type DecodedHandler = Rc<dyn Fn(bool)>;

/// **Showing a photo** (candidate 137): the pane's current photo, from the
/// textures it keeps, a decode, or the offline preview. Whatever happens, the
/// newest show ends in [`ViewerPane::settle`]; an older one ends silently.
impl ViewerPane {
    /// The next photo starts clean: at Fit, without the last one's 1:1.
    fn leave_photo(&self) {
        self.clip.show(self.current_photo());
        self.reset_zoom();
        self.textures.drop_native();
        // A pending zoom render belongs to the photo that just left. It
        // checks identity before applying, so the new one may start its own.
        self.native_quality_pending.set(false);
    }

    /// Show a photo the pane did not show before, at once when its picture
    /// is still kept. Returns the load generation of this show.
    fn show_new(&self, keep_geometry: bool, decoded: Option<DecodedHandler>) -> u64 {
        let kept = self.current_photo().is_some_and(|photo| {
            restore_fit_texture(&self.picture, &photo, &self.root, &self.textures)
        });
        self.show(kept, keep_geometry || kept, decoded)
    }

    /// Decode the photo again: its edit, turn, file or size on screen changed.
    fn show_again(&self, keep_geometry: bool) {
        if self.root.is_visible() && self.current_photo().is_some() {
            self.show(false, keep_geometry, None);
            if !self.is_native() {
                self.develop_ahead();
            }
        }
    }

    /// The viewer goes away or keeps its last frame: nothing that is still
    /// running for this pane may change what it shows.
    fn stop_work(&self) {
        self.clip.stop();
        self.opening.skip();
        cancel_lightbox_prefetch();
        // Not stopped here: the editor may be taking this photo over. It
        // ends by itself once nothing is open.
        DEVELOP_AHEAD.with(|slot| slot.borrow_mut().take());
        crate::thumbnail::release_viewer_full_decode(self.id);
        self.load_generation
            .set(self.load_generation.get().wrapping_add(1));
        self.loading.set(false);
        if let Some(active) = self.decode_cancel.borrow_mut().take() {
            active.cancel();
        }
        self.cancel_zoom_render();
        self.native_quality_pending.set(false);
    }

    fn is_current(&self, generation: u64) -> bool {
        self.load_generation.get() == generation
    }

    /// The newest show is over: the photo is up, or cannot be.
    fn settle(&self) {
        self.loading.set(false);
        let settled = self.settled.borrow().clone();
        if let Some(settled) = settled {
            settled();
        }
        if self.outgrown() {
            self.resized();
        }
    }

    fn clear_picture(&self) {
        self.picture.set_paintable(gtk::gdk::Paintable::NONE);
        self.picture.set_filename(Option::<&str>::None);
        self.picture.set_size_request(1, 1);
    }

    /// `kept`: the picture already shows this photo. `keep_geometry`: new
    /// pixels go where the old ones are, at the same size and scroll place.
    fn show(&self, kept: bool, keep_geometry: bool, decoded: Option<DecodedHandler>) -> u64 {
        let started = Instant::now();
        let generation = self.load_generation.get().wrapping_add(1);
        self.load_generation.set(generation);
        crate::photo_loading::set_active(&self.raw_loading_spinner, false);
        // Only the opening itself asks to hear about the decode. Any other
        // photo, or the same one anew, is not what the animation shows.
        if decoded.is_none() {
            self.opening.skip();
        }
        let Some(photo) = self.current_photo() else {
            return generation;
        };
        self.loading.set(true);
        let tell_decoded = move |result: bool| {
            if let Some(decoded) = &decoded {
                decoded(result);
            }
        };

        // Decode a display-quality image off the GTK thread. Never display a
        // thumbnail for online photos; keep the previous full-size image during
        // navigation and show a neutral backdrop on initial open.
        let path = photo.path();
        let uri = viewer_trace_uri(&path);
        if png_uses_theme_background(&path) {
            // PNG alpha should reveal the active theme's photo surface, not the
            // lightbox's black/dark backdrop. Every bundled theme already owns
            // this class, so the matte follows theme changes without duplicating
            // palette values in the viewer.
            self.picture.add_css_class("photo-grid");
        } else {
            self.picture.remove_css_class("photo-grid");
        }
        viewer_trace(format!(
            "show_photo_request generation={generation} index={} uri={uri}",
            self.index.get(),
        ));
        if let Some(previous) = self.decode_cancel.borrow_mut().take() {
            previous.cancel();
        }
        // Before any early return (kept, offline, corrupt): pixels retained
        // for the previous photo must not outlive the navigation.
        set_viewer_retain_front(self.id, &PhotoPixels::of(&photo), None);
        self.offline.track(&photo);
        self.offline.retry_requested.set(false);

        let corrupt = photo.original_readable() && photo.corrupt();
        if corrupt || kept || !photo.original_readable() {
            cancel_lightbox_prefetch_except(None);
            viewer_foreground_set(self.id, 0);
        }
        if corrupt {
            self.clear_picture();
            self.offline.corrupt();
            tell_decoded(false);
            self.settle();
            return generation;
        }
        if photo.original_readable() {
            // Do not carry a different photo's offline thumbnail into an online
            // load. A kept picture has already replaced it.
            if self.offline.unavailable_shown() && !kept {
                self.clear_picture();
            }
            self.offline.online();
        } else {
            self.offline.cached(&photo, !kept);
            if !kept {
                self.show_offline_preview(photo, generation, true);
                tell_decoded(false);
                return generation;
            }
        }
        if kept {
            viewer_trace(format!("cache_hit lane=foreground uri={uri}"));
            viewer_trace(format!(
                "display_done lane=foreground source=texture_cache navigation_ms={} uri={uri}",
                started.elapsed().as_millis(),
            ));
            tell_decoded(true);
            self.settle();
            return generation;
        }

        let (target_width, target_height, ..) =
            viewer_decode_target(&self.root, photo.rotation(), self.is_native());
        let key = ViewerRequestKey::new(&photo, (target_width, target_height));
        // Keep a matching prefetch alive: the foreground lease below promotes it.
        // Other speculative requests lose their leases before they can occupy a
        // decode slot ahead of the selected image.
        cancel_lightbox_prefetch_except(Some(&key));
        viewer_foreground_set(self.id, generation);
        let (request, lease, claim) = claim_viewer_request(&key, true);
        // A promoted prefetch keeps its id, so it may publish once it finishes.
        set_viewer_retain_front(self.id, &key.pixels, Some(request.id));
        viewer_trace(format!(
            "request lane=foreground action={} uri={uri} variant={target_width}x{target_height}",
            match claim {
                ViewerRequestClaim::New => "new",
                ViewerRequestClaim::JoinedForeground => "join",
                ViewerRequestClaim::PromotedPrefetch => "promote",
            },
        ));
        if matches!(claim, ViewerRequestClaim::New) {
            start_viewer_request(key, request.clone());
        }
        self.decode_cancel.replace(Some(lease.clone()));

        let raw = crate::image_format::uses(path.as_str(), crate::image_format::DecoderKind::Raw);
        if raw {
            // Not at once: a quick load must not flash a spinner while stepping.
            let pane = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(200), move || {
                if pane.loading.get() && pane.is_current(generation) && pane.root.is_visible() {
                    // Above the opening animation's picture, added after it.
                    pane.raw_loading_spinner
                        .insert_before(&pane.root, None::<&gtk::Widget>);
                    crate::photo_loading::set_active(&pane.raw_loading_spinner, true);
                }
            });
        }

        let pane = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let wait_started = Instant::now();
            let result = ViewerResultSlot::wait(request.result.clone()).await;
            viewer_trace(format!(
                "result_wait lane=foreground elapsed_ms={:.3} uri={uri}",
                wait_started.elapsed().as_secs_f64() * 1000.0,
            ));
            viewer_foreground_finish(pane.id, generation);
            if !pane.is_current(generation) {
                viewer_trace(format!(
                    "display_discard lane=foreground uri={uri} reason=stale"
                ));
                lease.release();
                return;
            }
            crate::photo_loading::set_active(&pane.raw_loading_spinner, false);
            let file_changed = photo.mtime() != lease.key.pixels.mtime
                || photo.size_bytes() != lease.key.pixels.size_bytes;
            if lease.cancelled() || file_changed {
                viewer_trace(format!(
                    "display_discard lane=foreground uri={uri} reason=changed"
                ));
                pane.settle();
            } else if let Ok(result) = result {
                pane.show_decoded(&photo, &lease.key, &result, keep_geometry, &tell_decoded);
                viewer_trace(format!(
                    "display_done lane=foreground source=decode navigation_ms={} uri={uri}",
                    started.elapsed().as_millis(),
                ));
                pane.settle();
            } else {
                pane.show_offline_preview(photo, generation, false);
                tell_decoded(false);
            }
            lease.release();
        });
        generation
    }

    fn show_decoded(
        &self,
        photo: &PhotoObject,
        key: &ViewerRequestKey,
        result: &ViewerDecodeResult,
        keep_geometry: bool,
        tell_decoded: &dyn Fn(bool),
    ) {
        let started = Instant::now();
        let texture = viewer_result_texture(result);
        // Never overwrite PhotoObject's source dimensions with the
        // dimensions of a display-sized viewer decode. The original
        // dimensions are what 1:1 mode needs to request native pixels.
        if key.is_native() {
            self.textures
                .keep_native(key.pixels.clone(), texture.clone());
        } else if result.stand_in {
            self.show_again_with_colours(photo);
        } else {
            self.textures.keep(key.clone(), texture.clone());
        }
        // 1:1 was left while its pixels were decoded: Fit has its own.
        let left_native = key.is_native()
            && self.zoom.get() == ViewerZoom::Fit
            && restore_fit_texture(&self.picture, photo, &self.root, &self.textures);
        if !left_native {
            self.picture.set_paintable(Some(&texture));
        }
        tell_decoded(true);
        viewer_trace(format!(
            "display_apply elapsed_ms={} size={}x{} uri={}",
            started.elapsed().as_millis(),
            result.width,
            result.height,
            viewer_trace_uri(&key.pixels.path),
        ));

        if self.is_native() {
            self.picture.set_can_shrink(true);
            if keep_geometry {
                // A recipe-only refresh swaps pixels in place: centring here
                // used to lose a 1:1 pan after pasted effects.
                self.picture.queue_draw();
                return;
            }
            self.fit(photo, -1.0, "one-to-one-decode");
            if let Some(anchor) = self.pending_one_to_one_anchor.take() {
                apply_viewport_zoom_anchor(&self.picture, &self.picture_viewport, anchor);
            }
            self.picture.queue_resize();
            self.picture_viewport.queue_resize();
            trace_lightbox_after_paint(
                &self.root,
                &self.picture,
                &self.picture_viewport,
                "one_to_one_settled_decode",
                None,
            );
            return;
        }
        if !keep_geometry {
            self.fit(photo, self.layout_zoom(), "navigate");
        }
        // These are Fit's pixels; a zoom needs more.
        self.ensure_zoom_texture(photo);
    }

    /// Show an edited RAW again once its small develop is stored, unless the
    /// user has gone on by then.
    fn show_again_with_colours(&self, photo: &PhotoObject) {
        let (pane, photo) = (self.clone(), photo.clone());
        let generation = self.load_generation.get();
        glib::timeout_add_local(Duration::from_millis(250), move || {
            if !pane.is_current(generation) || !pane.root.is_visible() {
                return glib::ControlFlow::Break;
            }
            let ready = crate::thumbnail::recolour_is_ready(
                &photo.path(),
                photo.mtime(),
                photo.size_bytes(),
                &photo.edit_recipe(),
            );
            if ready {
                pane.show_again(true);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    /// Lay the photo out; `zoom` as [`ViewerZoom::layout`] gives it. 1:1 is
    /// also centred.
    fn fit(&self, photo: &PhotoObject, zoom: f64, source: &str) {
        let photos = std::slice::from_ref(photo);
        let (width, height) = (self.root.width(), self.root.height());
        if zoom < 0.0 {
            fit_centered_picture(
                &self.picture,
                &self.picture_viewport,
                photos,
                0,
                width,
                height,
                zoom,
                source,
            );
        } else {
            fit_picture(&self.picture, photos, 0, width, height, zoom, source);
        }
    }

    /// The pane has another size or surface scale. Once it rests, get the
    /// pixels that size needs; until then GTK scales the ones on screen.
    fn resized(&self) {
        let turn = self.resize_debounce.get().wrapping_add(1);
        self.resize_debounce.set(turn);
        let generation = self.load_generation.get();
        let pane = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(RESIZE_SETTLE_MS), move || {
            // A photo still loading is looked at again when it settles; a
            // newer show already used the new size.
            if pane.resize_debounce.get() != turn
                || !pane.is_current(generation)
                || !pane.root.is_visible()
                || pane.loading.get()
            {
                return;
            }
            let Some(photo) = pane.current_photo() else {
                return;
            };
            pane.ensure_zoom_texture(&photo);
            if pane.outgrown()
                && !restore_fit_texture(&pane.picture, &photo, &pane.root, &pane.textures)
            {
                pane.show_again(false);
            }
        });
    }

    /// At Fit, whether the pane has room for more of the photo's pixels than
    /// were asked for. A decode that gave fewer is not asked for again.
    fn outgrown(&self) -> bool {
        let Some(photo) = self
            .current_photo()
            .filter(|photo| photo.original_readable() && !photo.corrupt())
        else {
            return false;
        };
        let (width, height, ..) = viewer_decode_target(&self.root, photo.rotation(), false);
        let asked = self
            .decode_cancel
            .borrow()
            .as_ref()
            .map(|lease| (lease.key.target_width, lease.key.target_height));
        let (shown_width, shown_height) = picture_intrinsic_dimensions(&self.picture);
        let (native_width, native_height) = presentation_native_dimensions(&photo);
        let (room_width, room_height) = if matches!(photo.rotation().rem_euclid(360), 90 | 270) {
            (height, width)
        } else {
            (width, height)
        };
        self.zoom.get() == ViewerZoom::Fit
            && asked != Some((width, height))
            && shown_width > 1
            && shown_height > 1
            && i64::from(shown_width.max(shown_height)) < native_width.max(native_height)
            && f64::from(room_width) > f64::from(shown_width) * 1.001
            && f64::from(room_height) > f64::from(shown_height) * 1.001
    }

    /// For a photo known to be offline, or after a failed decode. All file
    /// probes and cached JPEG decoding run on a worker; this never generates
    /// cache entries or reads an original already known to be offline.
    fn show_offline_preview(&self, photo: PhotoObject, generation: u64, known_offline: bool) {
        self.clear_picture();
        if known_offline {
            self.offline.cached(&photo, true);
        }
        let expected_availability_revision = self.offline.availability_revision.get();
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
        let pane = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let result = gio::spawn_blocking(move || {
                if !known_offline && crate::source::file_available(&path) {
                    return None;
                }
                Some(load_cached_lightbox_preview(&request))
            })
            .await;
            if !pane.is_current(generation) || !pane.root.is_visible() {
                return;
            }
            apply_offline_preview_result(
                &pane.picture,
                &photo,
                &pane.root,
                pane.layout_zoom(),
                &pane.offline,
                known_offline,
                expected_availability_revision,
                result.unwrap_or_else(|_| known_offline.then_some(None)),
            );
            pane.settle();
        });
    }
}

/// **Viewer steps**: moving to another photo, by wheel, keys, the photostrip
/// or because the shown one left the collection. A handle; clones share it.
#[derive(Clone)]
struct ViewerSteps {
    pane: ViewerPane,
    photo_changed: PhotoChangedHandler,
    /// False while a photo stepped to with the keys loads.
    key_navigation_ready: Rc<Cell<bool>>,
    wheel: Rc<RefCell<WheelNavigationState>>,
}

impl ViewerSteps {
    fn new(pane: &ViewerPane) -> Self {
        let steps = Self {
            pane: pane.clone(),
            photo_changed: Rc::default(),
            key_navigation_ready: Rc::new(Cell::new(true)),
            wheel: Rc::default(),
        };
        let on_settled = steps.clone();
        pane.settled
            .replace(Some(Rc::new(move || on_settled.settled())));
        steps
    }

    /// Accept keys and wheel afresh, with no step waiting.
    fn reset(&self) {
        self.key_navigation_ready.set(true);
        self.wheel.borrow_mut().cancel();
    }

    /// The photo is up: the keys work again, and wheel steps made meanwhile
    /// are taken in one go.
    fn settled(&self) {
        self.key_navigation_ready.set(true);
        let current = self.pane.index.get();
        let waiting = self.wheel.borrow_mut().take_pending_target();
        if let Some(target) = waiting.filter(|&target| target != current) {
            let direction = if target < current { -1 } else { 1 };
            self.wheel_to("wheel_coalesced", target, direction);
        }
    }

    fn show(&self, next: usize, direction: i32) {
        self.pane.index.set(next);
        self.pane.leave_photo();
        notify_photo_changed(&self.photo_changed, &self.pane.photos.borrow(), next);
        // Before the photo is shown, which drops every load not wanted.
        let ahead = self.pane.want_ahead(direction);
        self.pane.show_new(false, None);
        self.pane.prefetch_neighbours(direction);
        self.pane.load_ahead(&ahead);
    }

    fn wheel_to(&self, source: &str, next: usize, direction: i32) {
        viewer_trace(format!(
            "navigation_dispatch source={source} from_index={} to_index={next} direction={direction}",
            self.pane.index.get(),
        ));
        // The wheel waits for its own photo. If it takes over from an arrow
        // key, the keys work again at once.
        self.key_navigation_ready.set(true);
        self.wheel.borrow_mut().begin(direction);
        self.show(next, direction);
    }

    fn keys_to(&self, next: usize) {
        let direction = if next < self.pane.index.get() { -1 } else { 1 };
        self.wheel.borrow_mut().cancel();
        self.key_navigation_ready.set(false);
        self.show(next, direction);
    }

    fn wheel_turned(&self, dy: f64) {
        viewer_trace(format!("wheel_event dy={dy}"));
        let len = self.pane.photos.borrow().len();
        if len == 0 {
            return;
        }
        let direction = if dy < 0.0 { -1 } else { 1 };
        let current = self.pane.index.get();
        let active = self.wheel.borrow().active_direction;
        if active == direction {
            let queued = self.wheel.borrow_mut().queue_step(current, direction, len);
            if let Some(target) = queued {
                viewer_trace(format!(
                    "wheel_accumulate current_index={current} target_index={target} direction={direction}"
                ));
            }
            return;
        }
        // Turning back drops the steps still waiting.
        self.wheel.borrow_mut().cancel();
        let next = navigation_step(current, direction, len);
        if next != current {
            self.wheel_to(
                if active == 0 {
                    "wheel"
                } else {
                    "wheel_reversal"
                },
                next,
                direction,
            );
        }
    }
}
