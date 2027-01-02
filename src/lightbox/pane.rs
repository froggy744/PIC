/// One photo surface of the viewer: the picture in its pannable viewport, the
/// RAW loading spinner, the offline/corrupt badges and notice, and the zoom,
/// 1:1, pan and decode state that belong to the photo shown in it.
///
/// The lightbox owns one; Compare Mode will own two. Each pane has its own
/// load generation and decode leases, so one pane's navigation never makes
/// another pane's results stale, and its own [`ViewerPaneId`], under which
/// the process-wide foreground decode and retained full-size pixels are kept.
/// `root` is its host overlay, whose size is the viewport the decode targets
/// are sized for; the pane shows `photos[index]` (`show.rs`) at its zoom
/// (`zoom.rs`). Chrome (backdrop, navigation, keys, wheel, close fade, opening
/// transition) belongs to the pane's owner.
///
/// [`ViewerPaneId`]: crate::thumbnail::ViewerPaneId
#[derive(Clone)]
struct ViewerPane {
    id: crate::thumbnail::ViewerPaneId,
    root: gtk::Overlay,
    photos: Rc<RefCell<Vec<PhotoObject>>>,
    index: Rc<Cell<usize>>,
    offline: Rc<OfflinePresentation>,
    picture: gtk::Picture,
    picture_viewport: gtk::ScrolledWindow,
    opening: ViewerOpening,
    navigator: crate::navigator::Navigator,
    pub(super) raw_loading_spinner: gtk::Grid,
    zoom_pointer: Rc<Cell<Option<(f64, f64)>>>,
    pending_one_to_one_anchor: Rc<Cell<Option<ViewportZoomAnchor>>>,
    zoom: Rc<Cell<ViewerZoom>>,
    // Hears when 1:1 goes on or off, for the 1:1 button.
    one_to_one_sync: OneToOneSyncHandler,
    // Hears every zoom but the slider's own, see `ViewerZoom::reported`.
    zoom_sync: ZoomSyncHandler,
    // A normal viewer decode is only viewport-sized. The first manual zoom
    // starts one native-quality decode and shares it with every subsequent
    // slider event instead of spawning duplicate full-resolution work.
    native_quality_pending: Rc<Cell<bool>>,
    // Invalidate zoom-render timers as the requested size changes so only
    // the most recent size starts an expensive render after input settles.
    zoom_render_debounce: Rc<Cell<u64>>,
    zoom_render_lease: Rc<RefCell<Option<Arc<ViewerRequestLease>>>>,
    textures: ViewerTextures,
    load_generation: Rc<Cell<u64>>,
    // The newest show has not settled yet.
    loading: Rc<Cell<bool>>,
    // Runs when the newest show settles, whatever started it.
    settled: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    resize_debounce: Rc<Cell<u64>>,
    decode_cancel: Rc<RefCell<Option<Arc<ViewerRequestLease>>>>,
    /// Whether a RAW the user rests on is developed for Edit and 1:1. Not in
    /// Compare: its two photos would push each other's frame out.
    develops_ahead: Rc<Cell<bool>>,
    /// Plays the shown photo when it is a video.
    clip: Rc<crate::clip::player::ClipPlayer>,
}

