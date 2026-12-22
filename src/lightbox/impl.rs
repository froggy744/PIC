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

        let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
        backdrop.set_hexpand(true);
        backdrop.set_vexpand(true);
        backdrop.set_can_target(true);
        backdrop.add_css_class("lightbox-backdrop");
        root.set_child(Some(&backdrop));

        let display_texture_cache: DisplayTextureCache = Rc::new(RefCell::new(VecDeque::new()));
        let photos = Rc::new(RefCell::new(Vec::<PhotoObject>::new()));
        let index = Rc::new(Cell::new(0usize));
        let pane = ViewerPane::new(
            &root,
            photos.clone(),
            index.clone(),
            display_texture_cache.clone(),
        );
        // Full-resolution buffers (the developed RAW frame, native and
        // zoomed textures) live only while the viewer shows a photo
        // (`crate::full_resolution`); every close path hides the root.
        {
            let full_resolution: Rc<RefCell<Option<crate::full_resolution::FullResolutionUse>>> =
                Rc::default();
            let native_texture = pane.native_texture.clone();
            let display_texture_cache = display_texture_cache.clone();
            root.connect_notify_local(Some("visible"), move |root, _| {
                if root.is_visible() {
                    full_resolution
                        .borrow_mut()
                        .get_or_insert_with(crate::full_resolution::FullResolutionUse::acquire);
                    return;
                }
                native_texture.borrow_mut().take();
                let (fit_width, fit_height, ..) = viewer_decode_target(root, 0, false);
                let released =
                    display_texture_cache_release_zoomed(&display_texture_cache, fit_width, fit_height);
                viewer_trace(format!("cache_release_zoomed bytes={released}"));
                full_resolution.borrow_mut().take();
            });
        }
        let pane_id = pane.id;
        let picture = pane.picture.clone();
        let picture_viewport = pane.picture_viewport.clone();
        let zoom_pointer = pane.zoom_pointer.clone();
        let pending_one_to_one_anchor = pane.pending_one_to_one_anchor.clone();
        let one_to_one_active = pane.one_to_one_active.clone();
        let native_texture = pane.native_texture.clone();
        let native_quality_pending = pane.native_quality_pending.clone();
        let zoom_render_debounce = pane.zoom_render_debounce.clone();
        let zoom_render_lease = pane.zoom_render_lease.clone();
        let zoom = pane.zoom.clone();
        let applied_native_scale = pane.applied_native_scale.clone();
        let load_generation = pane.load_generation.clone();
        let decode_cancel = pane.decode_cancel.clone();
        let offline = pane.offline.clone();
        let last_width = Rc::new(Cell::new(0i32));
        let last_height = Rc::new(Cell::new(0i32));
        let last_surface_scale = Rc::new(Cell::new(0.0));
        let opening_fit_pending = Rc::new(Cell::new(false));
        let key_navigation_ready = Rc::new(Cell::new(true));
        let wheel_navigation = Rc::new(RefCell::new(WheelNavigationState::default()));
        let photo_changed: PhotoChangedHandler = Rc::new(RefCell::new(None));
        let one_to_one_sync: OneToOneSyncHandler = Rc::new(RefCell::new(None));
        let zoom_sync: ZoomSyncHandler = Rc::new(RefCell::new(None));
        let context_menu: ContextMenuHandler = Rc::new(RefCell::new(None));
        let collection_navigation: CollectionNavigationHandler = Rc::new(RefCell::new(None));
        let close_started: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let close_prepare: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let close_ready: Rc<RefCell<Option<Rc<dyn Fn() -> bool>>>> = Rc::new(RefCell::new(None));
        let close_generation = Rc::new(Cell::new(0_u64));
        let close_in_progress = Rc::new(Cell::new(false));
        let handoff_in_progress = Rc::new(Cell::new(false));
        let handoff_companions: Rc<RefCell<Vec<gtk::Widget>>> = Rc::new(RefCell::new(Vec::new()));
        let embedded_close: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let photo_ready: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let close_requested: Rc<dyn Fn()> = {
            let embedded_close = embedded_close.clone();
            let weak_root = root.downgrade();
            let started = close_started.clone();
            let prepare = close_prepare.clone();
            let ready = close_ready.clone();
            let generation = close_generation.clone();
            let closing = close_in_progress.clone();
            let load_generation = load_generation.clone();
            let decode_cancel = decode_cancel.clone();
            let zoom_render_lease = zoom_render_lease.clone();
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
                if !root.is_visible() || closing.replace(true) {
                    return;
                }
                if let Some(started) = started.borrow().as_ref() {
                    started();
                }
                // A closing viewer must not apply a late decode or prefetch.
                cancel_lightbox_prefetch();
        crate::thumbnail::release_viewer_full_decode(pane_id);
                load_generation.set(load_generation.get().wrapping_add(1));
                if let Some(active) = decode_cancel.borrow_mut().take() {
                    active.cancel();
                }
                if let Some(active) = zoom_render_lease.borrow_mut().take() {
                    active.cancel();
                }
                // Prepare the selected grid tile while the viewer still covers it.
                if let Some(prepare) = prepare.borrow().as_ref() {
                    prepare();
                }
                if !root.is_visible() {
                    closing.set(false);
                    return;
                }
                if !root.is_mapped() {
                    root.set_visible(false);
                    return;
                }
                let serial = generation.get().wrapping_add(1);
                generation.set(serial);
                let generation_for_tick = generation.clone();
                let ready_for_tick = ready.clone();
                let started = Cell::new(None::<std::time::Instant>);
                root.add_tick_callback(move |root, _| {
                    if !root.is_visible() || generation_for_tick.get() != serial {
                        return glib::ControlFlow::Break;
                    }
                    if !ready_for_tick.borrow().as_ref().is_none_or(|ready| ready()) {
                        return glib::ControlFlow::Continue;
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
        let one_to_one_for_visibility = one_to_one_active.clone();
        let zoom_for_visibility = zoom.clone();
        let applied_for_visibility = applied_native_scale.clone();
        let picture_for_visibility = picture.clone();
        let viewport_for_visibility = picture_viewport.clone();
        let close_generation_for_visibility = close_generation.clone();
        let close_in_progress_for_visibility = close_in_progress.clone();
        let offline_for_visibility = offline.clone();
        let zoom_render_lease_for_visibility = zoom_render_lease.clone();
        root.connect_visible_notify(move |root| {
            if !root.is_visible() {
                // The viewer now owns its context menu overlay. Dismiss it
                // through the shared manager before tearing down viewer
                // overlays, so an invisible menu cannot retain stale state
                // when the next photo is opened.
                crate::window::dismiss_active_photo_context_menu();
                // An aborted fade must never affect the next photo opening.
                close_generation_for_visibility.set(
                    close_generation_for_visibility.get().wrapping_add(1),
                );
                close_in_progress_for_visibility.set(false);
                root.set_opacity(1.0);
                offline_for_visibility.disconnect();
                offline_for_visibility.online();
                if let Some(active) = zoom_render_lease_for_visibility.borrow_mut().take() {
                    active.cancel();
                }
                let mut child = root.first_child();
                while let Some(widget) = child {
                    child = widget.next_sibling();
                    if widget.widget_name() == "lightbox-open-transition" {
                        lightbox_open_trace("transition_cancel reason=lightbox_hidden");
                        root.remove_overlay(&widget);
                    } else if widget.has_css_class("photo-context-menu") {
                        // Emergency cleanup of orphan menus must also update
                        // GtkOverlay's own overlay-child tracking.
                        root.remove_overlay(&widget);
                    }
                }
                one_to_one_for_visibility.set(false);
                set_zoom_state(&zoom_for_visibility, &applied_for_visibility, 0.0);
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
            let inside_picture = inside_picture || inside(&[crate::navigator::CSS_CLASS]);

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
        let opening_fit_pending_for_fit = opening_fit_pending.clone();
        let zoom_for_fit = zoom.clone();
        let applied_native_scale_for_fit = applied_native_scale.clone();

        root.add_tick_callback(move |root, _| {
            if !root.is_visible() {
                return glib::ControlFlow::Continue;
            }
            // The one-shot opening callback owns geometry until it has used
            // the clicked thumbnail's oriented axes. The generic resize path
            // has only catalog dimensions while the decode is pending.
            if opening_fit_pending_for_fit.get() {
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
                // Fit mode follows the window. Manual zoom does not: 125%
                // must remain 125% while only the viewport grows/shrinks.
                //
                // The internal zoom is fit-relative for layout, so preserve
                // the current native-image scale first, then recompute only
                // the fit-relative multiplier for the new viewport.
                let mut resize_zoom = zoom_for_fit.get();
                if resize_zoom > 0.0 {
                    if let Some(photo) = photos_for_fit.borrow().get(index_for_fit.get()).cloned() {
                        let (intrinsic_width, intrinsic_height) =
                            picture_intrinsic_dimensions(&picture_for_fit);

                        let native_scale = if applied_native_scale_for_fit.get() > 0.0 {
                            applied_native_scale_for_fit.get()
                        } else if old_width > 0 && old_height > 0 {
                            let old_fit_scale = presentation_fit_scale(
                                &photo,
                                old_width,
                                old_height,
                                intrinsic_width,
                                intrinsic_height,
                                if old_surface_scale > 0.0 {
                                    old_surface_scale
                                } else {
                                    current_surface_scale
                                },
                            );
                            old_fit_scale * resize_zoom
                        } else {
                            let current_fit_scale = presentation_fit_scale(
                                &photo,
                                width,
                                height,
                                intrinsic_width,
                                intrinsic_height,
                                current_surface_scale,
                            );
                            current_fit_scale * resize_zoom
                        };

                        let new_fit_scale = presentation_fit_scale(
                            &photo,
                            width,
                            height,
                            intrinsic_width,
                            intrinsic_height,
                            current_surface_scale,
                        );
                        resize_zoom = native_scale / new_fit_scale.max(f64::EPSILON);
                        zoom_for_fit.set(resize_zoom);
                        applied_native_scale_for_fit.set(native_scale);
                    }
                }

                last_width_for_fit.set(width);
                last_height_for_fit.set(height);
                last_surface_scale_for_fit.set(current_surface_scale);

                zoom_trace(format!(
                    "resize_tick old={}x{} new={}x{} zoom={resize_zoom:.6} applied_native={:.6} picture_req={:?}",
                    old_width,
                    old_height,
                    width,
                    height,
                    applied_native_scale_for_fit.get(),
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
                if let Some(anchor) = scale_anchor {
                    let (picture_width, picture_height) = picture_for_fit.size_request();
                    prime_viewport_for_picture_size(
                        &viewport_for_fit,
                        picture_width,
                        picture_height,
                    );
                    apply_viewport_zoom_anchor(&picture_for_fit, &viewport_for_fit, anchor);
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

        let photos_for_scroll = photos.clone();
        let index_for_scroll = index.clone();
        let picture_for_scroll = picture.clone();
        let viewport_for_scroll = picture_viewport.clone();
        let root_for_scroll = root.clone();
        let zoom_for_scroll = zoom.clone();
        let applied_for_scroll = applied_native_scale.clone();
        let display_texture_cache_for_scroll = display_texture_cache.clone();
        let native_quality_pending_for_scroll = native_quality_pending.clone();
        let zoom_render_debounce_for_scroll = zoom_render_debounce.clone();
        let zoom_render_lease_for_scroll = zoom_render_lease.clone();
        let one_to_one_for_scroll = one_to_one_active.clone();
        let zoom_pointer_for_scroll = zoom_pointer.clone();
        let one_to_one_sync_for_scroll = one_to_one_sync.clone();
        let zoom_sync_for_scroll = zoom_sync.clone();
        let wheel_navigation_for_scroll = wheel_navigation.clone();
        let wheel_dispatch_slot: Rc<RefCell<Option<Rc<dyn Fn(usize, i32)>>>> =
            Rc::new(RefCell::new(None));

        let wheel_dispatch: Rc<dyn Fn(usize, i32)> = {
            let offline = offline.clone();
            let photos = photos.clone();
            let index = index.clone();
            let picture = picture.clone();
            let root = root.clone();
            let zoom = zoom.clone();
            let applied_native_scale = applied_native_scale.clone();
            let generation = load_generation.clone();
            let decode_cancel = decode_cancel.clone();
            let photo_changed = photo_changed.clone();
            let viewport = picture_viewport.clone();
            let pending_one_to_one_anchor = pending_one_to_one_anchor.clone();
            let native_texture = native_texture.clone();
            let native_quality_pending = native_quality_pending.clone();
            let zoom_render_lease = zoom_render_lease.clone();
            let display_cache = display_texture_cache.clone();
            let one_to_one = one_to_one_active.clone();
            let key_navigation_ready = key_navigation_ready.clone();
            let wheel_navigation = wheel_navigation.clone();
            let dispatch_slot = wheel_dispatch_slot.clone();
            let index_for_settled = index.clone();
            let wheel_navigation_for_settled = wheel_navigation.clone();
            let settled: Rc<dyn Fn()> = Rc::new(move || {
                let Some(target) = wheel_navigation_for_settled
                    .borrow_mut()
                    .take_pending_target()
                else {
                    return;
                };
                let current = index_for_settled.get();
                if target == current {
                    return;
                }
                let direction = if target < current { -1 } else { 1 };
                viewer_trace(format!(
                    "navigation_dispatch source=wheel_coalesced from_index={} to_index={} direction={direction}",
                    current, target
                ));
                if let Some(dispatch) = dispatch_slot.borrow().as_ref() {
                    dispatch(target, direction);
                }
            });
            Rc::new(move |next, direction| {
                // Wheel requests own their completion state. If this replaces
                // an arrow request, restore arrow readiness immediately so a
                // subsequent key press retains its established behavior.
                key_navigation_ready.set(true);
                wheel_navigation.borrow_mut().begin(direction);
                index.set(next);
                set_zoom_state(&zoom, &applied_native_scale, 0.0);
                one_to_one.set(false);
                if let Some(active) = zoom_render_lease.borrow_mut().take() {
                    active.cancel();
                }
                native_texture.borrow_mut().take();
                // A pending native-quality request belongs to the photo that
                // just left the viewer. The completion path checks identity
                // before applying, so the new photo may start its own request.
                native_quality_pending.set(false);
                reset_viewport(&viewport);
                let (fit_geometry_fixed, cache_hit) = prepare_navigation_photo(
                    &picture,
                    photos.borrow().get(next),
                    &root,
                    zoom.get(),
                    &display_cache,
                );
                viewer_trace(format!(
                    "infobar_update source=wheel index={} uri={}",
                    next,
                    viewer_trace_uri(&photos.borrow()[next].path()),
                ));
                notify_photo_changed(&photo_changed, &photos.borrow(), next);
                let expected_generation = generation.get().wrapping_add(1);
                generation.set(expected_generation);
                show_photo(
                    pane_id,
                    &picture,
                    &photos.borrow(),
                    next,
                    &root,
                    zoom.clone(),
                    generation.clone(),
                    expected_generation,
                    decode_cancel.clone(),
                    &viewport,
                    pending_one_to_one_anchor.clone(),
                    native_texture.clone(),
                    display_cache.clone(),
                    fit_geometry_fixed,
                    cache_hit,
                    None,
                    Some(settled.clone()),
                    None,
                    None,
                    offline.clone(),
                );
                schedule_lightbox_prefetch(
                    photos.clone(),
                    next,
                    direction,
                    root.clone(),
                    zoom.clone(),
                    display_cache.clone(),
                    generation.clone(),
                );
            })
        };
        wheel_dispatch_slot.replace(Some(wheel_dispatch.clone()));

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
                let anchor = capture_viewport_zoom_anchor(
                    &picture_for_scroll,
                    &viewport_for_scroll,
                    zoom_pointer_for_scroll.get(),
                );
                let was_one_to_one = one_to_one_for_scroll.replace(false);
                // Ctrl+wheel and the InfoBar slider share native-image scale
                // semantics. Fit is the lower bound, 100% is the native-pixel
                // midpoint, and the upper bound matches the slider's right
                // endpoint.
                if was_one_to_one {
                    picture_for_scroll.set_can_shrink(true);
                    if let Some(handler) = one_to_one_sync_for_scroll.borrow().as_ref() {
                        handler(false);
                    }
                }

                let Some(photo) = photos_for_scroll.borrow().get(index_for_scroll.get()).cloned()
                else {
                    return glib::Propagation::Stop;
                };
                let (intrinsic_width, intrinsic_height) =
                    picture_intrinsic_dimensions(&picture_for_scroll);
                let fit_scale = presentation_fit_scale(
                    &photo,
                    root_for_scroll.width(),
                    root_for_scroll.height(),
                    intrinsic_width,
                    intrinsic_height,
                    surface_scale(&picture_for_scroll),
                );
                let current_scale = current_native_zoom_scale(
                    was_one_to_one,
                    zoom_for_scroll.get(),
                    fit_scale,
                );
                let next_scale = ctrl_wheel_next_scale(current_scale, fit_scale, dy);

                zoom_trace(format!(
                    "ctrl_wheel dy={dy:.3} fit={fit_scale:.6} current_native={current_scale:.6} next_native={next_scale:.6} zoom_before={:.6} picture_req={:?} alloc={}x{}",
                    zoom_for_scroll.get(),
                    picture_for_scroll.size_request(),
                    picture_for_scroll.width(),
                    picture_for_scroll.height(),
                ));

                if next_scale <= fit_scale * 1.001 {
                    zoom_for_scroll.set(0.0);
                    applied_for_scroll.set(0.0);
                    if let Some(active) = zoom_render_lease_for_scroll.borrow_mut().take() {
                        active.cancel();
                    }
                    if let Some(photo) = photos_for_scroll.borrow().get(index_for_scroll.get()) {
                        restore_fit_texture(
                            &picture_for_scroll,
                            photo,
                            &root_for_scroll,
                            &display_texture_cache_for_scroll,
                        );
                    }
                } else {
                    zoom_for_scroll.set(next_scale / fit_scale.max(f64::EPSILON));
                    // Ctrl+wheel knows the native scale it landed on, so the
                    // record stays exact and a slider reporting the same value
                    // is still correctly treated as a repeat.
                    applied_for_scroll.set(next_scale);
                }

                fit_centered_picture(
                    &picture_for_scroll,
                    &viewport_for_scroll,
                    &photos_for_scroll.borrow(),
                    index_for_scroll.get(),
                    root_for_scroll.width(),
                    root_for_scroll.height(),
                    zoom_for_scroll.get(),
                    "ctrl-wheel",
                );
                apply_viewport_zoom_anchor(
                    &picture_for_scroll,
                    &viewport_for_scroll,
                    anchor,
                );
                if zoom_for_scroll.get() > 0.0 {
                    ensure_zoom_texture(
                        pane_id,
                        &picture_for_scroll,
                        &root_for_scroll,
                        photos_for_scroll.clone(),
                        index_for_scroll.clone(),
                        zoom_for_scroll.clone(),
                        one_to_one_for_scroll.clone(),
                        display_texture_cache_for_scroll.clone(),
                        native_quality_pending_for_scroll.clone(),
                        zoom_render_debounce_for_scroll.clone(),
                        zoom_render_lease_for_scroll.clone(),
                        &photo,
                    );
                }
                trace_lightbox_after_paint(
                    &root_for_scroll,
                    &picture_for_scroll,
                    &viewport_for_scroll,
                    "ctrl_wheel_settled",
                    None,
                );

                if let Some(handler) = zoom_sync_for_scroll.borrow().as_ref() {
                    handler(if zoom_for_scroll.get() == 0.0 {
                        0.0
                    } else {
                        next_scale
                    });
                }
                return glib::Propagation::Stop;
            }
            if dy == 0.0 || !root_for_scroll.is_visible() {
                return glib::Propagation::Proceed;
            }

            viewer_trace(format!("wheel_event dy={dy}"));

            let len = photos_for_scroll.borrow().len();
            if len == 0 {
                return glib::Propagation::Stop;
            }

            let direction = if dy < 0.0 { -1 } else { 1 };
            let current = index_for_scroll.get();
            if wheel_navigation_for_scroll.borrow().active_direction != 0 {
                let mut state = wheel_navigation_for_scroll.borrow_mut();
                if state.active_direction != 0 && state.active_direction != direction {
                    state.cancel();
                    let next = navigation_step(current, direction, len);
                    drop(state);
                    if next != current {
                        viewer_trace(format!(
                            "navigation_dispatch source=wheel_reversal from_index={} to_index={} direction={direction}",
                            current, next
                        ));
                        wheel_dispatch(next, direction);
                    }
                } else if let Some(target) = state.queue_step(current, direction, len) {
                    viewer_trace(format!(
                        "wheel_accumulate current_index={} target_index={} direction={direction}",
                        current, target
                    ));
                }
                return glib::Propagation::Stop;
            }

            let next = navigation_step(current, direction, len);
            if next != current {
                viewer_trace(format!(
                    "navigation_dispatch source=wheel from_index={} to_index={} direction={direction}",
                    current, next
                ));
                wheel_dispatch(next, direction);
            }

            glib::Propagation::Stop
        });
        root.add_controller(scroll);

        let key = gtk::EventControllerKey::new();
        // Capture before focused children can consume the event, so Escape always closes the lightbox.
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        let root_for_escape = root.clone();
        let close_for_escape = close_requested.clone();
        let picture_for_key = picture.clone();
        let photos_for_key = photos.clone();
        let index_for_key = index.clone();
        let zoom_for_key = zoom.clone();
        let applied_for_key = applied_native_scale.clone();
        let generation_for_key = load_generation.clone();
        let cancel_for_key = decode_cancel.clone();
        let offline_for_key = offline.clone();
        let photo_changed_for_key = photo_changed.clone();
        let viewport_for_key = picture_viewport.clone();
        let native_texture_for_key = native_texture.clone();
        let display_cache_for_key = display_texture_cache.clone();
        let one_to_one_for_key = one_to_one_active.clone();
        let one_to_one_sync_for_key = one_to_one_sync.clone();
        let zoom_pointer_for_key = zoom_pointer.clone();
        let pending_anchor_for_key = pending_one_to_one_anchor.clone();
        let collection_navigation_for_key = collection_navigation.clone();
        let key_navigation_ready_for_key = key_navigation_ready.clone();
        let wheel_navigation_for_key = wheel_navigation.clone();

        key.connect_key_pressed(move |_, key, _, modifiers| {
            // A plain + or - is typing (issue #316): zoom needs Shift, or
            // Ctrl on layouts whose + or - is not on a shifted key.
            let zoom_held = modifiers.intersects(
                gtk::gdk::ModifierType::SHIFT_MASK | gtk::gdk::ModifierType::CONTROL_MASK,
            );
            if (key == gtk::gdk::Key::Escape || key == gtk::gdk::Key::BackSpace)
                && root_for_escape.is_visible()
            {
                close_for_escape();
                glib::Propagation::Stop
            } else if zoom_held
                && matches!(
                    key,
                    gtk::gdk::Key::plus | gtk::gdk::Key::equal | gtk::gdk::Key::KP_Add
                )
            {
                let anchor = capture_viewport_zoom_anchor(
                    &picture_for_key,
                    &viewport_for_key,
                    zoom_pointer_for_key.get(),
                );
                let was_one_to_one = one_to_one_for_key.replace(false);
                if was_one_to_one {
                    picture_for_key.set_can_shrink(true);
                    if let Some(handler) = one_to_one_sync_for_key.borrow().as_ref() {
                        handler(false);
                    }
                }
                let fit_scale = photos_for_key
                    .borrow()
                    .get(index_for_key.get())
                    .map(|photo| {
                        let (intrinsic_width, intrinsic_height) =
                            picture_intrinsic_dimensions(&picture_for_key);
                        presentation_fit_scale(
                            photo,
                            root_for_escape.width(),
                            root_for_escape.height(),
                            intrinsic_width,
                            intrinsic_height,
                            surface_scale(&picture_for_key),
                        )
                    })
                    .unwrap_or(1.0);
                let current = if was_one_to_one {
                    1.0 / fit_scale.max(f64::EPSILON)
                } else if zoom_for_key.get() <= 0.0 {
                    1.0
                } else {
                    zoom_for_key.get()
                };
                // Cap the internal (fit-relative) zoom at the same native
                // magnification the slider and wheel allow.
                let max_internal = LIGHTBOX_MAX_ZOOM_FACTOR / fit_scale.max(f64::EPSILON);
                set_zoom_state(
                    &zoom_for_key,
                    &applied_for_key,
                    (current * 1.15).min(max_internal),
                );
                fit_picture(
                    &picture_for_key,
                    &photos_for_key.borrow(),
                    index_for_key.get(),
                    root_for_escape.width(),
                    root_for_escape.height(),
                    zoom_for_key.get(),
                    "key",
                );
                let (picture_width, picture_height) = picture_for_key.size_request();
                prime_viewport_for_picture_size(&viewport_for_key, picture_width, picture_height);
                apply_viewport_zoom_anchor(&picture_for_key, &viewport_for_key, anchor);
                glib::Propagation::Stop
            } else if zoom_held
                && matches!(
                    key,
                    gtk::gdk::Key::minus
                        | gtk::gdk::Key::underscore
                        | gtk::gdk::Key::KP_Subtract
                )
            {
                let anchor = capture_viewport_zoom_anchor(
                    &picture_for_key,
                    &viewport_for_key,
                    zoom_pointer_for_key.get(),
                );
                let was_one_to_one = one_to_one_for_key.replace(false);
                if was_one_to_one {
                    picture_for_key.set_can_shrink(true);
                    if let Some(handler) = one_to_one_sync_for_key.borrow().as_ref() {
                        handler(false);
                    }
                }
                let fit_scale = photos_for_key
                    .borrow()
                    .get(index_for_key.get())
                    .map(|photo| {
                        let (intrinsic_width, intrinsic_height) =
                            picture_intrinsic_dimensions(&picture_for_key);
                        presentation_fit_scale(
                            photo,
                            root_for_escape.width(),
                            root_for_escape.height(),
                            intrinsic_width,
                            intrinsic_height,
                            surface_scale(&picture_for_key),
                        )
                    })
                    .unwrap_or(1.0);
                let current = if was_one_to_one {
                    1.0 / fit_scale.max(f64::EPSILON)
                } else if zoom_for_key.get() <= 0.0 {
                    1.0
                } else {
                    zoom_for_key.get()
                };
                set_zoom_state(&zoom_for_key, &applied_for_key, (current * 0.87).max(0.25));
                fit_picture(
                    &picture_for_key,
                    &photos_for_key.borrow(),
                    index_for_key.get(),
                    root_for_escape.width(),
                    root_for_escape.height(),
                    zoom_for_key.get(),
                    "key",
                );
                let (picture_width, picture_height) = picture_for_key.size_request();
                prime_viewport_for_picture_size(&viewport_for_key, picture_width, picture_height);
                apply_viewport_zoom_anchor(&picture_for_key, &viewport_for_key, anchor);
                glib::Propagation::Stop
            } else if key == gtk::gdk::Key::_0 {
                set_zoom_state(&zoom_for_key, &applied_for_key, 0.0);
                if let Some(photo) = photos_for_key.borrow().get(index_for_key.get()) {
                    restore_fit_texture(
                        &picture_for_key,
                        photo,
                        &root_for_escape,
                        &display_cache_for_key,
                    );
                }
                fit_picture(
                    &picture_for_key,
                    &photos_for_key.borrow(),
                    index_for_key.get(),
                    root_for_escape.width(),
                    root_for_escape.height(),
                    0.0,
                    "key",
                );
                glib::Propagation::Stop
            } else if key == gtk::gdk::Key::_1 {
                set_zoom_state(&zoom_for_key, &applied_for_key, 1.0);
                fit_picture(
                    &picture_for_key,
                    &photos_for_key.borrow(),
                    index_for_key.get(),
                    root_for_escape.width(),
                    root_for_escape.height(),
                    1.0,
                    "key",
                );
                glib::Propagation::Stop
            } else if key == gtk::gdk::Key::Left || key == gtk::gdk::Key::Right {
                // Arrow navigation never inherits an accumulated wheel target.
                // Its one-step readiness behavior remains otherwise unchanged.
                wheel_navigation_for_key.borrow_mut().cancel();
                if !key_navigation_ready_for_key.get() {
                    return glib::Propagation::Stop;
                }
                let len = photos_for_key.borrow().len();
                if len == 0 {
                    return glib::Propagation::Stop;
                }

                let current = index_for_key.get();
                let direction = if key == gtk::gdk::Key::Left { -1 } else { 1 };
                let next = navigation_step(current, direction, len);

                if next != current {
                    key_navigation_ready_for_key.set(false);
                    index_for_key.set(next);
                    set_zoom_state(&zoom_for_key, &applied_for_key, 0.0);
                    one_to_one_for_key.set(false);
                    native_texture_for_key.borrow_mut().take();
                    reset_viewport(&viewport_for_key);
                    let (fit_geometry_fixed, cache_hit) = prepare_navigation_photo(
                        &picture_for_key,
                        photos_for_key.borrow().get(next),
                        &root_for_escape,
                        zoom_for_key.get(),
                        &display_cache_for_key,
                    );
                    notify_photo_changed(&photo_changed_for_key, &photos_for_key.borrow(), next);
                    let generation = generation_for_key.get().wrapping_add(1);
                    generation_for_key.set(generation);
                    show_photo(
                        pane_id,
                        &picture_for_key,
                        &photos_for_key.borrow(),
                        next,
                        &root_for_escape,
                        zoom_for_key.clone(),
                        generation_for_key.clone(),
                        generation,
                        cancel_for_key.clone(),
                        &viewport_for_key,
                        pending_anchor_for_key.clone(),
                        native_texture_for_key.clone(),
                        display_cache_for_key.clone(),
                        fit_geometry_fixed,
                        cache_hit,
                        Some(key_navigation_ready_for_key.clone()),
                        None,
                        None,
                        None,
                        offline_for_key.clone(),
                    );
                    schedule_lightbox_prefetch(
                        photos_for_key.clone(),
                        next,
                        direction,
                        root_for_escape.clone(),
                        zoom_for_key.clone(),
                        display_cache_for_key.clone(),
                        generation_for_key.clone(),
                    );
                }
                glib::Propagation::Stop
            } else if key == gtk::gdk::Key::Up || key == gtk::gdk::Key::Down {
                let direction = if key == gtk::gdk::Key::Up { -1 } else { 1 };
                if let Some(handler) = collection_navigation_for_key.borrow().as_ref() {
                    handler(direction);
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            } else {
                glib::Propagation::Proceed
            }
        });
        root.add_controller(key);

        {
            let offline = offline.clone();
            let picture = picture.clone();
            let photos = photos.clone();
            let index = index.clone();
            let zoom = zoom.clone();
            let generation = load_generation.clone();
            let cancel = decode_cancel.clone();
            let viewport = picture_viewport.clone();
            let pending_anchor = pending_one_to_one_anchor.clone();
            let native = native_texture.clone();
            let cache = display_texture_cache.clone();
            let ready = key_navigation_ready.clone();
            let wheel = wheel_navigation.clone();
            root.add_tick_callback(move |root, _| {
                if root.is_visible() && offline.retry_requested.replace(false) {
                    wheel.borrow_mut().cancel();
                    let next = generation.get().wrapping_add(1);
                    generation.set(next);
                    show_photo(
                        pane_id,
                        &picture,
                        &photos.borrow(),
                        index.get(),
                        root,
                        zoom.clone(),
                        generation.clone(),
                        next,
                        cancel.clone(),
                        &viewport,
                        pending_anchor.clone(),
                        native.clone(),
                        cache.clone(),
                        false,
                        false,
                        Some(ready.clone()),
                        None,
                        None,
                        None,
                        offline.clone(),
                    );
                }
                glib::ControlFlow::Continue
            });
        }
        Self {
            pane,
            root,
            backdrop,
            photos,
            index,
            last_width,
            last_height,
            opening_fit_pending,
            key_navigation_ready,
            wheel_navigation,
            photo_changed,
            photos_changed: RefCell::new(None),
            one_to_one_sync,
            zoom_sync,
            context_menu,
            collection_navigation,
            close_requested,
            close_started,
            close_prepare,
            close_ready,
            close_generation,
            close_in_progress,
            handoff_in_progress,
            handoff_companions,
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
        self.photo_changed.replace(Some(Box::new(handler)));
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

    pub fn set_one_to_one_sync_handler(&self, handler: impl Fn(bool) + 'static) {
        self.one_to_one_sync.replace(Some(Box::new(handler)));
    }

    pub fn set_zoom_sync_handler(&self, handler: impl Fn(f64) + 'static) {
        self.zoom_sync.replace(Some(Box::new(handler)));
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

    /// Reset the viewer's zoom to a fit-relative value and invalidate the record
    /// of the last applied native scale. See `set_zoom_state`.
    fn set_zoom(&self, value: f64) {
        set_zoom_state(&self.pane.zoom, &self.pane.applied_native_scale, value);
    }

    /// Set the lightbox by native-image scale. 0.0 is Fit; 1.0 is true
    /// 100%, and values above 1.0 are magnified.
    pub fn set_manual_zoom_scale(&self, native_scale: f64) {
        self.apply_manual_zoom_scale(native_scale, true, "reset");
    }

    /// Slider input applies the requested scale immediately, exactly like
    /// Ctrl+wheel and the zoom keys: one geometry write per event, coalesced
    /// by GTK into a single layout per frame. There is no separate render
    /// transform, no base scale to remember and no deferred commit, so the
    /// image on screen is always at the scale the slider asked for. The
    /// range-change anchor keeps the visual centre fixed while that geometry
    /// is laid out, in the same frame the geometry changes.
    pub fn request_slider_zoom(&self, native_scale: f64) {
        zoom_trace(format!(
            "request_slider native_req={native_scale:.6} applied_native={:.6} zoom={:.6} root={}x{} picture_req={:?} picture_alloc={}x{} hadj={:.1}/{:.1}/{:.1} vadj={:.1}/{:.1}/{:.1}",
            self.pane.applied_native_scale.get(),
            self.pane.zoom.get(),
            self.root.width(),
            self.root.height(),
            self.pane.picture.size_request(),
            self.pane.picture.width(),
            self.pane.picture.height(),
            self.pane.picture_viewport.hadjustment().value(),
            self.pane.picture_viewport.hadjustment().upper(),
            self.pane.picture_viewport.hadjustment().page_size(),
            self.pane.picture_viewport.vadjustment().value(),
            self.pane.picture_viewport.vadjustment().upper(),
            self.pane.picture_viewport.vadjustment().page_size(),
        ));
        // A GtkScale keeps reporting its value while the pointer is held still
        // on the trough, and each report would otherwise redo the metadata
        // lookup, the fit maths and the size write for a scale that is already
        // on screen. Dropping the repeat here also keeps a held slider from
        // re-queuing work between frames.
        let previous = self.pane.applied_native_scale.get();
        if (previous - native_scale).abs() <= f64::EPSILON {
            return;
        }
        // The slider already displays the requested value, so echoing it back
        // through zoom_sync would only fight the drag.
        self.apply_manual_zoom_scale(native_scale, false, "slider");
    }

    fn ensure_zoom_texture(&self, photo: &PhotoObject) {
        ensure_zoom_texture(
            self.pane.id,
            &self.pane.picture,
            &self.root,
            self.photos.clone(),
            self.index.clone(),
            self.pane.zoom.clone(),
            self.pane.one_to_one_active.clone(),
            self.pane.display_texture_cache.clone(),
            self.pane.native_quality_pending.clone(),
            self.pane.zoom_render_debounce.clone(),
            self.pane.zoom_render_lease.clone(),
            photo,
        );
    }

    fn apply_manual_zoom_scale(&self, native_scale: f64, notify_zoom_sync: bool, source: &str) {
        if !self.root.is_visible() {
            return;
        }
        let commit_started = std::time::Instant::now();
        let anchor = capture_viewport_zoom_anchor(
            &self.pane.picture,
            &self.pane.picture_viewport,
            self.pane.zoom_pointer.get(),
        );

        // Do not enter the expensive special 1:1/native-texture mode merely
        // because a continuous slider crosses 100%. The geometry is still
        // exactly native-size at scale 1.0; the explicit 1:1 button keeps its
        // existing dedicated decode path.
        if self.pane.one_to_one_active.replace(false) {
            self.pane.picture.set_can_shrink(true);
            if let Some(handler) = self.one_to_one_sync.borrow().as_ref() {
                handler(false);
            }
        }

        let Some(photo) = self.photos.borrow().get(self.index.get()).cloned() else {
            return;
        };
        let (intrinsic_width, intrinsic_height) = picture_intrinsic_dimensions(&self.pane.picture);
        let fit_scale = presentation_fit_scale(
            &photo,
            self.root.width(),
            self.root.height(),
            intrinsic_width,
            intrinsic_height,
            surface_scale(&self.pane.picture),
        );
        zoom_trace(format!(
            "apply_manual source={source} native_req={native_scale:.6} fit={fit_scale:.6} intrinsic={}x{} root={}x{} current_zoom={:.6} applied_native={:.6}",
            intrinsic_width,
            intrinsic_height,
            self.root.width(),
            self.root.height(),
            self.pane.zoom.get(),
            self.pane.applied_native_scale.get(),
        ));

        if native_scale <= 0.0 || native_scale <= fit_scale * 1.001 {
            self.set_zoom(0.0);
            if let Some(active) = self.pane.zoom_render_lease.borrow_mut().take() {
                active.cancel();
            }
            restore_fit_texture(
                &self.pane.picture,
                &photo,
                &self.root,
                &self.pane.display_texture_cache,
            );
            fit_picture(
                &self.pane.picture,
                &self.photos.borrow(),
                self.index.get(),
                self.root.width(),
                self.root.height(),
                0.0,
                source,
            );
            // Fitted geometry never overflows the viewport, so GTK clamps the
            // scroll range to nothing and centres by alignment. Writing the
            // origin here as well would only race the range change that is
            // about to do the same thing.
            if notify_zoom_sync {
                if let Some(handler) = self.zoom_sync.borrow().as_ref() {
                    handler(0.0);
                }
            }
            return;
        }

        let native_scale = native_scale.clamp(fit_scale, LIGHTBOX_MAX_ZOOM_FACTOR);
        self.pane.zoom.set(native_scale / fit_scale.max(f64::EPSILON));
        // This path knows the native scale it landed on, so the record stays
        // exact: only `set_zoom` (fit and 1:1) has to invalidate it.
        self.pane.applied_native_scale.set(native_scale);

        fit_picture(
            &self.pane.picture,
            &self.photos.borrow(),
            self.index.get(),
            self.root.width(),
            self.root.height(),
            self.pane.zoom.get(),
            source,
        );

        // Publish the matching scroll ranges now, before GTK's queued layout:
        // the anchor below is clamped to the range, and a range that changes
        // later re-centres the photo. A slider can also issue a new picture
        // size every frame, and no frame may mix the old range with the new
        // allocation. Ctrl+wheel primes ranges through fit_centered_picture in
        // its controller callback.
        let (picture_width, picture_height) = self.pane.picture.size_request();
        prime_viewport_for_picture_size(
            &self.pane.picture_viewport,
            picture_width,
            picture_height,
        );
        apply_viewport_zoom_anchor(&self.pane.picture, &self.pane.picture_viewport, anchor);

        self.ensure_zoom_texture(&photo);
        zoom_trace(format!(
            "slider_geometry source={source} native={native_scale:.5} fit={fit_scale:.5} zoom={:.5} commit_us={}",
            self.pane.zoom.get(),
            commit_started.elapsed().as_micros(),
        ));
        if notify_zoom_sync {
            if let Some(handler) = self.zoom_sync.borrow().as_ref() {
                handler(native_scale);
            }
        }
    }

    pub fn current_fit_scale(&self) -> f64 {
        let Some(photo) = self.photos.borrow().get(self.index.get()).cloned() else {
            return 1.0;
        };
        let (intrinsic_width, intrinsic_height) = picture_intrinsic_dimensions(&self.pane.picture);
        presentation_fit_scale(
            &photo,
            self.root.width(),
            self.root.height(),
            intrinsic_width,
            intrinsic_height,
            surface_scale(&self.pane.picture),
        )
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
        self.pane.one_to_one_active.get()
    }

    pub fn current_manual_zoom_scale(&self) -> f64 {
        if self.pane.one_to_one_active.get() {
            return 1.0;
        }
        if self.pane.zoom.get() <= 0.0 {
            return 0.0;
        }
        let Some(photo) = self.photos.borrow().get(self.index.get()).cloned() else {
            return 0.0;
        };
        let (intrinsic_width, intrinsic_height) = picture_intrinsic_dimensions(&self.pane.picture);
        presentation_fit_scale(
            &photo,
            self.root.width(),
            self.root.height(),
            intrinsic_width,
            intrinsic_height,
            surface_scale(&self.pane.picture),
        ) * self.pane.zoom.get()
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

    /// Toggle native-pixel presentation while remembering the previous zoom.
    /// A negative zoom is reserved for this temporary 1:1 mode.
    pub fn set_one_to_one(&self, enabled: bool) {
        // A viewer handing off to the editor holds its last frame.
        if self.handoff_in_progress.get() {
            return;
        }
        if self.pane.one_to_one_active.get() == enabled {
            return;
        }
        if !enabled {
            crate::photo_loading::set_active(&self.pane.raw_loading_spinner, false);
        }
        if enabled {
            let photo_fits = self
                .photos
                .borrow()
                .get(self.index.get())
                .is_some_and(|photo| {
                    photo_fits_lightbox(
                        photo,
                        &self.pane.picture,
                        self.pane.picture_viewport.width(),
                        self.pane.picture_viewport.height(),
                        surface_scale(&self.pane.picture_viewport),
                    )
                });
            if photo_fits {
                if let Some(handler) = self.one_to_one_sync.borrow().as_ref() {
                    handler(false);
                }
                return;
            }
        }

        let anchor = enabled.then(|| {
            capture_viewport_zoom_anchor(
                &self.pane.picture,
                &self.pane.picture_viewport,
                self.pane.zoom_pointer.get(),
            )
        });
        self.pane.pending_one_to_one_anchor.set(anchor);

        self.pane.one_to_one_active.set(enabled);
        if enabled {
            if let Some(active) = self.pane.zoom_render_lease.borrow_mut().take() {
                active.cancel();
            }
        }
        if let Some(handler) = self.one_to_one_sync.borrow().as_ref() {
            handler(enabled);
        }
        if let Some(handler) = self.zoom_sync.borrow().as_ref() {
            handler(if enabled { 1.0 } else { 0.0 });
        }
        // Keep the Fit preview at its existing size while native pixels load.
        // The native texture can be smaller than its pixel dimensions in GTK
        // logical units on HiDPI surfaces while still mapping 1:1 physically.
        self.pane.picture.set_can_shrink(true);
        self.pane.picture_viewport
            .set_cursor_from_name(if enabled { Some("grab") } else { None });

        if enabled {
            if self.pane.zoom.get() != -1.0 {
                self.pane.zoom_before_one_to_one.set(self.pane.zoom.get());
                self.set_zoom(-1.0);
            }

            // Reuse the already decoded native texture when possible. This
            // makes repeated 1:1 toggles instantaneous instead of decoding
            // the same source again every time.
            let cached = self.pane.native_texture.borrow().clone();
            let current = self
                .photos
                .borrow()
                .get(self.index.get())
                .map(|photo| (photo.path(), photo.mtime(), photo.size_bytes(), photo.rotation(), photo.edit_recipe()));

            if let (Some(cache), Some((path, mtime, size_bytes, rotation, edit_recipe))) = (cached, current) {
                if cache.path == path
                    && cache.mtime == mtime
                    && cache.size_bytes == size_bytes
                    && cache.rotation == rotation
                    && cache.edit_recipe == edit_recipe
                {
                    crate::photo_loading::set_active(&self.pane.raw_loading_spinner, false);
                    self.pane.picture.set_can_shrink(true);
                    self.pane.picture.set_paintable(Some(&cache.texture));
                    fit_centered_picture(
                        &self.pane.picture,
                        &self.pane.picture_viewport,
                        &self.photos.borrow(),
                        self.index.get(),
                        self.root.width(),
                        self.root.height(),
                        -1.0,
                        "one-to-one",
                    );
                    if let Some(anchor) = anchor {
                        apply_viewport_zoom_anchor(
                            &self.pane.picture,
                            &self.pane.picture_viewport,
                            anchor,
                        );
                        self.pane.pending_one_to_one_anchor.set(None);
                    }
                    self.pane.picture.queue_resize();
                    self.pane.picture_viewport.queue_resize();
                    trace_lightbox_after_paint(
                        &self.root,
                        &self.pane.picture,
                        &self.pane.picture_viewport,
                        "one_to_one_settled_cached",
                        None,
                    );
                    return;
                }
            }
            // Retain the Fit paintable and its geometry while the native decode
            // runs. render.rs replaces both with the full-resolution image in
            // the same main-thread completion, avoiding a blank intermediate frame.
        } else {
            // 1:1 off always returns to fit-to-window.
            self.pane.pending_one_to_one_anchor.set(None);
            self.set_zoom(0.0);
            let photo = self.photos.borrow().get(self.index.get()).cloned();
            let restored_fit = photo.as_ref().is_some_and(|photo| {
                restore_fit_texture(
                    &self.pane.picture,
                    photo,
                    &self.root,
                    &self.pane.display_texture_cache,
                )
            });
            fit_picture(
                &self.pane.picture,
                &self.photos.borrow(),
                self.index.get(),
                self.root.width(),
                self.root.height(),
                0.0,
                if restored_fit {
                    "one-to-one-off-cache"
                } else {
                    "one-to-one-off"
                },
            );
            self.pane.picture.queue_resize();
            self.pane.picture_viewport.queue_resize();
            reset_viewport(&self.pane.picture_viewport);
            if !restored_fit && self.root.is_visible() {
                self.refresh_current();
            }
            return;
        }

        if self.root.is_visible() {
            self.refresh_current();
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

    fn open_internal(
        &self,
        photos: Vec<PhotoObject>,
        selected: usize,
        source: Option<(gtk::Widget, gtk::gdk::Paintable)>,
    ) {
        let honeycomb_source = source
            .as_ref()
            .is_some_and(|(widget, _)| widget.has_css_class("honeycomb-tile"));
        let honeycomb_open = honeycomb_source && self.root.settings().is_gtk_enable_animations();
        let source = if honeycomb_source {
            None
        } else {
            source
        };
        clear_opening_transition_overlays(&self.root);
        // A rapid reopen invalidates an unfinished close-fade callback.
        self.close_generation
            .set(self.close_generation.get().wrapping_add(1));
        self.close_in_progress.set(false);
        self.end_handoff();
        self.root.set_opacity(1.0);
        self.photos.replace(photos);

        let len = self.photos.borrow().len();
        if len == 0 {
            return;
        }

        self.index.set(selected.min(len - 1));
        if let Some(active) = self.pane.zoom_render_lease.borrow_mut().take() {
            active.cancel();
        }
        self.set_zoom(0.0);
        self.pane.zoom_before_one_to_one.set(0.0);
        self.pane.one_to_one_active.set(false);
        if let Some(handler) = self.zoom_sync.borrow().as_ref() {
            handler(0.0);
        }
        self.key_navigation_ready.set(true);
        self.wheel_navigation.borrow_mut().cancel();
        self.pane.native_texture.borrow_mut().take();
        self.pane.native_quality_pending.set(false);
        reset_viewport(&self.pane.picture_viewport);
        notify_photo_changed(&self.photo_changed, &self.photos.borrow(), self.index.get());
        self.last_width.set(0);
        self.last_height.set(0);
        self.opening_fit_pending.set(true);
        let generation = self.pane.load_generation.get().wrapping_add(1);
        self.pane.load_generation.set(generation);
        lightbox_open_trace(format!(
            "request generation={generation} selected={} photos={} source_available={} source_dims={:?}",
            self.index.get(),
            len,
            source.is_some(),
            source.as_ref().map(|(_, paintable)| {
                (paintable.intrinsic_width(), paintable.intrinsic_height())
            }),
        ));

        // Shared-element opens fade the backdrop in under the moving thumbnail.
        // Instant opens keep the established presentation unchanged.
        if source.is_some() || honeycomb_open {
            self.backdrop.set_opacity(0.0);
            self.pane.picture.set_opacity(0.0);
        } else {
            self.backdrop.set_opacity(1.0);
            self.pane.picture.set_opacity(1.0);
        }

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
        let offline = self.pane.offline.clone();
        let picture = self.pane.picture.clone();
        let photos = self.photos.clone();
        let index = self.index.clone();
        let zoom = self.pane.zoom.clone();
        let current_generation = self.pane.load_generation.clone();
        let decode_cancel = self.pane.decode_cancel.clone();
        let picture_viewport = self.pane.picture_viewport.clone();
        let pending_one_to_one_anchor = self.pane.pending_one_to_one_anchor.clone();
        let native_texture = self.pane.native_texture.clone();
        let display_texture_cache = self.pane.display_texture_cache.clone();
        let backdrop_for_transition = self.backdrop.clone();
        let last_width_for_open = self.last_width.clone();
        let last_height_for_open = self.last_height.clone();
        let opening_fit_pending_for_open = self.opening_fit_pending.clone();
        let opening_decode_result = Rc::new(Cell::new(None::<bool>));
        let opening_decode_result_for_open = opening_decode_result.clone();
        let opening_decode_ready = Rc::new(RefCell::new(None::<Rc<dyn Fn()>>));
        let opening_decode_ready_for_open = opening_decode_ready.clone();
        let source_for_transition = Rc::new(RefCell::new(source));
        let source_for_first_frame = source_for_transition.clone();
        let pane_id = self.pane.id;
        let photo_ready_for_open = self.photo_ready.clone();
        self.root.add_tick_callback(move |root, _| {
            if !root.is_visible() || current_generation.get() != generation {
                lightbox_open_trace(format!(
                    "allocation_cancel generation={generation} current={} visible={}",
                    current_generation.get(),
                    root.is_visible(),
                ));
                return glib::ControlFlow::Break;
            }
            if root.width() <= 0 || root.height() <= 0 {
                return glib::ControlFlow::Continue;
            }
            lightbox_open_trace(format!(
                "allocated generation={generation} root={}x{} root_mapped={} picture={}x{} source_available={}",
                root.width(),
                root.height(),
                root.is_mapped(),
                picture.width(),
                picture.height(),
                source_for_first_frame.borrow().is_some(),
            ));

            let (preview_geometry_fixed, cache_hit) = prepare_navigation_photo(
                &picture,
                photos.borrow().get(index.get()),
                root,
                zoom.get(),
                &display_texture_cache,
            );
            show_photo(
                pane_id,
                &picture,
                &photos.borrow(),
                index.get(),
                root,
                zoom.clone(),
                current_generation.clone(),
                generation,
                decode_cancel.clone(),
                &picture_viewport,
                pending_one_to_one_anchor.clone(),
                native_texture.clone(),
                display_texture_cache.clone(),
                // Keep existing geometry only when a matching cached preview
                // or shared-element source established it. Without either,
                // let the decoded image set its true native size on completion.
                preview_geometry_fixed || source_for_first_frame.borrow().is_some(),
                cache_hit,
                None,
                None,
                Some(opening_decode_result_for_open.clone()),
                Some(opening_decode_ready_for_open.clone()),
                offline.clone(),
            );
            fit_picture(
                &picture,
                &photos.borrow(),
                index.get(),
                root.width(),
                root.height(),
                zoom.get(),
                "open",
            );

            // The catalog may still contain pre-migration sensor dimensions
            // for an EXIF-rotated RAW. The clicked thumbnail is already in
            // display orientation, so use its intrinsic axes to choose the
            // destination orientation before the animation begins. The full
            // decode then replaces pixels without changing this geometry.
            if let Some((_, source_paintable)) = source_for_first_frame.borrow().as_ref() {
                if let Some(photo) = photos.borrow().get(index.get()) {
                    set_fit_geometry_from_intrinsic(
                        &picture,
                        photo,
                        root,
                        zoom.get(),
                        source_paintable.intrinsic_width(),
                        source_paintable.intrinsic_height(),
                    );
                }
            }

            // The one-shot opening callback has now fitted the real picture
            // for this exact viewport. Mark that allocation as handled before
            // the persistent resize callback runs. Otherwise that callback
            // performs a second fit from stale catalog axes while the real
            // paintable is still empty, overwriting the source-oriented RAW
            // destination during the 200 ms transition.
            last_width_for_open.set(root.width());
            last_height_for_open.set(root.height());
            opening_fit_pending_for_open.set(false);

            if let Some((source_widget, source_paintable)) =
                source_for_first_frame.borrow_mut().take()
            {
                if let Some((source_bounds, source_clip, source_content_fit)) =
                    lightbox_transition_source_geometry(
                        &source_widget,
                        root.upcast_ref::<gtk::Widget>(),
                    )
                {
                    let dest_width = picture.width_request().max(1);
                    let dest_height = picture.height_request().max(1);
                    if source_bounds.width() > 1.0
                        && source_bounds.height() > 1.0
                        && dest_width > 1
                        && dest_height > 1
                    {
                        // The tile's paintable is the cached JPEG thumbnail,
                        // which lost a PNG's alpha and paints black where the
                        // source is transparent. The viewer decode is RGBA, so
                        // swap the decoded texture into the moving overlay as
                        // soon as it is available; the animated geometry is
                        // untouched.
                        let transition = OpeningTransitionImage::new(
                            source_paintable.clone(),
                            source_content_fit,
                            source_bounds.width().round() as i32,
                            source_bounds.height().round() as i32,
                        );
                        transition.set_widget_name("lightbox-open-transition");
                        if picture.has_css_class("photo-grid") {
                            transition.add_css_class("photo-grid");
                        }
                        transition.set_halign(gtk::Align::Fill);
                        transition.set_valign(gtk::Align::Fill);
                        transition.set_hexpand(true);
                        transition.set_vexpand(true);
                        transition.set_can_target(false);
                        transition.set_geometry(
                            source_bounds.x() as f64,
                            source_bounds.y() as f64,
                            source_bounds.width().round() as i32,
                            source_bounds.height().round() as i32,
                            source_clip.x() as f64,
                            source_clip.y() as f64,
                            source_clip.width() as f64,
                            source_clip.height() as f64,
                        );
                        root.add_overlay(&transition);
                        root.set_measure_overlay(&transition, false);
                        let start_x = source_bounds.x() as f64;
                        let start_y = source_bounds.y() as f64;
                        let start_w = source_bounds.width() as f64;
                        let start_h = source_bounds.height() as f64;
                        let viewport_bounds = picture_viewport
                            .compute_bounds(root)
                            .filter(|bounds| bounds.width() > 1.0 && bounds.height() > 1.0)
                            .unwrap_or_else(|| {
                                gtk::graphene::Rect::new(
                                    0.0,
                                    0.0,
                                    root.width() as f32,
                                    root.height() as f32,
                                )
                            });
                        let end_w = dest_width as f64;
                        let end_h = dest_height as f64;
                        let end_x = viewport_bounds.x() as f64
                            + (viewport_bounds.width() as f64 - end_w) * 0.5;
                        let end_y = viewport_bounds.y() as f64
                            + (viewport_bounds.height() as f64 - end_h) * 0.5;
                        let start_geometry = [
                            start_x,
                            start_y,
                            start_w,
                            start_h,
                            source_clip.x() as f64,
                            source_clip.y() as f64,
                            source_clip.width() as f64,
                            source_clip.height() as f64,
                        ];
                        let target_geometry = [
                            end_x,
                            end_y,
                            end_w,
                            end_h,
                            viewport_bounds.x() as f64,
                            viewport_bounds.y() as f64,
                            viewport_bounds.width() as f64,
                            viewport_bounds.height() as f64,
                        ];
                        let tween_state = Rc::new(RefCell::new((
                            start_geometry,
                            target_geometry,
                            0.0_f64,
                        )));
                        lightbox_open_trace(format!(
                            "overlay_created generation={generation} source_mapped={} source_visible={} source_frame={start_x:.1},{start_y:.1} {start_w:.1}x{start_h:.1} source_clip={:.1},{:.1} {:.1}x{:.1} source_content_fit={source_content_fit:?} source_dims={}x{} target={end_x:.1},{end_y:.1} {end_w:.1}x{end_h:.1} root={}x{} root_mapped={} picture_request={}x{} decode_result={:?}",
                            source_widget.is_mapped(),
                            source_widget.is_visible(),
                            source_clip.x(),
                            source_clip.y(),
                            source_clip.width(),
                            source_clip.height(),
                            source_paintable.intrinsic_width(),
                            source_paintable.intrinsic_height(),
                            root.width(),
                            root.height(),
                            root.is_mapped(),
                            picture.width_request(),
                            picture.height_request(),
                            opening_decode_result.get(),
                        ));
                        let started = Rc::new(Cell::new(None::<Instant>));
                        let first_frame_logged = Rc::new(Cell::new(false));
                        if let Some(clock) = root.frame_clock() {
                            let started_after_paint = started.clone();
                            let first_frame_logged_after_paint = first_frame_logged.clone();
                            let weak_root = root.downgrade();
                            let weak_transition = transition.downgrade();
                            let generation_for_paint = current_generation.clone();
                            let signal = Rc::new(RefCell::new(None));
                            let signal_for_paint = signal.clone();
                            let handler = clock.connect_after_paint(move |clock| {
                                if let (Some(root), Some(transition)) =
                                    (weak_root.upgrade(), weak_transition.upgrade())
                                {
                                    if root.is_visible()
                                        && generation_for_paint.get() == generation
                                        && !first_frame_logged_after_paint.replace(true)
                                    {
                                        started_after_paint.set(Some(Instant::now()));
                                        lightbox_open_trace(format!(
                                            "gtk_frame_after_paint generation={generation} transition={}x{} widget_snapshots={} source_bounds={}x{} frame_time_us={} frame_counter={}",
                                            transition.width(),
                                            transition.height(),
                                            transition.snapshot_count(),
                                            start_w.round() as i32,
                                            start_h.round() as i32,
                                            clock.frame_time(),
                                            clock.frame_counter(),
                                        ));
                                    }
                                }
                                if let Some(handler) = signal_for_paint.borrow_mut().take() {
                                    clock.disconnect(handler);
                                }
                            });
                            signal.replace(Some(handler));
                            clock.request_phase(gtk::gdk::FrameClockPhase::AFTER_PAINT);
                        }
                        let picture_for_transition = picture.clone();
                        let viewport_for_transition = picture_viewport.clone();
                        let backdrop = backdrop_for_transition.clone();
                        let root_for_transition = root.clone();
                        let generation_for_transition = current_generation.clone();
                        let decode_result_for_transition = opening_decode_result.clone();
                        let animation_finished = Rc::new(Cell::new(false));
                        let handoff_started = Rc::new(Cell::new(false));
                        let transition_completed = Rc::new(Cell::new(false));
                        let tween_for_transition = tween_state.clone();
                        let tick_count = Cell::new(0u32);
                        let ready_result = opening_decode_result.clone();
                        let ready_animation_finished = animation_finished.clone();
                        let ready_handoff_started = handoff_started.clone();
                        let ready_transition_completed = transition_completed.clone();
                        let ready_generation = current_generation.clone();
                        let ready_root = root.downgrade();
                        let ready_transition = transition.downgrade();
                        let ready_picture = picture.clone();
                        let ready_callback: Rc<dyn Fn()> = Rc::new(move || {
                            let Some(decoded) = ready_result.get() else {
                                return;
                            };
                            let (Some(root), Some(transition)) =
                                (ready_root.upgrade(), ready_transition.upgrade())
                            else {
                                return;
                            };
                            start_open_transition_handoff(
                                transition,
                                ready_picture.clone(),
                                root,
                                ready_generation.clone(),
                                generation,
                                decoded,
                                ready_animation_finished.clone(),
                                ready_handoff_started.clone(),
                                ready_transition_completed.clone(),
                            );
                        });
                        opening_decode_ready.replace(Some(ready_callback.clone()));
                        if opening_decode_result.get().is_some() {
                            ready_callback();
                        }
                        lightbox_open_trace(format!(
                            "transition_start generation={generation} duration_ms=200 easing=cubic_out"
                        ));

                        transition.add_tick_callback(move |transition, _| {
                            const OPEN_TRANSITION_MS: f64 = 200.0;
                            if !root_for_transition.is_visible()
                                || generation_for_transition.get() != generation
                            {
                                lightbox_open_trace(format!(
                                    "transition_cancel generation={generation} current={} visible={}",
                                    generation_for_transition.get(),
                                    root_for_transition.is_visible(),
                                ));
                                root_for_transition.remove_overlay(transition);
                                return glib::ControlFlow::Break;
                            }
                            let start = started.get().unwrap_or_else(|| {
                                let now = Instant::now();
                                started.set(Some(now));
                                now
                            });
                            let linear = (start.elapsed().as_secs_f64() * 1000.0
                                / OPEN_TRANSITION_MS).clamp(0.0, 1.0);
                            let current_viewport = viewport_for_transition
                                .compute_bounds(&root_for_transition)
                                .filter(|bounds| bounds.width() > 1.0 && bounds.height() > 1.0)
                                .unwrap_or_else(|| {
                                    gtk::graphene::Rect::new(
                                        0.0,
                                        0.0,
                                        root_for_transition.width() as f32,
                                        root_for_transition.height() as f32,
                                    )
                                });
                            let target_width = picture_for_transition.width_request().max(1) as f64;
                            let target_height = picture_for_transition.height_request().max(1) as f64;
                            let latest_target = [
                                current_viewport.x() as f64
                                    + (current_viewport.width() as f64 - target_width) * 0.5,
                                current_viewport.y() as f64
                                    + (current_viewport.height() as f64 - target_height) * 0.5,
                                target_width,
                                target_height,
                                current_viewport.x() as f64,
                                current_viewport.y() as f64,
                                current_viewport.width() as f64,
                                current_viewport.height() as f64,
                            ];
                            let mut state = tween_for_transition.borrow_mut();
                            if open_geometry_changed(state.1, latest_target) {
                                let (from, to, segment_start) = *state;
                                let denominator = (1.0 - segment_start).max(f64::EPSILON);
                                let segment_progress = ((linear - segment_start) / denominator)
                                    .clamp(0.0, 1.0);
                                let segment_eased = 1.0 - (1.0 - segment_progress).powi(3);
                                state.0 = interpolate_open_geometry(from, to, segment_eased);
                                state.1 = latest_target;
                                state.2 = linear;
                            }
                            let (from, to, segment_start) = *state;
                            drop(state);
                            let denominator = (1.0 - segment_start).max(f64::EPSILON);
                            let segment_progress = if linear >= 1.0 {
                                1.0
                            } else {
                                ((linear - segment_start) / denominator).clamp(0.0, 1.0)
                            };
                            let segment_eased = 1.0 - (1.0 - segment_progress).powi(3);
                            let geometry = interpolate_open_geometry(from, to, segment_eased);
                            let [x, y, w, h, clip_x, clip_y, clip_width, clip_height] = geometry;
                            transition.set_geometry(
                                x,
                                y,
                                w.round().max(1.0) as i32,
                                h.round().max(1.0) as i32,
                                clip_x,
                                clip_y,
                                clip_width,
                                clip_height,
                            );
                            if std::env::var_os("PIC_LIGHTBOX_OPEN_TRACE").is_some() {
                                let tick = tick_count.get().wrapping_add(1);
                                tick_count.set(tick);
                                let (requested_width, requested_height) =
                                    transition.requested_frame_size();
                                let allocation_bounds = transition.compute_bounds(&root_for_transition);
                                lightbox_open_trace(format!(
                                    "gtk_animation_tick generation={generation} tick={tick} elapsed_ms={:.1} progress={linear:.3} position={x:.1},{y:.1} frame={w:.1}x{h:.1} allocation={}x{} allocation_bounds={:?} request={}x{} opacity={:.3}",
                                    start.elapsed().as_secs_f64() * 1000.0,
                                    transition.width(),
                                    transition.height(),
                                    allocation_bounds.map(|bounds| (bounds.x(), bounds.y(), bounds.width(), bounds.height())),
                                    requested_width,
                                    requested_height,
                                    transition.opacity(),
                                ));
                            }
                            backdrop.set_opacity(linear);
                            if linear < 1.0 {
                                return glib::ControlFlow::Continue;
                            }

                            // The thumbnail-to-decoded crossfade starts as soon
                            // as decoding finishes and overlaps this geometry
                            // animation. If decode is late, keep the thumbnail
                            // at the destination until that same crossfade ends.
                            animation_finished.set(true);
                            backdrop.set_opacity(1.0);
                            if let Some(decoded) = decode_result_for_transition.get() {
                                start_open_transition_handoff(
                                    transition.clone(),
                                    picture_for_transition.clone(),
                                    root_for_transition.clone(),
                                    generation_for_transition.clone(),
                                    generation,
                                    decoded,
                                    animation_finished.clone(),
                                    handoff_started.clone(),
                                    transition_completed.clone(),
                                );
                                if transition.handoff_complete() {
                                    finish_open_transition(
                                        transition.clone(),
                                        picture_for_transition.clone(),
                                        root_for_transition.clone(),
                                        generation_for_transition.clone(),
                                        generation,
                                        decoded,
                                        transition_completed.clone(),
                                    );
                                }
                            }
                            glib::ControlFlow::Break
                        });
                    } else {
                        picture.set_opacity(1.0);
                        backdrop_for_transition.set_opacity(1.0);
                    }
                } else {
                    picture.set_opacity(1.0);
                    backdrop_for_transition.set_opacity(1.0);
                }
            } else if honeycomb_open {
                let ready_root = root.clone();
                let ready_picture = picture.clone();
                let ready_viewport = picture_viewport.clone();
                let ready_backdrop = backdrop_for_transition.clone();
                let ready_generation = current_generation.clone();
                let callback: Rc<dyn Fn()> = Rc::new(move || {
                    let root = ready_root.clone();
                    let picture = ready_picture.clone();
                    let viewport = ready_viewport.clone();
                    let backdrop = ready_backdrop.clone();
                    let generation_cell = ready_generation.clone();
                    // Decode completion can precede the final fit in show_photo.
                    glib::idle_add_local_once(move || {
                        start_honeycomb_open_transition(root, picture, viewport, backdrop, generation_cell, generation);
                    });
                });
                opening_decode_ready.replace(Some(callback.clone()));
                if opening_decode_result.get().is_some() {
                    callback();
                }
            } else {
                picture.set_opacity(1.0);
                backdrop_for_transition.set_opacity(1.0);
                let ready = photo_ready_for_open.borrow().clone();
                if let Some(ready) = ready {
                    let generation_cell = current_generation.clone();
                    let callback: Rc<dyn Fn()> = Rc::new(move || {
                        let ready = ready.clone();
                        let generation_cell = generation_cell.clone();
                        // The decode result can precede show_photo's final fit.
                        glib::idle_add_local_once(move || {
                            if generation_cell.get() == generation {
                                ready();
                            }
                        });
                    });
                    opening_decode_ready.replace(Some(callback.clone()));
                    if opening_decode_result.get().is_some() {
                        callback();
                    }
                }
            }
            glib::ControlFlow::Break
        });
        schedule_lightbox_prefetch(
            self.photos.clone(),
            self.index.get(),
            1,
            self.root.clone(),
            self.pane.zoom.clone(),
            self.pane.display_texture_cache.clone(),
            self.pane.load_generation.clone(),
        );
    }

    pub fn navigate_photo(&self, direction: i32) {
        self.wheel_navigation.borrow_mut().cancel();
        if !self.root.is_visible() || !self.key_navigation_ready.get() {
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
        let direction = if next < current { -1 } else { 1 };
        self.wheel_navigation.borrow_mut().cancel();
        self.key_navigation_ready.set(false);
        self.index.set(next);
        if let Some(active) = self.pane.zoom_render_lease.borrow_mut().take() {
            active.cancel();
        }
        self.set_zoom(0.0);
        self.pane.one_to_one_active.set(false);
        self.pane.native_texture.borrow_mut().take();
        self.pane.native_quality_pending.set(false);
        reset_viewport(&self.pane.picture_viewport);

        let (fit_geometry_fixed, cache_hit) = prepare_navigation_photo(
            &self.pane.picture,
            self.photos.borrow().get(next),
            &self.root,
            self.pane.zoom.get(),
            &self.pane.display_texture_cache,
        );

        notify_photo_changed(&self.photo_changed, &self.photos.borrow(), next);

        let generation = self.pane.load_generation.get().wrapping_add(1);
        self.pane.load_generation.set(generation);
        show_photo(
            self.pane.id,
            &self.pane.picture,
            &self.photos.borrow(),
            next,
            &self.root,
            self.pane.zoom.clone(),
            self.pane.load_generation.clone(),
            generation,
            self.pane.decode_cancel.clone(),
            &self.pane.picture_viewport,
            self.pane.pending_one_to_one_anchor.clone(),
            self.pane.native_texture.clone(),
            self.pane.display_texture_cache.clone(),
            fit_geometry_fixed,
            cache_hit,
            Some(self.key_navigation_ready.clone()),
            None,
            None,
            None,
            self.pane.offline.clone(),
        );
        schedule_lightbox_prefetch(
            self.photos.clone(),
            next,
            direction,
            self.root.clone(),
            self.pane.zoom.clone(),
            self.pane.display_texture_cache.clone(),
            self.pane.load_generation.clone(),
        );
    }

    /// Remove a photo from the lightbox collection while keeping the viewer
    /// on the nearest remaining photo. This is used when a photo leaves the
    /// collection currently being browsed (for example, removing a Favourite).
    pub fn remove_photo(&self, photo_id: i64) {
        let current = self.index.get();
        let (removed_position, remaining_len) = {
            let mut photos = self.photos.borrow_mut();
            let Some(position) = photos.iter().position(|photo| photo.id() == photo_id) else {
                return;
            };
            photos.remove(position);
            (position, photos.len())
        };

        if remaining_len == 0 {
            self.close();
            return;
        }

        // If an item before the displayed photo disappeared, compensate for
        // the shifted vector index. If the displayed photo itself disappeared,
        // keep the same slot so the next photo replaces it; for the old final
        // item this naturally selects the previous photo instead.
        let next = if removed_position < current {
            current.saturating_sub(1)
        } else if removed_position == current {
            current.min(remaining_len - 1)
        } else {
            current.min(remaining_len - 1)
        };
        self.index.set(next);

        // Removing a photo after the current one does not change what is on
        // screen. Only re-present when the displayed photo was removed.
        if removed_position != current || !self.root.is_visible() {
            self.photos_updated();
            return;
        }
        self.present_replacement(next);
    }

    /// The collection was sorted or filtered anew. The shown photo stays as
    /// it is, zoom included, while it is still in `photos`; otherwise the
    /// nearest remaining one is shown. Closes when nothing is left.
    pub fn replace_photos(&self, mut photos: Vec<PhotoObject>) {
        if !self.root.is_visible() || self.close_in_progress.get() || self.is_handing_off() {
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
        self.index.set(next);
        self.wheel_navigation.borrow_mut().cancel();
        if stays {
            self.photos_updated();
        } else {
            self.present_replacement(next);
        }
        // Its neighbours are other photos now.
        schedule_lightbox_prefetch(
            self.photos.clone(),
            next,
            1,
            self.root.clone(),
            self.pane.zoom.clone(),
            self.pane.display_texture_cache.clone(),
            self.pane.load_generation.clone(),
        );
    }

    /// Show the photo at `next` in place of one that left the collection.
    fn present_replacement(&self, next: usize) {
        self.set_zoom(0.0);
        self.pane.zoom_before_one_to_one.set(0.0);
        self.pane.one_to_one_active.set(false);
        self.pane.picture.set_can_shrink(true);
        self.pane.picture_viewport.set_cursor_from_name(None);
        self.pane.native_texture.borrow_mut().take();
        self.pane.native_quality_pending.set(false);
        reset_viewport(&self.pane.picture_viewport);

        let (fit_geometry_fixed, cache_hit) = prepare_navigation_photo(
            &self.pane.picture,
            self.photos.borrow().get(next),
            &self.root,
            self.pane.zoom.get(),
            &self.pane.display_texture_cache,
        );

        notify_photo_changed(&self.photo_changed, &self.photos.borrow(), next);

        let generation = self.pane.load_generation.get().wrapping_add(1);
        self.pane.load_generation.set(generation);
        show_photo(
            self.pane.id,
            &self.pane.picture,
            &self.photos.borrow(),
            next,
            &self.root,
            self.pane.zoom.clone(),
            self.pane.load_generation.clone(),
            generation,
            self.pane.decode_cancel.clone(),
            &self.pane.picture_viewport,
            self.pane.pending_one_to_one_anchor.clone(),
            self.pane.native_texture.clone(),
            self.pane.display_texture_cache.clone(),
            fit_geometry_fixed,
            cache_hit,
            None,
            None,
            None,
            None,
            self.pane.offline.clone(),
        );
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
        self.close_generation
            .set(self.close_generation.get().wrapping_add(1));
        self.close_in_progress.set(false);
        cancel_lightbox_prefetch();
        crate::thumbnail::release_viewer_full_decode(self.pane.id);
        // Invalidate an in-flight full-resolution decode as well as hiding
        // the viewer. A late worker result must not repopulate a closed view.
        self.pane.load_generation
            .set(self.pane.load_generation.get().wrapping_add(1));
        if let Some(active) = self.pane.decode_cancel.borrow_mut().take() {
            active.cancel();
        }
        if let Some(active) = self.pane.zoom_render_lease.borrow_mut().take() {
            active.cancel();
        }
        self.pane.one_to_one_active.set(false);
        self.pane.native_quality_pending.set(false);
        self.key_navigation_ready.set(true);
        self.wheel_navigation.borrow_mut().cancel();
        self.set_zoom(0.0);
        reset_viewport(&self.pane.picture_viewport);
        self.root.set_visible(false);
        // After hiding: the hidden-viewer listeners have already hidden the
        // companions, so restoring their opacity cannot show a half frame.
        self.end_handoff();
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
        let serial = self.close_generation.get().wrapping_add(1);
        self.close_generation.set(serial);
        // Escape and double click must not start a second close meanwhile.
        self.close_in_progress.set(true);
        self.handoff_in_progress.set(true);
        cancel_lightbox_prefetch();
        crate::thumbnail::release_viewer_full_decode(self.pane.id);
        // A late decode must not change the frame that is being handed off.
        self.pane.load_generation
            .set(self.pane.load_generation.get().wrapping_add(1));
        if let Some(active) = self.pane.decode_cancel.borrow_mut().take() {
            active.cancel();
        }
        if let Some(active) = self.pane.zoom_render_lease.borrow_mut().take() {
            active.cancel();
        }
        self.wheel_navigation.borrow_mut().cancel();
        // Input belongs to the page underneath from now on.
        self.root.set_can_target(false);
        if let Some(window) = self.root.root() {
            if window
                .focus()
                .is_some_and(|focus| focus == self.root.clone().upcast::<gtk::Widget>() || focus.is_ancestor(&self.root))
            {
                window.set_focus(None::<&gtk::Widget>);
            }
        }
        for companion in companions {
            companion.set_can_target(false);
        }
        self.handoff_companions.replace(companions.to_vec());

        let weak = Rc::downgrade(self);
        let requested = Instant::now();
        let fade_started = Cell::new(None::<Instant>);
        self.root.add_tick_callback(move |root, _| {
            let Some(lightbox) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            // open() or close() took over and already ended the handoff.
            if !root.is_visible() || lightbox.close_generation.get() != serial {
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
            root.set_opacity(opacity);
            for companion in lightbox.handoff_companions.borrow().iter() {
                companion.set_opacity(opacity);
            }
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
        self.handoff_in_progress.get()
    }

    fn end_handoff(&self) {
        if !self.handoff_in_progress.replace(false) {
            return;
        }
        self.root.set_can_target(true);
        for companion in self.handoff_companions.take() {
            companion.set_opacity(1.0);
            companion.set_can_target(true);
        }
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
        self.refresh_current_with_geometry(false);
    }

    /// Called after applying a new edit recipe (not a rotation). In 1:1,
    /// preserve the current pan when the edited native dimensions match
    /// the displayed canvas; applying a filter must not jump to the centre.
    pub fn refresh_current_after_edit(&self) {
        let preserve = self.pane.zoom.get() < 0.0 && self.photos.borrow()
            .get(self.index.get()).is_some_and(|photo| {
                // Compare the last actually displayed native recipe, not the
                // catalog dimensions: embedded RAW previews can be smaller
                // than their sensor metadata even at "1:1".
                self.pane.native_texture.borrow().as_ref().is_some_and(|cached| {
                    if cached.path != photo.path() || cached.mtime != photo.mtime()
                        || cached.size_bytes != photo.size_bytes() || cached.rotation != photo.rotation() {
                        return false;
                    }
                    let before = crate::edit::EditRecipe::decode(&cached.edit_recipe);
                    let after = crate::edit::EditRecipe::decode(&photo.edit_recipe());
                    before.crop == after.crop
                        && (before.straighten - after.straighten).abs() < 0.0001
                })
            });
        self.refresh_current_with_geometry(preserve);
    }

    fn refresh_current_with_geometry(&self, preserve_geometry: bool) {
        if !self.root.is_visible() || self.photos.borrow().is_empty() {
            return;
        }
        let generation = self.pane.load_generation.get().wrapping_add(1);
        self.pane.load_generation.set(generation);
        show_photo(
            self.pane.id,
            &self.pane.picture,
            &self.photos.borrow(),
            self.index.get(),
            &self.root,
            self.pane.zoom.clone(),
            self.pane.load_generation.clone(),
            generation,
            self.pane.decode_cancel.clone(),
            &self.pane.picture_viewport,
            self.pane.pending_one_to_one_anchor.clone(),
            self.pane.native_texture.clone(),
            self.pane.display_texture_cache.clone(),
            preserve_geometry,
            false,
            None,
            None,
            None,
            None,
            self.pane.offline.clone(),
        );
    }
}

fn clear_opening_transition_overlays(root: &gtk::Overlay) {
    let mut child = root.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if widget.widget_name() == "lightbox-open-transition" {
            root.remove_overlay(&widget);
        }
    }
}

fn open_geometry_changed(previous: [f64; 8], latest: [f64; 8]) -> bool {
    previous
        .iter()
        .zip(latest.iter())
        .any(|(previous, latest)| (previous - latest).abs() > 1.0)
}

fn interpolate_open_geometry(from: [f64; 8], to: [f64; 8], progress: f64) -> [f64; 8] {
    std::array::from_fn(|index| from[index] + (to[index] - from[index]) * progress)
}

fn start_honeycomb_open_transition(
    root: gtk::Overlay,
    picture: gtk::Picture,
    viewport: gtk::ScrolledWindow,
    backdrop: gtk::Box,
    generation: Rc<Cell<u64>>,
    expected_generation: u64,
) {
    if !root.is_visible() || generation.get() != expected_generation {
        return;
    }
    let Some(paintable) = picture.paintable() else {
        picture.set_opacity(1.0);
        backdrop.set_opacity(1.0);
        return;
    };
    let bounds = viewport.compute_bounds(&root).unwrap_or_else(|| {
        gtk::graphene::Rect::new(0.0, 0.0, root.width() as f32, root.height() as f32)
    });
    let width = picture.width_request().max(1) as f64;
    let height = picture.height_request().max(1) as f64;
    let center_x = bounds.x() as f64 + bounds.width() as f64 * 0.5;
    let center_y = bounds.y() as f64 + bounds.height() as f64 * 0.5;
    let transition = OpeningTransitionImage::new(
        paintable,
        gtk::ContentFit::Contain,
        width as i32,
        height as i32,
    );
    transition.set_widget_name("honeycomb-open-transition");
    transition.set_halign(gtk::Align::Fill);
    transition.set_valign(gtk::Align::Fill);
    transition.set_hexpand(true);
    transition.set_vexpand(true);
    transition.set_can_target(false);
    transition.set_opacity(0.0);
    root.add_overlay(&transition);
    root.set_measure_overlay(&transition, false);
    let started = Cell::new(None::<Instant>);
    transition.add_tick_callback(move |transition, _| {
        if !root.is_visible() || generation.get() != expected_generation {
            root.remove_overlay(transition);
            return glib::ControlFlow::Break;
        }
        let start = started.get().unwrap_or_else(|| {
            let now = Instant::now();
            started.set(Some(now));
            now
        });
        let progress = (start.elapsed().as_secs_f64() / 0.2).clamp(0.0, 1.0);
        let eased = progress * progress * (3.0 - 2.0 * progress);
        let scale = 0.97 + 0.03 * eased;
        let w = width * scale;
        let h = height * scale;
        transition.set_geometry(
            center_x - w * 0.5,
            center_y - h * 0.5,
            w.round() as i32,
            h.round() as i32,
            bounds.x() as f64,
            bounds.y() as f64,
            bounds.width() as f64,
            bounds.height() as f64,
        );
        transition.set_opacity(eased);
        backdrop.set_opacity(eased);
        if progress < 1.0 {
            return glib::ControlFlow::Continue;
        }
        picture.set_opacity(1.0);
        backdrop.set_opacity(1.0);
        root.remove_overlay(transition);
        glib::ControlFlow::Break
    });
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

fn start_open_transition_handoff(
    transition: OpeningTransitionImage,
    picture: gtk::Picture,
    root: gtk::Overlay,
    generation: Rc<Cell<u64>>,
    expected_generation: u64,
    decoded: bool,
    animation_finished: Rc<Cell<bool>>,
    handoff_started: Rc<Cell<bool>>,
    transition_completed: Rc<Cell<bool>>,
) {
    if handoff_started.replace(true) {
        return;
    }
    if !root.is_visible() || generation.get() != expected_generation {
        root.remove_overlay(&transition);
        return;
    }
    let has_fade = picture
        .paintable()
        .is_some_and(|paintable| transition.begin_handoff(paintable));
    lightbox_open_trace(format!(
        "decode_handoff_start generation={expected_generation} decoded={decoded} overlap_animation={}",
        !animation_finished.get(),
    ));
    if !has_fade {
        if animation_finished.get() {
            finish_open_transition(
                transition,
                picture,
                root,
                generation,
                expected_generation,
                decoded,
                transition_completed,
            );
        }
        return;
    }
    let started = Instant::now();
    let animation_finished_for_tick = animation_finished.clone();
    let transition_completed_for_tick = transition_completed.clone();
    transition.add_tick_callback(move |transition, _| {
        if !root.is_visible() || generation.get() != expected_generation {
            lightbox_open_trace(format!(
                "handoff_cancel generation={expected_generation} current={} visible={}",
                generation.get(),
                root.is_visible(),
            ));
            root.remove_overlay(transition);
            return glib::ControlFlow::Break;
        }
        let linear = (started.elapsed().as_secs_f64() * 1000.0 / 90.0).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - linear).powi(3);
        transition.set_handoff_progress(eased);
        if linear >= 1.0 {
            lightbox_open_trace(format!(
                "decode_handoff_complete generation={expected_generation} elapsed_ms={:.1}",
                started.elapsed().as_secs_f64() * 1000.0,
            ));
            if animation_finished_for_tick.get() {
                finish_open_transition(
                    transition.clone(),
                    picture.clone(),
                    root.clone(),
                    generation.clone(),
                    expected_generation,
                    decoded,
                    transition_completed_for_tick.clone(),
                );
            }
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn finish_open_transition(
    transition: OpeningTransitionImage,
    picture: gtk::Picture,
    root: gtk::Overlay,
    generation: Rc<Cell<u64>>,
    expected_generation: u64,
    decoded: bool,
    transition_completed: Rc<Cell<bool>>,
) {
    if transition_completed.replace(true)
        || !root.is_visible()
        || generation.get() != expected_generation
    {
        return;
    }
    if picture.paintable().is_none() {
        // Keep the visible tile as a last-resort display surface for corrupt
        // or unavailable originals; the root remains interactive afterward.
        // The normal online path always hands off to the decoded texture.
        let thumbnail = transition.current_paintable();
        picture.set_paintable(thumbnail.as_ref());
    }
    picture.set_opacity(1.0);
    root.remove_overlay(&transition);
    lightbox_open_trace(format!(
        "transition_complete generation={expected_generation} decoded={decoded} picture_alloc={}x{} picture_request={}x{} transition_snapshots={}",
        picture.width(),
        picture.height(),
        picture.width_request(),
        picture.height_request(),
        transition.snapshot_count(),
    ));
}
