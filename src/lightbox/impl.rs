impl Lightbox {
    pub fn new() -> Self {
        let root = gtk::Overlay::new();
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_halign(gtk::Align::Fill);
        root.set_valign(gtk::Align::Fill);
        root.set_focusable(true);
        root.set_can_target(true);
        root.set_visible(false);
        root.add_css_class("lightbox-view");

        let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
        backdrop.set_hexpand(true);
        backdrop.set_vexpand(true);
        backdrop.set_can_target(true);
        backdrop.add_css_class("lightbox-backdrop");
        root.set_child(Some(&backdrop));

        let photos = Rc::new(RefCell::new(Vec::<PhotoObject>::new()));
        let index = Rc::new(Cell::new(0usize));
        let pane = ViewerPane::new(
            &root,
            &backdrop,
            photos.clone(),
            index.clone(),
        );
        pane.clip.connect_frame({
            let pane = pane.clone();
            move |frame| pane.frame_clip(frame)
        });
        // Full-resolution buffers (the developed RAW frame, native and
        // zoomed textures) live only while the viewer shows a photo
        // (`crate::full_resolution`); every close path hides the root.
        {
            let full_resolution: Rc<RefCell<Option<crate::full_resolution::FullResolutionUse>>> =
                Rc::default();
            let textures = pane.textures.clone();
            root.connect_notify_local(Some("visible"), move |root, _| {
                if root.is_visible() {
                    full_resolution
                        .borrow_mut()
                        .get_or_insert_with(crate::full_resolution::FullResolutionUse::acquire);
                    return;
                }
                let (fit_width, fit_height, ..) = viewer_decode_target(root, 0, false);
                let released =
                    textures.release_larger_than((fit_width, fit_height));
                viewer_trace(format!("cache_release_zoomed bytes={released}"));
                full_resolution.borrow_mut().take();
            });
        }
        let picture = pane.picture.clone();
        let picture_viewport = pane.picture_viewport.clone();
        let zoom_render_lease = pane.zoom_render_lease.clone();
        let zoom = pane.zoom.clone();
        let offline = pane.offline.clone();
        let last_width = Rc::new(Cell::new(0i32));
        let last_height = Rc::new(Cell::new(0i32));
        let last_surface_scale = Rc::new(Cell::new(0.0));
        let steps = ViewerSteps::new(&pane);
        let context_menu: ContextMenuHandler = Rc::new(RefCell::new(None));
        let collection_navigation: CollectionNavigationHandler = Rc::new(RefCell::new(None));
        let close_started: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let close_prepare: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let close_ready: Rc<RefCell<Option<Rc<dyn Fn() -> bool>>>> = Rc::new(RefCell::new(None));
        let visit = Rc::new(ViewerVisit::default());
        pane.clip.connect_step(
            {
                let pane = pane.clone();
                move |direction| {
                    clip_beside(&pane.photos.borrow(), pane.index.get(), direction).is_some()
                }
            },
            {
                let (steps, visit) = (steps.clone(), visit.clone());
                move |direction| {
                    let pane = &steps.pane;
                    let next = clip_beside(&pane.photos.borrow(), pane.index.get(), direction);
                    let open = pane.root.is_visible() && !visit.is_handing_over();
                    if let Some(next) = next.filter(|_| open) {
                        steps.keys_to(next);
                        pane.clip.toggle();
                    }
                }
            },
        );
        let embedded_close: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let photo_ready: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let close_requested: Rc<dyn Fn()> = {
            let embedded_close = embedded_close.clone();
            let weak_root = root.downgrade();
            let started = close_started.clone();
            let prepare = close_prepare.clone();
            let ready = close_ready.clone();
            let visit = visit.clone();
            let pane = pane.clone();
            Rc::new(move || {
                // An embedded pane (Compare Mode) does not close itself: its
                // owner decides what a close request means.
                let embedded = embedded_close.borrow().clone();
                if let Some(close) = embedded {
                    close();
                    return;
                }
                let Some(root) = weak_root.upgrade() else {
                    return;
                };
                if !root.is_visible() {
                    return;
                }
                let Some(serial) = visit.start_closing() else {
                    return;
                };
                if let Some(started) = started.borrow().as_ref() {
                    started();
                }
                // A closing viewer must not apply a late decode or prefetch.
                pane.stop_work();
                // Prepare the selected grid tile while the viewer still covers it.
                if let Some(prepare) = prepare.borrow().as_ref() {
                    prepare();
                }
                if !visit.is_current(serial) {
                    return;
                }
                if !root.is_mapped() {
                    root.set_visible(false);
                    return;
                }
                let visit = visit.clone();
                let ready_for_tick = ready.clone();
                let started = Cell::new(None::<std::time::Instant>);
                let dots = pane.raw_loading_spinner.clone();
                let (requested, dots_shown) = (std::time::Instant::now(), Cell::new(false));
                root.add_tick_callback(move |root, _| {
                    if !root.is_visible() || !visit.is_current(serial) {
                        if dots_shown.take() {
                            crate::photo_loading::set_active(&dots, false);
                        }
                        return glib::ControlFlow::Break;
                    }
                    if !ready_for_tick.borrow().as_ref().is_none_or(|ready| ready()) {
                        // The gallery is still loading: say the close was seen.
                        if !dots_shown.get() && requested.elapsed() >= CLOSE_DOTS_DELAY {
                            dots_shown.set(true);
                            crate::photo_loading::set_active(&dots, true);
                        }
                        return glib::ControlFlow::Continue;
                    }
                    if dots_shown.take() {
                        crate::photo_loading::set_active(&dots, false);
                    }
                    if !root.settings().is_gtk_enable_animations() {
                        root.set_visible(false);
                        return glib::ControlFlow::Break;
                    }
                    let start = started.get().unwrap_or_else(|| {
                        let now = std::time::Instant::now();
                        started.set(Some(now));
                        now
                    });
                    let (opacity, done) = close_fade_opacity(start.elapsed(), CLOSE_FADE_MS);
                    root.set_opacity(opacity);
                    if done {
                        root.set_visible(false);
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            })
        };

        let double_click = gtk::GestureClick::new();
        double_click.set_button(1);
        let close_for_double = close_requested.clone();
        let embedded_for_double = embedded_close.clone();
        double_click.connect_pressed(move |gesture, n_press, _, _| {
            // An embedded pane's owner (Compare Mode) gives double-clicks
            // its own meaning (zoom); here they must not also close.
            if n_press == 2 && embedded_for_double.borrow().is_none() {
                close_for_double();
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        // Double-click stays on the picture. The pan gesture is attached to
        // the stationary viewport so its coordinates do not move while the
        // ScrolledWindow adjustments pan the image.
        picture.add_controller(double_click);


        // Some close paths intentionally hide the overlay directly (outside
        // click and double-click). Reset the internal presentation state for
        // those paths as well as for Lightbox::close().
        let zoom_for_visibility = zoom.clone();
        let picture_for_visibility = picture.clone();
        let viewport_for_visibility = picture_viewport.clone();
        let visit_for_visibility = visit.clone();
        let opening_for_visibility = pane.opening.clone();
        let offline_for_visibility = offline.clone();
        let clip_for_visibility = pane.clip.clone();
        let zoom_render_lease_for_visibility = zoom_render_lease.clone();
        root.connect_visible_notify(move |root| {
            if !root.is_visible() {
                // The viewer now owns its context menu overlay. Dismiss it
                // through the shared manager before tearing down viewer
                // overlays, so an invisible menu cannot retain stale state
                // when the next photo is opened.
                crate::window::dismiss_active_photo_context_menu();
                clip_for_visibility.close();
                // An aborted fade must never affect the next photo opening.
                visit_for_visibility.hidden();
                root.set_opacity(1.0);
                offline_for_visibility.disconnect();
                offline_for_visibility.online();
                if let Some(active) = zoom_render_lease_for_visibility.borrow_mut().take() {
                    active.cancel();
                }
                opening_for_visibility.skip();
                let mut child = root.first_child();
                while let Some(widget) = child {
                    child = widget.next_sibling();
                    if widget.has_css_class("photo-context-menu") {
                        // Emergency cleanup of orphan menus must also update
                        // GtkOverlay's own overlay-child tracking.
                        root.remove_overlay(&widget);
                    }
                }
                zoom_for_visibility.set(ViewerZoom::Fit);
                picture_for_visibility.set_can_shrink(true);
                viewport_for_visibility.set_cursor_from_name(None);
                reset_viewport(&viewport_for_visibility);
            }
        });

        let outside_click = gtk::GestureClick::new();
        outside_click.set_button(1);
        outside_click.set_propagation_phase(gtk::PropagationPhase::Capture);

        let root_for_outside = root.clone();
        let close_for_outside = close_requested.clone();
        let embedded_for_outside = embedded_close.clone();
        let picture_for_outside = picture.clone();
        let viewport_for_outside = picture_viewport.clone();

        outside_click.connect_pressed(move |gesture, n_press, x, y| {
            if std::env::var_os("PICASA_TRACE").is_some()
                && (viewport_for_outside.hadjustment().upper()
                    > viewport_for_outside.hadjustment().page_size()
                    || viewport_for_outside.vadjustment().upper()
                        > viewport_for_outside.vadjustment().page_size())
            {
                let pointer = viewport_for_outside
                    .compute_bounds(&root_for_outside)
                    .map(|b| (x - f64::from(b.x()), y - f64::from(b.y())));
                trace_lightbox_geometry(
                    &root_for_outside,
                    &picture_for_outside,
                    &viewport_for_outside,
                    "button_press",
                    pointer,
                );
                trace_lightbox_after_paint(
                    &root_for_outside,
                    &picture_for_outside,
                    &viewport_for_outside,
                    "button_press_painted",
                    pointer,
                );
            }
            if n_press > 1 {
                return;
            }

            let inside_picture = picture_for_outside
                .compute_bounds(&root_for_outside)
                .map(|bounds| {
                    x >= bounds.x() as f64
                        && y >= bounds.y() as f64
                        && x < (bounds.x() + bounds.width()) as f64
                        && y < (bounds.y() + bounds.height()) as f64
                })
                .unwrap_or(false);

            // The photo context menu is a normal overlay child of the root.
            // Treat clicks on it as inside the lightbox so the capture-phase
            // backdrop handler does not close the viewer before its buttons
            // receive the click.
            let picked = root_for_outside.pick(x, y, gtk::PickFlags::DEFAULT);
            let inside = |classes: &[&str]| {
                std::iter::successors(picked.clone(), |widget| widget.parent())
                    .any(|widget| classes.iter().any(|class| widget.has_css_class(class)))
            };
            let inside_context_menu = inside(&["photo-context-menu", "offline-badge"]);
            // The navigator can lie beside a narrow photo.
            let inside_picture = inside_picture || inside(&[
                crate::navigator::CSS_CLASS,
                crate::clip::player::CONTROLS_CLASS,
            ]);

            if !inside_context_menu {
                crate::window::dismiss_active_photo_context_menu();
            }

            // An embedded pane shares the screen: a click beside its photo
            // is a click on the pane, not a request to leave.
            if !inside_picture && !inside_context_menu && embedded_for_outside.borrow().is_none() {
                close_for_outside();
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        root.add_controller(outside_click);

        // Capture on the stable fullscreen root, not just the ScrolledWindow:
        // at fit size GTK may target an overlay child instead of the scroller.
        // Root-local coordinates also match the menu's top-level host.
        let right_click = gtk::GestureClick::new();
        right_click.set_button(3);
        right_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let photos_for_context = photos.clone();
        let index_for_context = index.clone();
        let context_menu_for_context = context_menu.clone();
        let root_for_context = root.clone();
        right_click.connect_pressed(move |gesture, _, x, y| {
            let photo = photos_for_context
                .borrow()
                .get(index_for_context.get())
                .cloned();
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_LIGHTBOX_CONTEXT stage=right_press photo={} handler={} mapped={} x={x:.1} y={y:.1}",
                    photo.is_some(),
                    context_menu_for_context.borrow().is_some(),
                    root_for_context.is_mapped(),
                );
            }
            let Some(photo) = photo else {
                return;
            };
            if let Some(handler) = context_menu_for_context.borrow().as_ref() {
                handler(
                    photo,
                    root_for_context.clone().upcast::<gtk::Widget>(),
                    x,
                    y,
                );
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        root.add_controller(right_click);

        let picture_for_fit = picture.clone();
        let photos_for_fit = photos.clone();
        let index_for_fit = index.clone();
        let last_width_for_fit = last_width.clone();
        let last_height_for_fit = last_height.clone();
        let last_surface_scale_for_fit = last_surface_scale.clone();
        let viewport_for_fit = picture_viewport.clone();
        let pane_for_fit = pane.clone();
        let visit_for_fit = visit.clone();

        crate::frame_watch::watch(&root, move |root, _| {
            if !root.is_visible() {
                return glib::ControlFlow::Continue;
            }
            // The original came back, or was found missing.
            if pane_for_fit.offline.retry_requested.replace(false) {
                pane_for_fit.show_again(false);
            }
            // The one-shot opening callback owns geometry until it has used
            // the clicked thumbnail's oriented axes. The generic resize path
            // has only catalog dimensions while the decode is pending.
            if pane_for_fit.opening.unplaced.get() {
                last_surface_scale_for_fit.set(0.0);
                return glib::ControlFlow::Continue;
            }

            let width = root.width();
            let height = root.height();
            let current_surface_scale = surface_scale(root);
            let old_width = last_width_for_fit.get();
            let old_height = last_height_for_fit.get();
            let old_surface_scale = last_surface_scale_for_fit.get();
            let surface_scale_changed = old_width > 0
                && old_height > 0
                && old_surface_scale > 0.0
                && (current_surface_scale - old_surface_scale).abs() > f64::EPSILON;
            if old_surface_scale <= 0.0 {
                last_surface_scale_for_fit.set(current_surface_scale);
            }

            if width > 0
                && height > 0
                && (width != old_width || height != old_height || surface_scale_changed)
            {
                // A monitor move can change the physical surface scale while
                // the logical allocation stays fixed. Preserve the normalized
                // image point under the pointer (or viewport centre) across
                // that geometry change.
                let scale_anchor = surface_scale_changed.then(|| {
                    capture_viewport_zoom_anchor(
                        &picture_for_fit,
                        &viewport_for_fit,
                        None,
                    )
                });
                // Fit follows the window; a zoom keeps its magnification
                // (`ViewerZoom::Scale`), only its multiple of Fit changes.
                let resize_zoom = pane_for_fit.layout_zoom();

                last_width_for_fit.set(width);
                last_height_for_fit.set(height);
                last_surface_scale_for_fit.set(current_surface_scale);

                zoom_trace(format!(
                    "resize_tick old={}x{} new={}x{} zoom={resize_zoom:.6} picture_req={:?}",
                    old_width,
                    old_height,
                    width,
                    height,
                    picture_for_fit.size_request(),
                ));
                fit_picture(
                    &picture_for_fit,
                    &photos_for_fit.borrow(),
                    index_for_fit.get(),
                    width,
                    height,
                    resize_zoom,
                    "resize",
                );
                if matches!(pane_for_fit.zoom.get(), ViewerZoom::Framed(_)) {
                    let (picture_width, picture_height) = picture_for_fit.size_request();
                    prime_viewport_for_picture_size(
                        &viewport_for_fit,
                        picture_width,
                        picture_height,
                    );
                    // A range that changes while GTK lays out is centred
                    // after the picture was placed: place it again.
                    if let Some(child) = viewport_for_fit.child() {
                        child.queue_allocate();
                    }
                } else if let Some(anchor) = scale_anchor {
                    let (picture_width, picture_height) = picture_for_fit.size_request();
                    prime_viewport_for_picture_size(
                        &viewport_for_fit,
                        picture_width,
                        picture_height,
                    );
                    apply_viewport_zoom_anchor(&picture_for_fit, &viewport_for_fit, anchor);
                }
                // A closing viewer keeps its last frame.
                if !visit_for_fit.is_leaving() {
                    pane_for_fit.resized();
                }
            }

            glib::ControlFlow::Continue
        });

        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
        );
        // Capture wheel events before GtkScrolledWindow can consume them.
        // Mouse wheel is reserved for previous/next photo navigation in both
        // fit mode and 1:1 mode. Panning in 1:1 is mouse-drag only.
        scroll.set_propagation_phase(gtk::PropagationPhase::Capture);

        let pane_for_scroll = pane.clone();
        let steps_for_scroll = steps.clone();
        scroll.connect_scroll(move |controller, dx, dy| {
            crate::scroll_trace::log_scroll_input("lightbox", controller, dx, dy);
            // The fullscreen viewer listens in capture phase for image zoom
            // and photo navigation. When the shared context menu is open
            // above the image, leave wheel and Ctrl+wheel events to its own
            // GtkScrolledWindow; otherwise the menu appears stuck.
            if crate::window::photo_context_menu_is_open() {
                return glib::Propagation::Proceed;
            }
            // Ctrl+wheel zooms the image; ordinary wheel keeps navigation.
            // The controller's modifier state is sampled on the GTK thread.
            if controller
                .current_event_state()
                .contains(gtk::gdk::ModifierType::CONTROL_MASK)
            {
                pane_for_scroll.step_zoom(if dy < 0.0 { 1.12 } else { 0.89 }, "ctrl-wheel");
                return glib::Propagation::Stop;
            }
            if dy == 0.0 || !pane_for_scroll.root.is_visible() {
                return glib::Propagation::Proceed;
            }
            if !pane_for_scroll.clip.wheel_turned(dy) {
                steps_for_scroll.wheel_turned(dy);
            }
            glib::Propagation::Stop
        });
        root.add_controller(scroll);

        let key = gtk::EventControllerKey::new();
        // Capture before focused children can consume the event. The window's
        // own controller (`window/key_dispatch.rs`) runs first and has the
        // arrows, digits and Space.
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        let close_for_escape = close_requested.clone();
        let pane_for_key = pane.clone();
        key.connect_key_pressed(move |_, key, _, modifiers| {
            use gtk::gdk::{Key, ModifierType};
            let control = modifiers.contains(ModifierType::CONTROL_MASK);
            // A plain + or - is typing (issue #316): zoom needs Shift, or
            // Ctrl on layouts whose + or - is not on a shifted key.
            let zoom_held = control || modifiers.contains(ModifierType::SHIFT_MASK);
            if !pane_for_key.root.is_visible() {
                return glib::Propagation::Proceed;
            }
            match key {
                Key::Escape | Key::BackSpace => close_for_escape(),
                Key::plus | Key::equal | Key::KP_Add if zoom_held => {
                    pane_for_key.step_zoom(1.15, "key")
                }
                Key::minus | Key::underscore | Key::KP_Subtract if zoom_held => {
                    pane_for_key.step_zoom(0.87, "key")
                }
                Key::_0 | Key::KP_0 if control => {
                    pane_for_key.show_zoom(ViewerZoom::Fit, true, "key")
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        root.add_controller(key);

        Self {
            pane,
            root,
            backdrop,
            photos,
            places: RefCell::new(None),
            update_waiting: Rc::default(),
            index,
            last_width,
            last_height,
            steps,
            photos_changed: RefCell::new(None),
            context_menu,
            collection_navigation,
            close_requested,
            close_started,
            close_prepare,
            close_ready,
            visit,
            embedded_close,
            photo_ready,
        }
    }

    pub fn request_close(&self) {
        (self.close_requested)();
    }

    pub fn set_close_started_handler(&self, handler: impl Fn() + 'static) {
        self.close_started.replace(Some(Rc::new(handler)));
    }

    pub fn set_close_prepare_handler(&self, handler: impl Fn() + 'static) {
        self.close_prepare.replace(Some(Rc::new(handler)));
    }

    pub fn set_close_ready_handler(&self, handler: impl Fn() -> bool + 'static) {
        self.close_ready.replace(Some(Rc::new(handler)));
    }

    pub fn set_unavailable_handler(&self, handler: impl Fn(PhotoObject, gtk::Widget) + 'static) {
        self.pane.offline.unavailable.replace(Some(Box::new(handler)));
    }

    pub fn set_photo_changed_handler(&self, handler: impl Fn(PhotoObject) + 'static) {
        self.steps.photo_changed.replace(Some(Box::new(handler)));
    }

    /// Called when the photos being browsed changed: a photo left them, or
    /// [`Lightbox::photos_updated`] reported new facts. Opening and moving
    /// to a photo call the photo changed handler instead.
    pub fn set_photos_changed_handler(&self, handler: impl Fn() + 'static) {
        self.photos_changed.replace(Some(Rc::new(handler)));
    }

    /// The photos' marks, edits or files changed.
    pub fn photos_updated(&self) {
        let handler = self.photos_changed.borrow().clone();
        if let Some(handler) = handler {
            handler();
        }
    }

    /// [`Lightbox::photos_updated`] for a scan, whose batches arrive many
    /// times a second: at most once a second, as the strips lay out every
    /// photo again.
    pub fn photos_updated_soon(&self) {
        let Some(handler) = self.photos_changed.borrow().as_ref().map(Rc::downgrade) else {
            return;
        };
        if self.update_waiting.replace(true) {
            return;
        }
        let waiting = self.update_waiting.clone();
        glib::timeout_add_local_once(Duration::from_secs(1), move || {
            waiting.set(false);
            if let Some(handler) = handler.upgrade() {
                handler();
            }
        });
    }

    pub fn set_one_to_one_sync_handler(&self, handler: impl Fn(bool) + 'static) {
        self.pane.one_to_one_sync.replace(Some(Box::new(handler)));
    }

    pub fn set_zoom_sync_handler(&self, handler: impl Fn(f64) + 'static) {
        self.pane.zoom_sync.replace(Some(Box::new(handler)));
    }

    /// Embed the viewer as one pane of a larger view (Compare Mode). User
    /// close requests (its own Escape) call `handler` instead of closing the
    /// viewer; a double-click and a click beside the photo no longer close
    /// it (the owner gives double-clicks their meaning). The owner shows and
    /// hides the pane with [`Lightbox::open`] and [`Lightbox::close`].
    pub fn set_embedded_close_handler(&self, handler: impl Fn() + 'static) {
        self.embedded_close.replace(Some(Rc::new(handler)));
        // Two linked photos side by side need no navigator.
        self.pane.navigator.set_enabled(false);
        self.pane.develops_ahead.set(false);
    }

    /// Called once per [`Lightbox::open`] (without a shared-element source),
    /// after the photo's first display decode is shown or failed, so the
    /// caller can apply a zoom and pan that need the photo's geometry. Not
    /// called for an open a newer open or a close superseded.
    pub fn set_photo_ready_handler(&self, handler: impl Fn() + 'static) {
        self.photo_ready.replace(Some(Rc::new(handler)));
    }

    /// The image point at the viewport centre, 0..1 on each axis (0.5 when
    /// the image fits on that axis).
    pub fn viewport_center(&self) -> (f64, f64) {
        let viewport = &self.pane.picture_viewport;
        (
            normalised_viewport_center(&viewport.hadjustment()),
            normalised_viewport_center(&viewport.vadjustment()),
        )
    }

    /// Pan so the image point `center` (0..1 on each axis) is at the
    /// viewport centre, as far as the image overflows the viewport.
    pub fn set_viewport_center(&self, center: (f64, f64)) {
        let viewport = &self.pane.picture_viewport;
        set_normalised_viewport_center(&viewport.hadjustment(), center.0);
        set_normalised_viewport_center(&viewport.vadjustment(), center.1);
    }

    /// Called whenever the viewport pans, whoever moved it (a drag, a zoom
    /// anchor, a resize or [`Lightbox::set_viewport_center`]).
    pub fn set_pan_handler(&self, handler: impl Fn() + 'static) {
        let handler: Rc<dyn Fn()> = Rc::new(handler);
        for adjustment in [
            self.pane.picture_viewport.hadjustment(),
            self.pane.picture_viewport.vadjustment(),
        ] {
            let handler = handler.clone();
            adjustment.connect_value_changed(move |_| handler());
        }
    }

    /// Set the lightbox by native-image scale. 0.0 is Fit; 1.0 is true
    /// 100%, and values above 1.0 are magnified.
    pub fn set_manual_zoom_scale(&self, native_scale: f64) {
        self.pane.show_scale(native_scale, true, "reset");
    }

    /// Slider input applies the requested scale immediately, exactly like
    /// Ctrl+wheel and the zoom keys: one geometry write per event, coalesced
    /// by GTK into a single layout per frame. There is no separate render
    /// transform, no base scale to remember and no deferred commit, so the
    /// image on screen is always at the scale the slider asked for.
    pub fn request_slider_zoom(&self, native_scale: f64) {
        self.pane.show_scale(native_scale, false, "slider");
    }

    pub fn current_fit_scale(&self) -> f64 {
        self.pane.fit_scale()
    }

    /// Where the pointer last was over the photo (viewport coordinates);
    /// zooms anchor there.
    pub fn zoom_pointer(&self) -> Option<(f64, f64)> {
        self.pane.zoom_pointer.get()
    }

    /// Anchor the next zoom at `pointer` (Compare Mode: a synced pane zooms
    /// around the same place as the pane the user zoomed).
    pub fn set_zoom_pointer(&self, pointer: Option<(f64, f64)>) {
        self.pane.zoom_pointer.set(pointer);
    }

    /// Whether native-pixel (1:1) presentation is on.
    pub fn is_one_to_one(&self) -> bool {
        self.pane.is_native()
    }

    /// The zoom as the slider shows it: 0 is Fit, 1 is 100%.
    pub fn current_manual_zoom_scale(&self) -> f64 {
        self.pane.zoom_scale()
    }

    pub fn set_context_menu_handler(
        &self,
        handler: impl Fn(PhotoObject, gtk::Widget, f64, f64) + 'static,
    ) {
        self.context_menu.replace(Some(Box::new(handler)));
    }

    pub fn set_collection_navigation_handler(&self, handler: impl Fn(i32) + 'static) {
        self.collection_navigation.replace(Some(Box::new(handler)));
    }

    /// Turn native-pixel (1:1) presentation on, or off to Fit.
    pub fn set_one_to_one(&self, enabled: bool) {
        // A viewer handing off to the editor holds its last frame.
        if self.is_handing_off() || self.pane.is_native() == enabled {
            return;
        }
        if enabled {
            self.pane.enter_native();
        } else {
            self.pane.leave_native();
        }
    }

    pub fn use_iphone_backdrop(&self) {
        self.backdrop.remove_css_class("standard-light");
        self.backdrop.remove_css_class("standard-dark");
    }

    pub fn use_standard_backdrop(&self, dark: bool) {
        self.backdrop.remove_css_class(if dark {
            "standard-light"
        } else {
            "standard-dark"
        });
        self.backdrop.add_css_class(if dark {
            "standard-dark"
        } else {
            "standard-light"
        });
    }

    /// Take `other`'s backdrop style (the theme engine styles the main
    /// viewer; Compare's panes follow it when they open).
    pub fn use_backdrop_of(&self, other: &Lightbox) {
        other.style_as_backdrop(&self.backdrop);
    }

    /// Give `surface` this viewer's backdrop style, so a margin around the
    /// viewer looks like part of it.
    pub fn style_as_backdrop(&self, surface: &gtk::Box) {
        surface.add_css_class("lightbox-backdrop");
        for class in ["standard-light", "standard-dark"] {
            if self.backdrop.has_css_class(class) {
                surface.add_css_class(class);
            } else {
                surface.remove_css_class(class);
            }
        }
    }

    pub fn open(&self, photos: Vec<PhotoObject>, selected: usize) {
        self.open_internal(photos, selected, None);
    }

    /// The photos the viewer is browsing, in order.
    pub fn photos(&self) -> Vec<PhotoObject> {
        self.photos.borrow().clone()
    }

    /// The browsed photos with these ids. A scan asks this for every batch,
    /// so it looks them up: walking a large library's list each time held
    /// the interface thread.
    pub fn photos_with_ids<'a>(&self, ids: impl IntoIterator<Item = &'a i64>) -> Vec<PhotoObject> {
        let photos = self.photos.borrow();
        let mut places = self.places.borrow_mut();
        let places = places.get_or_insert_with(|| {
            let mut places: Vec<_> = photos.iter().map(PhotoObject::id).zip(0..).collect();
            places.sort_unstable();
            places
        });
        let mut found = Vec::new();
        for id in ids {
            let first = places.partition_point(|(other, _)| other < id);
            let same = places[first..].iter().take_while(|(other, _)| other == id);
            found.extend(same.filter_map(|(_, place)| photos.get(*place).cloned()));
        }
        found
    }

    /// The shown photo's place in [`Lightbox::photos`].
    pub fn position(&self) -> usize {
        self.index.get()
    }

    pub fn current_photo(&self) -> Option<PhotoObject> {
        self.photos.borrow().get(self.index.get()).cloned()
    }

    pub fn open_from_source(
        &self,
        photos: Vec<PhotoObject>,
        selected: usize,
        source: Option<(gtk::Widget, gtk::gdk::Paintable)>,
    ) {
        self.open_internal(photos, selected, source);
    }

    /// Play or pause the shown video.
    pub fn toggle_playback(&self) {
        self.pane.clip.toggle();
    }

    fn open_internal(
        &self,
        photos: Vec<PhotoObject>,
        selected: usize,
        source: Option<(gtk::Widget, gtk::gdk::Paintable)>,
    ) {
        let style = match source {
            None => OpeningStyle::Instant,
            Some((tile, _)) if tile.has_css_class("honeycomb-tile") => {
                if self.root.settings().is_gtk_enable_animations() {
                    OpeningStyle::Honeycomb
                } else {
                    OpeningStyle::Instant
                }
            }
            Some((tile, paintable)) => OpeningStyle::FromTile(tile, paintable),
        };
        self.pane.opening.skip();
        // A rapid reopen invalidates an unfinished close-fade callback.
        self.visit.end(&self.root);
        self.root.set_opacity(1.0);
        self.photos.replace(photos);
        self.places.replace(None);

        let len = self.photos.borrow().len();
        if len == 0 {
            return;
        }

        self.index.set(selected.min(len - 1));
        self.pane.leave_photo();
        self.steps.reset();
        notify_photo_changed(&self.steps.photo_changed, &self.photos.borrow(), self.index.get());
        self.last_width.set(0);
        self.last_height.set(0);
        let generation = self.pane.load_generation.get().wrapping_add(1);
        self.pane.load_generation.set(generation);
        // Shared-element opens fade the backdrop in under the moving thumbnail.
        // Instant opens keep the established presentation unchanged.
        let opening = self.pane.opening.clone();
        let serial = opening.begin(!matches!(style, OpeningStyle::Instant));
        lightbox_open_trace(format!(
            "request serial={serial} selected={} photos={len}",
            self.index.get(),
        ));

        // Make the overlay allocatable before selecting a decode target. On
        // the first open it was previously still 0x0 here, so the initial
        // photo used a fallback size and appeared smaller until navigation.
        self.root.set_visible(true);

        // The overlay can still be unmapped/unallocated at this exact point,
        // so the immediate focus request is not always enough. That left the
        // underlying GtkGridView owning the arrow keys until another action
        // (such as Enter) happened to move focus. Request focus now and again
        // on the next idle iteration, once GTK has mapped the lightbox.
        self.root.grab_focus();
        let root_for_focus = self.root.clone();
        glib::idle_add_local_once(move || {
            if root_for_focus.is_visible() {
                root_for_focus.grab_focus();
            }
        });

        // A video the user opens plays; one they step to waits for Play.
        if self.current_photo().is_some_and(|photo| photo.is_clip()) {
            self.toggle_playback();
        }

        // An open can reuse the same GtkPicture from the previous lightbox.
        // Clear it so the first image loads against the neutral viewer
        // background instead of flashing a low-resolution cached thumbnail
        // or briefly showing the prior photo.
        self.pane.picture.set_paintable(gtk::gdk::Paintable::NONE);
        self.pane.picture.set_filename(Option::<&str>::None);

        // GTK does not allocate an overlay synchronously when it becomes
        // visible. Start the first full decode on its first allocated frame,
        // otherwise viewer_decode_target sees 0x0 and permanently uses the
        // fallback target until the user navigates.
        let pane = self.pane.clone();
        let last_width = self.last_width.clone();
        let last_height = self.last_height.clone();
        let photo_ready = self.photo_ready.clone();
        let style = RefCell::new(Some(style));
        self.root.add_tick_callback(move |root, _| {
            if !opening.is_current(serial) {
                return glib::ControlFlow::Break;
            }
            if root.width() <= 0 || root.height() <= 0 {
                return glib::ControlFlow::Continue;
            }
            let (Some(photo), Some(style)) = (pane.current_photo(), style.take()) else {
                return glib::ControlFlow::Break;
            };
            lightbox_open_trace(format!(
                "allocated serial={serial} root={}x{} root_mapped={}",
                root.width(),
                root.height(),
                root.is_mapped(),
            ));

            // The decode can be over before the animation listens (a picture
            // still kept), so remember what it said.
            let told = Rc::new(Cell::new(None::<bool>));
            let listener: Rc<RefCell<Option<DecodedHandler>>> = Rc::default();
            let decoded: DecodedHandler = {
                let (told, listener) = (told.clone(), listener.clone());
                Rc::new(move |decoded| {
                    told.set(Some(decoded));
                    let listener = listener.borrow().clone();
                    if let Some(listener) = listener {
                        listener(decoded);
                    }
                })
            };
            // A tile sets the geometry below; without one the decoded image
            // sets its true native size on completion.
            let from_tile = matches!(style, OpeningStyle::FromTile(..));
            let generation = pane.show_new(from_tile, Some(decoded));
            pane.prefetch_neighbours(1);
            pane.fit(&photo, 0.0, "open");

            // The catalog may still contain pre-migration sensor dimensions
            // for an EXIF-rotated RAW. The clicked thumbnail is already in
            // display orientation, so use its intrinsic axes to choose the
            // destination orientation before the animation begins. The full
            // decode then replaces pixels without changing this geometry.
            if let OpeningStyle::FromTile(_, paintable) = &style {
                set_fit_geometry_from_intrinsic(
                    &pane.picture,
                    &photo,
                    root,
                    0.0,
                    paintable.intrinsic_width(),
                    paintable.intrinsic_height(),
                );
            }

            // The photo is now fitted for this exact viewport. Mark that
            // allocation as handled before the persistent resize callback
            // runs. Otherwise that callback performs a second fit from stale
            // catalog axes while the real paintable is still empty,
            // overwriting the tile-oriented RAW destination during the 200 ms
            // transition.
            last_width.set(root.width());
            last_height.set(root.height());

            let instant = matches!(style, OpeningStyle::Instant);
            let animate = opening.start(serial, style);
            let ready = photo_ready.borrow().clone().filter(|_| instant);
            let pane = pane.clone();
            let listen: DecodedHandler = if from_tile {
                animate
            } else {
                // The decode is told before the photo's final fit.
                Rc::new(move |decoded| {
                    let (animate, ready, pane) = (animate.clone(), ready.clone(), pane.clone());
                    glib::idle_add_local_once(move || {
                        animate(decoded);
                        if let Some(ready) = ready.filter(|_| pane.is_current(generation)) {
                            ready();
                        }
                    });
                })
            };
            listener.replace(Some(listen.clone()));
            if let Some(decoded) = told.get() {
                listen(decoded);
            }
            glib::ControlFlow::Break
        });
    }

    pub fn navigate_photo(&self, direction: i32) {
        self.steps.wheel.borrow_mut().cancel();
        if !self.root.is_visible() || !self.steps.key_navigation_ready.get() {
            return;
        }
        let len = self.photos.borrow().len();
        if len == 0 {
            return;
        }

        self.go_to(navigation_step(self.index.get(), direction, len));
    }

    /// Show the photo at `next`, as a step to it would. Replaces a photo
    /// still loading.
    pub fn go_to(&self, next: usize) {
        let current = self.index.get();
        if !self.root.is_visible()
            || self.is_handing_off()
            || next == current
            || next >= self.photos.borrow().len()
        {
            return;
        }
        self.steps.keys_to(next);
    }

    /// Remove photos from the lightbox collection while keeping the viewer
    /// on the nearest remaining photo. This is used when photos leave the
    /// collection currently being browsed (for example, removing a Favourite).
    /// All at once: each pass walks the whole list and updates the strips.
    pub fn remove_photos(&self, ids: &HashSet<i64>) {
        let current = self.index.get();
        let (mut removed, mut before, mut shown_removed) = (0, 0, false);
        let remaining_len = {
            let mut photos = self.photos.borrow_mut();
            let mut position = 0;
            photos.retain(|photo| {
                let gone = ids.contains(&photo.id());
                if gone {
                    removed += 1;
                    before += usize::from(position < current);
                    shown_removed |= position == current;
                }
                position += 1;
                !gone
            });
            photos.len()
        };
        if removed == 0 {
            return;
        }
        self.places.replace(None);

        if remaining_len == 0 {
            self.close();
            return;
        }

        // Compensate for the items before the displayed photo. If the
        // displayed photo itself disappeared, its slot now holds the next
        // photo; past the end this selects the previous photo instead.
        let next = (current - before).min(remaining_len - 1);
        self.index.set(next);

        // Removing other photos does not change what is on screen. Only
        // re-present when the displayed photo was removed.
        if !shown_removed || !self.root.is_visible() {
            self.photos_updated();
            return;
        }
        self.present_replacement(next);
    }

    /// The collection was sorted or filtered anew. The shown photo stays as
    /// it is, zoom included, while it is still in `photos`; otherwise the
    /// nearest remaining one is shown. Closes when nothing is left.
    pub fn replace_photos(&self, mut photos: Vec<PhotoObject>) {
        if !self.root.is_visible() || self.visit.is_leaving() {
            return;
        }
        let ids = |photos: &[PhotoObject]| photos.iter().map(PhotoObject::id).collect::<Vec<_>>();
        let next = surviving_position(
            &ids(&self.photos.borrow()),
            self.index.get(),
            &ids(&photos),
        );
        let Some(next) = next else {
            self.close();
            return;
        };
        // The InfoBar and Properties hold the shown photo's object: keep it.
        let shown = self.current_photo().filter(|shown| shown.id() == photos[next].id());
        let stays = shown.is_some();
        if let Some(shown) = shown {
            photos[next] = shown;
        }
        self.photos.replace(photos);
        self.places.replace(None);
        self.index.set(next);
        if stays {
            self.steps.wheel.borrow_mut().cancel();
            self.photos_updated();
            // Its neighbours are other photos now.
            self.pane.prefetch_neighbours(1);
        } else {
            self.present_replacement(next);
        }
    }

    /// Show the photo at `next` in place of one that left the collection.
    fn present_replacement(&self, next: usize) {
        self.steps.reset();
        self.steps.show(next, 1);
        self.root.grab_focus();
    }

    pub fn navigate_collection(&self, direction: i32) {
        if !self.root.is_visible() || direction == 0 {
            return;
        }
        if let Some(handler) = self.collection_navigation.borrow().as_ref() {
            handler(direction);
        }
    }

    pub fn close(&self) {
        // Programmatic closes remain immediate (navigation, edits, tests).
        // Invalidate an in-flight full-resolution decode as well as hiding
        // the viewer. A late worker result must not repopulate a closed view.
        self.pane.stop_work();
        self.steps.reset();
        self.pane.zoom.set(ViewerZoom::Fit);
        reset_viewport(&self.pane.picture_viewport);
        self.root.set_visible(false);
        // After hiding: the hidden-viewer listeners have already hidden the
        // companions, so restoring their opacity cannot show a half frame.
        self.visit.end(&self.root);
    }

    /// Hands the screen to a page opened underneath the viewer (the editor).
    ///
    /// The viewer stops its own work at once and ignores input, but keeps
    /// its last frame on top until `ready` reports that the page has drawn
    /// (or `HANDOFF_WAIT_LIMIT` passes), then fades out like a user close.
    /// `companions` (overlays drawn above the viewer, such as its Properties
    /// panel) fade with it. Unlike `request_close`, the gallery-return hooks
    /// do not run: the user is not going back to the gallery. Without
    /// animations, or while the viewer is not on screen, this is `close()`.
    pub fn fade_out_to(
        self: &Rc<Self>,
        companions: &[gtk::Widget],
        ready: impl Fn() -> bool + 'static,
    ) {
        if !self.root.is_visible()
            || !self.root.is_mapped()
            || !self.root.settings().is_gtk_enable_animations()
        {
            self.close();
            return;
        }
        // A late decode must not change the frame that is being handed off.
        self.pane.stop_work();
        self.steps.wheel.borrow_mut().cancel();
        // Input belongs to the page underneath from now on. Escape and double
        // click must not start a second close meanwhile.
        let serial = self.visit.hand_over(&self.root, companions);
        if let Some(window) = self.root.root() {
            if window
                .focus()
                .is_some_and(|focus| focus == self.root.clone().upcast::<gtk::Widget>() || focus.is_ancestor(&self.root))
            {
                window.set_focus(None::<&gtk::Widget>);
            }
        }
        let weak = Rc::downgrade(self);
        let requested = Instant::now();
        let fade_started = Cell::new(None::<Instant>);
        self.root.add_tick_callback(move |root, _| {
            let Some(lightbox) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            // open() or close() took over and already ended the handoff.
            if !lightbox.visit.is_current(serial) {
                // Hidden some other way: nobody ended it yet.
                if !root.is_visible() {
                    lightbox.visit.end(root);
                }
                return glib::ControlFlow::Break;
            }
            let start = match fade_started.get() {
                Some(start) => start,
                None => {
                    let page_ready = ready();
                    let waited = requested.elapsed();
                    if !page_ready && waited < HANDOFF_WAIT_LIMIT {
                        return glib::ControlFlow::Continue;
                    }
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!(
                            "PIC_VIEWER_HANDOFF stage=fade_start waited_ms={:.1} page_ready={}",
                            waited.as_secs_f64() * 1000.0,
                            page_ready
                        );
                    }
                    let now = Instant::now();
                    fade_started.set(Some(now));
                    now
                }
            };
            let (opacity, done) = close_fade_opacity(start.elapsed(), EDITOR_FADE_MS);
            lightbox.visit.fade(root, opacity);
            if !done {
                return glib::ControlFlow::Continue;
            }
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_VIEWER_HANDOFF stage=hidden total_ms={:.1}",
                    requested.elapsed().as_secs_f64() * 1000.0
                );
            }
            lightbox.close();
            glib::ControlFlow::Break
        });
    }

    /// The edited frame the viewer shows for `photo_id`, if it is on screen,
    /// so the editor can start from it instead of an empty canvas.
    pub fn displayed_paintable(&self, photo_id: i64) -> Option<gtk::gdk::Paintable> {
        if !self.root.is_visible() || self.current_photo()?.id() != photo_id {
            return None;
        }
        self.pane.picture.paintable()
    }

    /// Whether the viewer is fading out over a page opened underneath it.
    pub fn is_handing_off(&self) -> bool {
        self.visit.is_handing_over()
    }

    /// Apply a freshly written edit recipe to this lightbox's own photo
    /// objects. Gallery paste handlers update `current_photos` and
    /// `selected_photo`, but `refresh_current` re-decodes from `self.photos`,
    /// which is a separate vec captured at `open()`. Without this, a paste
    /// that lands while the viewer is open re-renders the stale recipe until
    /// the photo is closed and reopened.
    pub fn update_edit_recipes_batch(&self, updates: &[(i64, String)]) {
        if updates.is_empty() {
            return;
        }
        let wanted: std::collections::HashMap<i64, &str> = updates
            .iter()
            .map(|(id, recipe)| (*id, recipe.as_str()))
            .collect();
        for photo in self.photos.borrow().iter() {
            if let Some(recipe) = wanted.get(&photo.id()) {
                photo.set_edit_recipe(recipe.to_string());
            }
        }
    }

    /// Probe the current original again after an explicit Retry.
    pub fn retry_current_original(&self) {
        if !self.root.is_visible() {
            return;
        }
        let Some(photo) = self.photos.borrow().get(self.index.get()).cloned() else {
            return;
        };
        let expected_generation = self.pane.load_generation.get();
        let generation = self.pane.load_generation.clone();
        let root = self.root.clone();
        let path = photo.path();
        glib::MainContext::default().spawn_local(async move {
            let available = gio::spawn_blocking(move || crate::source::file_available(&path)).await;
            if root.is_visible() && generation.get() == expected_generation {
                if let Ok(available) = available {
                    if available {
                        photo.set_original_missing(false);
                        photo.set_original_available(true);
                    } else {
                        crate::lightbox::record_unreadable_original(&photo);
                    }
                }
            }
        });
    }
    /// Re-decode the visible photo after presentation metadata such as the
    /// user's rotation changes. Geometry updates use the normal fit path.
    pub fn refresh_current(&self) {
        self.pane.show_again(false);
    }

    /// Called after applying a new edit recipe (not a rotation). In 1:1,
    /// preserve the current pan when the edited native dimensions match
    /// the displayed canvas; applying a filter must not jump to the centre.
    pub fn refresh_current_after_edit(&self) {
        let preserve = self.pane.is_native() && self.photos.borrow()
            .get(self.index.get()).is_some_and(|photo| {
                // Compare the last actually displayed native recipe, not the
                // catalog dimensions: embedded RAW previews can be smaller
                // than their sensor metadata even at "1:1".
                let shown = PhotoPixels::of(photo);
                self.pane.textures.native_pixels().is_some_and(|cached| {
                    if !cached.same_but_for_the_edit(&shown) {
                        return false;
                    }
                    let before = crate::edit::EditRecipe::decode(&cached.edit_recipe);
                    let after = crate::edit::EditRecipe::decode(&shown.edit_recipe);
                    before.crop == after.crop
                        && (before.straighten - after.straighten).abs() < 0.0001
                        && before.perspective == after.perspective
                })
            });
        self.pane.show_again(preserve);
    }
}

fn lightbox_transition_source_geometry(
    source_widget: &gtk::Widget,
    root: &gtk::Widget,
) -> Option<(gtk::graphene::Rect, gtk::graphene::Rect, gtk::ContentFit)> {
    let mut pending = VecDeque::from([source_widget.clone()]);
    let mut source_image = None;
    let mut source_content_fit = gtk::ContentFit::Contain;
    while let Some(widget) = pending.pop_front() {
        if let Some(picture) = widget.downcast_ref::<gtk::Picture>() {
            source_image = picture.compute_bounds(root);
            source_content_fit = picture.content_fit();
            break;
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            pending.push_back(next);
        }
    }
    let source_image = source_image.or_else(|| source_widget.compute_bounds(root))?;

    let mut clip_bounds = None;
    let mut ancestor = source_widget.parent();
    while let Some(widget) = ancestor {
        if let Some(scrolled) = widget.downcast_ref::<gtk::ScrolledWindow>() {
            clip_bounds = scrolled
                .child()
                .and_then(|child| child.compute_bounds(root));
            break;
        }
        ancestor = widget.parent();
    }
    let clip_bounds = clip_bounds.unwrap_or_else(|| {
        gtk::graphene::Rect::new(0.0, 0.0, root.width() as f32, root.height() as f32)
    });
    let left = source_image.x().max(clip_bounds.x());
    let top = source_image.y().max(clip_bounds.y());
    let right = (source_image.x() + source_image.width())
        .min(clip_bounds.x() + clip_bounds.width());
    let bottom = (source_image.y() + source_image.height())
        .min(clip_bounds.y() + clip_bounds.height());
    if right <= left || bottom <= top {
        return None;
    }
    Some((
        source_image,
        gtk::graphene::Rect::new(left, top, right - left, bottom - top),
        source_content_fit,
    ))
}