impl ViewerPane {
    /// Build the pane and add its widgets to `root`, the host overlay: the
    /// picture viewport, the RAW spinner, then the offline badges and notice.
    /// It shows `photos[index]`; the offline badge reports that photo.
    fn new(
        root: &gtk::Overlay,
        backdrop: &gtk::Box,
        photos: Rc<RefCell<Vec<PhotoObject>>>,
        index: Rc<Cell<usize>>,
    ) -> Self {
        let picture = gtk::Picture::new();
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_hexpand(false);
        picture.set_vexpand(false);
        picture.set_halign(gtk::Align::Center);
        picture.set_valign(gtk::Align::Center);
        picture.set_can_target(true);
        picture.set_overflow(gtk::Overflow::Visible);
        picture.set_widget_name("lightbox-zoom-picture");
        picture.add_css_class("lightbox-picture");

        // Keep the image in a viewport so native-size presentation can be
        // larger than the window and remain pannable instead of being forced
        // back into the overlay's allocation.
        let picture_viewport = gtk::ScrolledWindow::new();
        picture_viewport.set_hexpand(true);
        picture_viewport.set_vexpand(true);
        picture_viewport.set_halign(gtk::Align::Fill);
        picture_viewport.set_valign(gtk::Align::Fill);
        picture_viewport.set_can_target(true);
        // Keep scrollbars hidden while keeping the viewport constrained to
        // the lightbox allocation. External gives us real scroll ranges
        // without drawing normal scrollbar UI.
        picture_viewport.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
        picture_viewport.set_child(Some(&picture));
        root.add_overlay(&picture_viewport);
        let zoom = Rc::new(Cell::new(ViewerZoom::Fit));
        let navigator = viewer_navigator(root, &picture, &picture_viewport, &photos, &index);
        let zoom_for_navigator = zoom.clone();
        navigator.set_at_fit(move || {
            matches!(
                zoom_for_navigator.get(),
                ViewerZoom::Fit | ViewerZoom::Framed(_)
            )
        });

        let raw_loading_spinner = crate::photo_loading::build();
        raw_loading_spinner.set_widget_name("lightbox-raw-loading-spinner");
        root.add_overlay(&raw_loading_spinner);

        // Keep the last point inside the image viewport. The 1:1 control is
        // outside the picture, so its click event cannot itself supply the
        // image point that should remain under the cursor after enlargement.
        let zoom_pointer = Rc::new(Cell::new(None));
        let motion = gtk::EventControllerMotion::new();
        motion.set_propagation_phase(gtk::PropagationPhase::Capture);
        let zoom_pointer_for_motion = zoom_pointer.clone();
        motion.connect_motion(move |_, x, y| {
            zoom_pointer_for_motion.set(Some((x, y)));
        });
        picture_viewport.add_controller(motion);
        let pending_one_to_one_anchor = Rc::new(Cell::new(None));

        let native_quality_pending = Rc::new(Cell::new(false));
        let zoom_render_debounce = Rc::new(Cell::new(0));
        let zoom_render_lease: Rc<RefCell<Option<Arc<ViewerRequestLease>>>> =
            Rc::new(RefCell::new(None));

        // Native-size 1:1 panning. Keep the drag gesture on the picture itself:
        // that is the widget under the pointer, while the ScrolledWindow owns
        // the adjustments that actually move the visible region.
        //
        // Do not manually claim the sequence here. The drag gesture is grouped
        // with the existing double-click gesture below, so a double-click can
        // still close the lightbox while a genuine drag pans the native image.
        let drag_start_h = Rc::new(Cell::new(0.0));
        let drag_start_v = Rc::new(Cell::new(0.0));
        // True for the duration of a pan so drag_update ignores stale events
        // after the gesture was denied.
        let pan_active = Rc::new(Cell::new(false));
        let trace_updates = Rc::new(Cell::new(0u32));
        let pan_drag = gtk::GestureDrag::new();
        pan_drag.set_button(1);
        pan_drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        pan_drag.set_exclusive(true);

        let pan_active_for_drag_begin = pan_active.clone();
        let viewport_for_drag_begin = picture_viewport.clone();
        let drag_start_h_begin = drag_start_h.clone();
        let drag_start_v_begin = drag_start_v.clone();
        let root_for_drag_begin = root.clone();
        let picture_for_drag_begin = picture.clone();
        let trace_updates_begin = trace_updates.clone();
        pan_drag.connect_drag_begin(move |gesture, x, y| {
            trace_updates_begin.set(0);
            trace_lightbox_geometry(
                &root_for_drag_begin,
                &picture_for_drag_begin,
                &viewport_for_drag_begin,
                "drag_begin",
                Some((x, y)),
            );
            // Pan whenever the image overflows the viewport: zoomed in via
            // Ctrl+wheel as well as 1:1, not 1:1 only.
            let hadj = viewport_for_drag_begin.hadjustment();
            let vadj = viewport_for_drag_begin.vadjustment();
            let scrollable =
                hadj.upper() - hadj.page_size() > 1.0 || vadj.upper() - vadj.page_size() > 1.0;
            if !scrollable {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }

            // The controller is attached to the stationary image viewport,
            // so the gesture coordinates are already local to that viewport.
            let inside_viewport = x >= 0.0
                && y >= 0.0
                && x < viewport_for_drag_begin.width() as f64
                && y < viewport_for_drag_begin.height() as f64;

            if !inside_viewport {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }

            pan_active_for_drag_begin.set(true);
            drag_start_h_begin.set(hadj.value());
            drag_start_v_begin.set(vadj.value());
            viewport_for_drag_begin.set_cursor_from_name(Some("grabbing"));
        });

        let pan_active_for_drag_update = pan_active.clone();
        let viewport_for_drag_update = picture_viewport.clone();
        let drag_start_h_update = drag_start_h.clone();
        let drag_start_v_update = drag_start_v.clone();
        let root_for_drag_update = root.clone();
        let picture_for_drag_update = picture.clone();
        let trace_updates_update = trace_updates.clone();
        pan_drag.connect_drag_update(move |gesture, offset_x, offset_y| {
            if !pan_active_for_drag_update.get() {
                return;
            }

            let hadj = viewport_for_drag_update.hadjustment();
            let vadj = viewport_for_drag_update.vadjustment();
            let max_h = (hadj.upper() - hadj.page_size()).max(hadj.lower());
            let max_v = (vadj.upper() - vadj.page_size()).max(vadj.lower());

            let new_h = (drag_start_h_update.get() - offset_x).clamp(hadj.lower(), max_h);
            let new_v = (drag_start_v_update.get() - offset_y).clamp(vadj.lower(), max_v);
            let sample =
                std::env::var_os("PICASA_TRACE").is_some() && trace_updates_update.get() < 2;
            let first_update = trace_updates_update.get() == 0;
            let pointer = sample
                .then(|| gesture.start_point())
                .flatten()
                .map(|(x, y)| (x + offset_x, y + offset_y));
            if sample {
                trace_lightbox_geometry(
                    &root_for_drag_update,
                    &picture_for_drag_update,
                    &viewport_for_drag_update,
                    if first_update {
                        "drag_first_update_before"
                    } else {
                        "drag_update_before"
                    },
                    pointer,
                );
            }
            hadj.set_value(new_h);
            vadj.set_value(new_v);
            if sample {
                trace_updates_update.set(trace_updates_update.get() + 1);
                trace_lightbox_geometry(
                    &root_for_drag_update,
                    &picture_for_drag_update,
                    &viewport_for_drag_update,
                    if first_update {
                        "drag_first_update_after"
                    } else {
                        "drag_update_after"
                    },
                    pointer,
                );
                trace_lightbox_after_paint(
                    &root_for_drag_update,
                    &picture_for_drag_update,
                    &viewport_for_drag_update,
                    if first_update {
                        "drag_first_update_painted"
                    } else {
                        "drag_update_painted"
                    },
                    pointer,
                );
            }
        });

        let pan_active_for_drag_end = pan_active.clone();
        let viewport_for_drag_end = picture_viewport.clone();
        let root_for_drag_end = root.clone();
        let picture_for_drag_end = picture.clone();
        pan_drag.connect_drag_end(move |gesture, dx, dy| {
            let pointer = gesture.start_point().map(|(x, y)| (x + dx, y + dy));
            trace_lightbox_geometry(
                &root_for_drag_end,
                &picture_for_drag_end,
                &viewport_for_drag_end,
                "drag_end",
                pointer,
            );
            trace_lightbox_after_paint(
                &root_for_drag_end,
                &picture_for_drag_end,
                &viewport_for_drag_end,
                "drag_end_painted",
                pointer,
            );
            pan_active_for_drag_end.set(false);
            let hadj = viewport_for_drag_end.hadjustment();
            let vadj = viewport_for_drag_end.vadjustment();
            let scrollable =
                hadj.upper() - hadj.page_size() > 1.0 || vadj.upper() - vadj.page_size() > 1.0;
            viewport_for_drag_end.set_cursor_from_name(if scrollable {
                Some("grab")
            } else {
                None
            });
        });
        picture_viewport.add_controller(pan_drag);

        // Keep the pan cursor in sync with viewport overflow: zoomed in via
        // Ctrl+wheel and 1:1 both show the grab cursor, fit shows none.
        {
            let viewport_for_cursor = picture_viewport.clone();
            let zoom_for_cursor = zoom.clone();
            let update_cursor: Rc<dyn Fn()> = Rc::new(move || {
                let hadj = viewport_for_cursor.hadjustment();
                let vadj = viewport_for_cursor.vadjustment();
                // At Fit the photo can follow its canvas a frame late.
                let scrollable = zoom_for_cursor.get() != ViewerZoom::Fit
                    && (hadj.upper() - hadj.page_size() > 1.0
                        || vadj.upper() - vadj.page_size() > 1.0);
                viewport_for_cursor.set_cursor_from_name(if scrollable {
                    Some("grab")
                } else {
                    None
                });
            });
            let update_for_v = update_cursor.clone();
            picture_viewport
                .vadjustment()
                .connect_changed(move |_| update_for_v());
            let update_for_h = update_cursor.clone();
            picture_viewport
                .hadjustment()
                .connect_changed(move |_| update_for_h());
        }

        // The adjustment range remains the sole centering owner. GTK emits an
        // implicit GtkViewport's changed signal after placing its child during
        // allocation, so paths that resize the picture must prime the range
        // before that allocation. The handler still centres range changes such
        // as viewport resizes.
        install_viewport_anchor(&picture_viewport.hadjustment());
        install_viewport_anchor(&picture_viewport.vadjustment());
        let load_generation = Rc::new(Cell::new(0u64));
        let decode_cancel: Rc<RefCell<Option<Arc<ViewerRequestLease>>>> =
            Rc::new(RefCell::new(None));
        let offline = OfflinePresentation::new(root, photos.clone(), index.clone());
        // The provenance notice follows the texture on screen, whichever
        // cache or lane put it there (candidate 44).
        let offline_for_notice = Rc::downgrade(&offline);
        picture.connect_paintable_notify(move |picture| {
            if let Some(offline) = offline_for_notice.upgrade() {
                offline.show_provenance(&texture_provenance(picture.paintable().as_ref()));
            }
        });
        let clip = crate::clip::player::ClipPlayer::new(root, &picture);
        Self {
            id: crate::thumbnail::ViewerPaneId::next(),
            root: root.clone(),
            opening: ViewerOpening::new(root, backdrop, &picture, &picture_viewport),
            photos,
            index,
            offline,
            picture,
            picture_viewport,
            navigator,
            raw_loading_spinner,
            zoom_pointer,
            pending_one_to_one_anchor,
            zoom,
            one_to_one_sync: Rc::default(),
            zoom_sync: Rc::default(),
            native_quality_pending,
            zoom_render_debounce,
            zoom_render_lease,
            textures: ViewerTextures::default(),
            load_generation,
            loading: Rc::default(),
            settled: Rc::default(),
            resize_debounce: Rc::default(),
            decode_cancel,
            develops_ahead: Rc::new(Cell::new(true)),
            clip,
        }
    }
}

/// The navigator over a zoomed photo. Its image is a small copy of the picture
/// on screen, made in the background once per picture and only while zoomed.
fn viewer_navigator(
    root: &gtk::Overlay,
    picture: &gtk::Picture,
    viewport: &gtk::ScrolledWindow,
    photos: &Rc<RefCell<Vec<PhotoObject>>>,
    index: &Rc<Cell<usize>>,
) -> crate::navigator::Navigator {
    let navigator = crate::navigator::Navigator::new(root, viewport);
    // The texture last copied, and the photo it belongs to.
    let copied = Rc::new(RefCell::new(glib::WeakRef::<gtk::gdk::Texture>::new()));
    let copied_photo = Rc::new(Cell::new(None));
    let refresh: Rc<dyn Fn()> = {
        let picture = picture.downgrade();
        let (photos, index) = (photos.clone(), index.clone());
        let navigator = navigator.downgrade();
        Rc::new(move || {
            let (Some(navigator), Some(picture)) = (navigator.upgrade(), picture.upgrade()) else {
                return;
            };
            if !navigator.wanted() {
                return;
            }
            let photo = photos.borrow().get(index.get()).map(|photo| photo.id());
            if copied_photo.replace(photo) != photo {
                navigator.set_image(None);
            }
            let texture = picture.paintable().and_downcast::<gtk::gdk::Texture>();
            let Some(texture) = texture else {
                return;
            };
            if copied.borrow().upgrade().as_ref() == Some(&texture) {
                return;
            }
            copied.replace(texture.downgrade());
            let copied = copied.clone();
            glib::spawn_future_local(async move {
                let source = texture.downgrade();
                let image =
                    gtk::gio::spawn_blocking(move || crate::navigator::small_copy(&texture)).await;
                // A newer picture makes its own copy.
                let newest = copied.borrow().upgrade();
                if newest.is_some() && newest == source.upgrade() {
                    navigator.set_image(image.ok().flatten().as_ref());
                }
            });
        })
    };
    navigator.connect_wanted({
        let refresh = refresh.clone();
        move || refresh()
    });
    picture.connect_paintable_notify(move |_| refresh());
    navigator
}
