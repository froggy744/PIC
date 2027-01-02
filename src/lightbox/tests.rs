#[cfg(test)]
mod viewer_presentation_tests {
    use super::*;

    fn key(path: &str, target_width: u32, target_height: u32) -> ViewerRequestKey {
        let photo: PhotoObject = glib::Object::builder().property("path", path).build();
        ViewerRequestKey::new(&photo, (target_width, target_height))
    }

    #[test]
    #[ignore = "requires a GTK display; run individually"]
    fn changed_source_fingerprint_does_not_reuse_old_display_texture() {
        gtk::init().unwrap();
        let photo: PhotoObject = glib::Object::builder()
            .property("path", "/test/changed.jpg")
            .property("mtime", 1_i64)
            .property("size-bytes", 2_i64)
            .build();
        let root = gtk::Overlay::new();
        let picture = gtk::Picture::new();
        let cache = ViewerTextures::default();
        let (width, height, _, _, _, _) = viewer_decode_target(&root, 0, false);
        let bytes = glib::Bytes::from_owned(vec![255u8; 4]);
        let texture = gtk::gdk::MemoryTexture::new(
            1,
            1,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            4,
        );
        cache.keep(ViewerRequestKey::new(&photo, (width, height)), texture);
        assert!(restore_fit_texture(&picture, &photo, &root, &cache));
        photo.set_mtime(2);
        assert!(!restore_fit_texture(&picture, &photo, &root, &cache));
        photo.set_mtime(1);
        photo.set_size_bytes(3);
        assert!(!restore_fit_texture(&picture, &photo, &root, &cache));
    }

    #[test]
    #[ignore = "requires a GTK display; run individually"]
    fn closing_the_viewer_releases_its_full_resolution_buffers() {
        gtk::init().unwrap();
        let lightbox = Lightbox::new();
        let window = gtk::Window::new();
        window.set_default_size(400, 300);
        window.set_child(Some(&lightbox.root));
        window.present();
        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(3);
        while lightbox.root.width() == 0 && Instant::now() < deadline {
            context.iteration(false);
        }
        assert!(!crate::full_resolution::active(), "nothing is open yet");
        lightbox.root.set_visible(true);
        assert!(crate::full_resolution::active(), "an open viewer keeps full-resolution frames");

        let bytes = glib::Bytes::from_owned(vec![255u8; 4]);
        let texture = gtk::gdk::MemoryTexture::new(1, 1, gtk::gdk::MemoryFormat::R8g8b8a8, &bytes, 4);
        let (fit_width, fit_height, ..) = viewer_decode_target(&lightbox.root, 0, false);
        let cache = &lightbox.pane.textures;
        let insert = |path: &str, width: u32, height: u32| {
            cache.keep(key(path, width, height), texture.clone())
        };
        insert("/test/fit.jpg", fit_width, fit_height);
        // A quarter-turned photo's fit target swaps its bounds.
        insert("/test/turned.jpg", fit_height, fit_width);
        insert("/test/zoomed.jpg", fit_width * 3, fit_height * 3);
        insert("/test/native.jpg", u32::MAX, u32::MAX);
        cache.keep_native(key("/test/native.jpg", 0, 0).pixels, texture.clone());

        lightbox.close();
        assert!(!crate::full_resolution::active(), "the last viewer closed");
        assert!(cache.native_pixels().is_none());
        let kept: Vec<String> = cache.kept().into_iter().map(|key| key.pixels.path).collect();
        assert_eq!(kept.len(), 2, "fit-sized textures stay for reopening: {kept:?}");
        assert!(kept.iter().all(|path| path == "/test/fit.jpg" || path == "/test/turned.jpg"));

        // Reopening starts a new use; a second pane (Compare) keeps it alive.
        lightbox.root.set_visible(true);
        let other = Lightbox::new();
        other.root.set_visible(true);
        lightbox.close();
        assert!(crate::full_resolution::active(), "the other pane is still open");
        other.close();
        assert!(!crate::full_resolution::active());
    }

    #[test]
    #[ignore = "requires a GTK display; run individually"]
    fn changed_source_does_not_reuse_native_texture() {
        gtk::init().unwrap();
        let lightbox = Lightbox::new();
        let window = gtk::Window::new();
        window.set_default_size(400, 300);
        window.set_child(Some(&lightbox.root));
        window.present();
        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(3);
        while lightbox.pane.picture_viewport.width() == 0 && Instant::now() < deadline {
            context.iteration(false);
        }
        let photo: PhotoObject = glib::Object::builder()
            .property("path", "/test/native-changed.jpg")
            .property("width", 4000_i64)
            .property("height", 3000_i64)
            .property("mtime", 2_i64)
            .property("size-bytes", 2_i64)
            .property("original-available", true)
            .build();
        let mut before = PhotoPixels::of(&photo);
        before.mtime = 1;
        lightbox.photos.replace(vec![photo]);
        let bytes = glib::Bytes::from_owned(vec![255u8; 16]);
        let old = gtk::gdk::MemoryTexture::new(
            2, 2, gtk::gdk::MemoryFormat::R8g8b8a8, &bytes, 8,
        );
        let fit = gtk::gdk::MemoryTexture::new(
            1, 1, gtk::gdk::MemoryFormat::R8g8b8a8, &bytes, 4,
        );
        lightbox.pane.picture.set_paintable(Some(&fit));
        lightbox.pane.textures.keep_native(before, old);
        lightbox.set_one_to_one(true);
        assert!(lightbox.is_one_to_one());
        assert_eq!(picture_intrinsic_dimensions(&lightbox.pane.picture), (1, 1));
        window.close();
    }

    #[test]
    #[ignore = "requires a GTK display; run individually"]
    fn display_texture_cache_evicts_least_recently_used_entries() {
        gtk::init().unwrap();
        let cache = ViewerTextures::default();
        let bytes = glib::Bytes::from_owned(vec![255u8; 4]);
        let texture = gtk::gdk::MemoryTexture::new(
            1, 1, gtk::gdk::MemoryFormat::R8g8b8a8, &bytes, 4,
        );
        for i in 0..DISPLAY_TEXTURE_CACHE_CAPACITY {
            cache.keep(key(&format!("/test/{i}.jpg"), 100, 100), texture.clone());
        }
        assert!(cache.get(&key("/test/0.jpg", 100, 100)).is_some());
        cache.keep(key("/test/new.jpg", 100, 100), texture);
        assert_eq!(cache.kept().len(), DISPLAY_TEXTURE_CACHE_CAPACITY);
        assert!(cache.get(&key("/test/0.jpg", 100, 100)).is_some());
        assert!(cache.get(&key("/test/1.jpg", 100, 100)).is_none());
    }

    #[test]
    #[ignore = "measures cached navigation through the first matching GTK after-paint; requires a GTK display"]
    fn cached_navigation_reaches_after_paint() {
        gtk::init().unwrap();
        let lightbox = Lightbox::new();
        lightbox.root.set_visible(true);
        let window = gtk::Window::builder()
            .default_width(800)
            .default_height(600)
            .child(&lightbox.root)
            .build();
        window.present();
        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while window.frame_clock().is_none() && Instant::now() < deadline {
            context.iteration(false);
        }
        let clock = window.frame_clock().expect("mapped window has frame clock");
        assert!(
            lightbox.pane.picture.is_mapped(),
            "viewer picture must be mapped"
        );
        let photo = |id: i64| -> PhotoObject {
            glib::Object::builder()
                .property("id", id)
                .property("path", format!("/test/cached-{id}.jpg"))
                .property("width", 800_i64)
                .property("height", 600_i64)
                .property("mtime", 1_i64)
                .property("size-bytes", 2_i64)
                .property("original-available", true)
                .build()
        };
        let first = photo(1);
        let second = photo(2);
        lightbox.photos.replace(vec![first.clone(), second.clone()]);
        let (width, height, _, _, _, _) = viewer_decode_target(&lightbox.root, 0, false);
        let texture_for = |value: u8| {
            let bytes = glib::Bytes::from_owned(vec![value; width as usize * height as usize * 4]);
            gtk::gdk::MemoryTexture::new(
                width as i32,
                height as i32,
                gtk::gdk::MemoryFormat::R8g8b8a8,
                &bytes,
                width as usize * 4,
            )
        };
        let first_texture = texture_for(255);
        let second_texture = texture_for(127);
        // Start the clock immediately before the real viewer selection method,
        // then stop only after GTK paints the matching cached texture. This
        // excludes screenshot capture and automation polling.
        let mut samples_ms = Vec::with_capacity(50);
        for sample in 0..50 {
            let target_index = if sample % 2 == 0 { 1 } else { 0 };
            let target_texture = if target_index == 1 {
                second_texture.clone()
            } else {
                first_texture.clone()
            };
            let (target_width, target_height, _, _, _, _) =
                viewer_decode_target(&lightbox.root, 0, false);
            for (photo, texture) in [(&first, &first_texture), (&second, &second_texture)] {
                lightbox.pane.textures.keep(
                    ViewerRequestKey::new(photo, (target_width, target_height)),
                    texture.clone(),
                );
            }
            let started = Instant::now();
            let measured = Rc::new(Cell::new(None::<Duration>));
            let measured_for_frame = measured.clone();
            let picture = lightbox.pane.picture.clone();
            let handler = Rc::new(RefCell::new(None));
            let handler_for_frame = handler.clone();
            let clock_for_frame = clock.clone();
            let id = clock.connect_after_paint(move |_| {
                if picture.paintable().as_ref() == Some(target_texture.upcast_ref())
                    && measured_for_frame.get().is_none()
                {
                    measured_for_frame.set(Some(started.elapsed()));
                    if let Some(id) = handler_for_frame.borrow_mut().take() {
                        clock_for_frame.disconnect(id);
                    }
                }
            });
            *handler.borrow_mut() = Some(id);
            lightbox.navigate_photo(if target_index == 1 { 1 } else { -1 });
            let sample_deadline = Instant::now() + Duration::from_secs(2);
            while measured.get().is_none() && Instant::now() < sample_deadline {
                context.iteration(false);
            }
            samples_ms.push(
                measured
                    .get()
                    .expect("cached destination reached a matching after-paint")
                    .as_secs_f64()
                    * 1000.0,
            );
        }
        samples_ms.sort_by(f64::total_cmp);
        let median = samples_ms[samples_ms.len() / 2];
        let p95 = samples_ms[((samples_ms.len() as f64 * 0.95).ceil() as usize) - 1];
        let max = samples_ms[samples_ms.len() - 1];
        eprintln!(
            "PIC_BENCH cached_navigation_first_matching_after_paint_ms samples={} texture={}x{} median={median:.3} p95={p95:.3} max={max:.3}",
            samples_ms.len(),
            width,
            height,
        );
        window.close();
    }

    #[test]
    fn arrow_steps_remain_single_photo_and_clamp_at_collection_edges() {
        assert_eq!(navigation_step(4, 1, 10), 5);
        assert_eq!(navigation_step(4, -1, 10), 3);
        assert_eq!(navigation_step(0, -1, 10), 0);
        assert_eq!(navigation_step(9, 1, 10), 9);
    }

    #[test]
    fn the_next_video_lies_past_any_photos() {
        let item = |video: bool, online: bool| {
            let item: PhotoObject = gtk::glib::Object::new();
            gtk::subclass::prelude::ObjectSubclassIsExt::imp(&item)
                .clip_ms
                .set(video.then_some(1000));
            item.set_original_available(online);
            item
        };
        let list = [
            item(true, true),
            item(false, true),
            item(true, false),
            item(true, true),
            item(false, true),
        ];
        assert_eq!(clip_beside(&list, 0, 1), Some(3), "one is offline");
        assert_eq!(clip_beside(&list, 3, -1), Some(0));
        assert_eq!(clip_beside(&list, 0, -1), None);
        assert_eq!(clip_beside(&list, 3, 1), None, "only a photo is left");
        assert_eq!(clip_beside(&list, 9, 1), None);
    }

    #[test]
    fn a_new_list_keeps_the_photo_or_moves_to_the_nearest_one() {
        let old = [1, 2, 3, 4, 5];
        assert_eq!(surviving_position(&old, 2, &[5, 4, 3, 2, 1]), Some(2));
        assert_eq!(surviving_position(&old, 1, &[5, 4, 3, 2, 1]), Some(3));
        // Photo 3 is gone: the next one still there, else the one before.
        assert_eq!(surviving_position(&old, 2, &[1, 2, 5]), Some(2));
        assert_eq!(surviving_position(&old, 2, &[1, 2]), Some(1));
        assert_eq!(surviving_position(&old, 2, &[8, 9]), Some(0));
        assert_eq!(surviving_position(&old, 2, &[]), None);
    }

    #[test]
    fn wheel_steps_accumulate_without_dispatching_intermediate_targets() {
        let mut wheel = WheelNavigationState::default();
        wheel.begin(1);
        assert_eq!(wheel.queue_step(4, 1, 10), Some(5));
        assert_eq!(wheel.queue_step(4, 1, 10), Some(6));
        assert_eq!(wheel.queue_step(4, 1, 10), Some(7));
        assert_eq!(wheel.take_pending_target(), Some(7));
        assert_eq!(wheel.active_direction, 0);
    }

    #[test]
    fn arrow_clears_pending_wheel_target_without_changing_its_step() {
        let mut wheel = WheelNavigationState::default();
        wheel.begin(1);
        wheel.queue_step(4, 1, 10);
        wheel.queue_step(4, 1, 10);

        wheel.cancel();
        assert_eq!(wheel.take_pending_target(), None);
        assert_eq!(navigation_step(4, -1, 10), 3);
    }

    #[test]
    fn wheel_target_clamps_and_reversal_drops_old_pending_target() {
        let mut wheel = WheelNavigationState::default();
        wheel.begin(1);
        assert_eq!(wheel.queue_step(8, 1, 10), Some(9));
        assert_eq!(wheel.queue_step(8, 1, 10), None);

        wheel.cancel();
        wheel.begin(-1);
        assert_eq!(wheel.queue_step(8, -1, 10), Some(7));
        assert_eq!(wheel.take_pending_target(), Some(7));
    }

    #[test]
    fn cancelled_wheel_request_releases_the_controller() {
        let mut wheel = WheelNavigationState::default();
        wheel.begin(1);
        wheel.queue_step(4, 1, 10);

        wheel.cancel();
        assert_eq!(wheel.active_direction, 0);
        assert_eq!(wheel.take_pending_target(), None);
    }

    fn request_key(name: &str) -> ViewerRequestKey {
        ViewerRequestKey {
            pixels: PhotoPixels {
                path: format!("/test/{name}.jpg"),
                mtime: 1,
                size_bytes: 1,
                rotation: 0,
                edit_recipe: String::new(),
                source_long_edge: 4000,
            },
            target_width: 800,
            target_height: 600,
        }
    }

    #[test]
    fn foreground_promotes_prefetch_without_losing_its_work() {
        let key = request_key("promote");
        let (prefetch_request, prefetch, first) = claim_viewer_request(&key, false);
        assert!(matches!(first, ViewerRequestClaim::New));
        let (foreground_request, foreground, joined) = claim_viewer_request(&key, true);
        assert!(Arc::ptr_eq(&prefetch_request, &foreground_request));
        assert!(matches!(joined, ViewerRequestClaim::PromotedPrefetch));

        // Replacing the old prefetch lease leaves the promoted foreground
        // lease alive, so the shared worker remains eligible to finish.
        prefetch.cancel();
        assert!(foreground_request.has_consumers());
        assert!(foreground_request.foreground.load(Ordering::Acquire));

        finish_viewer_request(&key, &foreground_request, Err(Arc::from("test complete")));
        foreground.release();
    }

    #[test]
    fn an_abandoned_load_is_not_joined_again() {
        let key = request_key("abandoned");
        let (left, lease, _) = claim_viewer_request(&key, false);
        lease.cancel();
        let (request, foreground, claim) = claim_viewer_request(&key, true);
        assert!(matches!(claim, ViewerRequestClaim::New));

        // The old worker ends late, and must not take the new load with it.
        finish_viewer_request(&key, &left, Err(Arc::from("cancelled")));
        assert!(!request.result.ready());
        let (joined, second, _) = claim_viewer_request(&key, true);
        assert!(Arc::ptr_eq(&request, &joined));
        finish_viewer_request(&key, &request, Err(Arc::from("test complete")));
        foreground.release();
        second.release();
    }

    #[test]
    fn places_ahead_follow_the_direction_and_stop_at_the_ends() {
        assert_eq!(places_ahead(4, 1, 10, 3), [5, 6, 7]);
        assert_eq!(places_ahead(4, -1, 10, 3), [3, 2, 1]);
        assert_eq!(places_ahead(8, 1, 10, 3), [9]);
        assert_eq!(places_ahead(1, -1, 10, 3), [0]);
        assert_eq!([2, 4, 8, 12, 64].map(photos_ahead), [1, 1, 2, 3, 3]);
    }

    #[test]
    fn a_step_keeps_the_loads_it_moves_towards_and_ends_the_others() {
        let [near, far, behind] = ["near", "far", "behind"].map(request_key);
        let leases = [&near, &far, &behind].map(|key| {
            let (_, lease, _) = claim_viewer_request(key, false);
            PREFETCH_CANCEL.with(|slot| slot.borrow_mut().push(lease.clone()));
            lease
        });
        PREFETCH_WANTED.with(|wanted| wanted.replace(vec![far]));

        // The step to `near`: the photo it shows, and the one after it.
        cancel_lightbox_prefetch_except(Some(&near));
        assert_eq!(
            leases.each_ref().map(|lease| lease.cancelled()),
            [false, false, true]
        );

        // Closing the viewer ends every load, wanted or not.
        cancel_lightbox_prefetch();
        assert!(leases.iter().all(|lease| lease.cancelled()));
        for lease in leases {
            finish_viewer_request(&lease.key, &lease.request, Err(Arc::from("test complete")));
        }
    }

    #[test]
    fn photos_loaded_ahead_leave_a_decode_free_for_the_awaited_photo() {
        let gate = DecodeSemaphore::new(2);
        let _ahead = gate.acquire_while(|| true, || 1).expect("two are free");
        let asked = Cell::new(0);
        let second = gate.acquire_while(|| asked.replace(asked.get() + 1) < 2, || 1);
        assert!(second.is_none(), "the last one is not for photos ahead");
        assert!(gate.acquire_while(|| true, || 0).is_some());
    }

    #[test]
    fn identical_foregrounds_join_one_inflight_request() {
        let key = request_key("foreground-join");
        let (first_request, first, created) = claim_viewer_request(&key, true);
        assert!(matches!(created, ViewerRequestClaim::New));
        let (second_request, second, joined) = claim_viewer_request(&key, true);
        assert!(Arc::ptr_eq(&first_request, &second_request));
        assert!(matches!(joined, ViewerRequestClaim::JoinedForeground));
        assert_eq!(first_request.consumers.load(Ordering::Acquire), 2);

        first.cancel();
        assert!(second_request.has_consumers());
        finish_viewer_request(&key, &second_request, Err(Arc::from("test complete")));
        second.release();
    }

    #[test]
    fn large_photo_preview_uses_final_fitted_size() {
        assert_eq!(
            fitted_picture_dimensions(6016, 4016, 320, 214, 1036, 794, 0.0, 1.0),
            (1036, 692)
        );
    }

    #[test]
    fn oriented_preview_swaps_native_axes_before_fitting() {
        assert_eq!(
            fitted_picture_dimensions(6016, 4016, 214, 320, 1036, 794, 0.0, 1.0),
            (530, 794)
        );
    }

    #[test]
    fn small_native_photo_is_not_upscaled() {
        assert_eq!(
            fitted_picture_dimensions(226, 320, 226, 320, 1036, 794, 0.0, 1.0),
            (226, 320)
        );
    }

    #[test]
    fn metadata_unknown_small_photo_keeps_its_native_size_in_fit_mode() {
        assert_eq!(
            fitted_picture_dimensions(0, 0, 240, 320, 1036, 794, 0.0, 1.0),
            (240, 320)
        );
    }

    #[test]
    fn one_to_one_uses_decoded_raw_preview_dimensions() {
        assert_eq!(
            fitted_picture_dimensions(6016, 4016, 1620, 1080, 1036, 794, -1.0, 1.0),
            (1620, 1080)
        );
    }

    #[test]
    fn one_to_one_uses_intrinsic_dimensions_when_metadata_is_unknown() {
        assert_eq!(
            fitted_picture_dimensions(0, 0, 3936, 2624, 1036, 794, -1.0, 1.0),
            (3936, 2624)
        );
    }

    #[test]
    fn one_to_one_geometry_maps_source_pixels_to_physical_pixels() {
        assert_eq!(
            fitted_picture_dimensions(6016, 4016, 6016, 4016, 1036, 794, -1.0, 2.0),
            (3008, 2008),
            "at scale 2, one source pixel occupies one physical pixel"
        );
        assert_eq!(
            fitted_picture_dimensions(6016, 4016, 6016, 4016, 1036, 794, -1.0, 1.5),
            (4011, 2677),
            "fractional surface scales round logical geometry to the nearest GTK pixel"
        );
    }

    #[test]
    fn fit_relative_native_zoom_stays_one_physical_pixel_per_source_pixel() {
        let fit_scale = presentation_fit_scale_from_source(6016.0, 4016.0, 1036, 794, 2.0);
        assert!(fit_scale < 1.0);
        assert_eq!(
            fitted_picture_dimensions(
                6016,
                4016,
                6016,
                4016,
                1036,
                794,
                1.0 / fit_scale,
                2.0,
            ),
            (3008, 2008),
            "the slider's physical native scale remains 100% on scale-2 surfaces"
        );
    }

    fn center_of(upper: f64, page_size: f64) -> f64 {
        (upper - page_size) * 0.5
    }

    #[test]
    fn scroll_anchor_centers_geometry_that_newly_overflows() {
        // Fitted (child no larger than the viewport, GTK centres it by
        // alignment) growing into a scrollable range on both axes. The values
        // come straight from a traced zoom: 1663x937 page, target sizes
        // stepping up to 200%.
        assert_eq!(centered_scroll_value(2647.0, 1663.0, 0.0), 492.0);
        assert_eq!(centered_scroll_value(3965.0, 937.0, 0.0), 1514.0);
        assert_eq!(centered_scroll_value(5248.0, 1663.0, 0.0), 1792.0);
        assert_eq!(centered_scroll_value(7872.0, 937.0, 0.0), 3468.0);
    }

    #[test]
    fn scroll_anchor_does_not_drift_across_a_zoom_cycle() {
        // 4x up, then all the way back down to fit, on both a page that makes
        // every step land on an exact pixel and one that makes every step land
        // on a half pixel. Neither previous range nor previous value is fed
        // back in, so the only way to drift is for the rule itself to be
        // history-dependent: every step must be exactly the centre of the
        // range it is given.
        for page_size in [937.0_f64, 938.0] {
            let uppers = [
                1035.0, 1230.0, 1425.0, 1816.0, 2304.0, 3086.0, 4063.0, 5174.0, 6265.0,
            ];
            let mut all = Vec::new();
            all.extend(uppers);
            all.extend(uppers.iter().rev().copied());
            all.push(page_size);
            for upper in all {
                let value = centered_scroll_value(upper, page_size, 0.0);
                // The scroll origin is an integer logical pixel, so an exact
                // centre on a half pixel is the worst case, and it is flat in
                // the magnification rather than growing with it.
                assert!(
                    (value - center_of(upper, page_size)).abs() <= 0.5,
                    "page {page_size} child {upper} landed at {value}"
                );
            }
        }

        // Zoomed all the way back out the image is at fit again: nothing to
        // scroll, so the origin is the only legal value.
        assert_eq!(centered_scroll_value(937.0, 937.0, 0.0), 0.0);
    }

    #[test]
    fn scroll_anchor_recenters_a_panned_photo() {
        // Zooming is expected to re-centre, so a photo left scrolled to 4000 by
        // an earlier pan is pulled back to the middle of the new range instead
        // of carrying the pan forward.
        assert_eq!(centered_scroll_value(7930.0, 937.0, 0.0), 3496.0);
    }

    #[test]
    fn scroll_anchor_recenters_when_the_viewport_resizes() {
        // Window resize: the child keeps its size and only the page changes.
        assert_eq!(centered_scroll_value(2000.0, 1500.0, 0.0), 250.0);
        assert_eq!(centered_scroll_value(2000.0, 1000.0, 0.0), 500.0);
    }

    #[test]
    fn zoom_anchor_keeps_the_image_point_under_the_pointer() {
        let old_size = 1200.0;
        let new_size = 1800.0;
        let page = 800.0;
        let pointer = 250.0;
        let old_scroll = 200.0;
        let value = zoom_axis_value_at_pointer(
            old_size,
            new_size,
            old_scroll,
            0.0,
            page,
            0.0,
            page,
            pointer,
        );
        let before = old_scroll + pointer;
        let after = value + pointer;
        assert!((before / old_size - after / new_size).abs() < 0.001);
    }

    #[test]
    fn zoom_anchor_accounts_for_centered_fit_geometry_and_clamps_at_edges() {
        // Before zoom the image is centred inside the viewport; after zoom it
        // overflows and the adjustment becomes its origin.
        let value = zoom_axis_value_at_pointer(600.0, 1200.0, 0.0, 0.0, 800.0, 0.0, 800.0, 200.0);
        assert_eq!(value, 0.0);
        let edge = zoom_axis_value_at_pointer(1200.0, 2400.0, 0.0, 0.0, 800.0, 0.0, 800.0, 0.0);
        assert_eq!(edge, 0.0);
    }

    #[test]
    fn scroll_anchor_collapses_to_the_origin_without_overflow() {
        // Nothing to scroll: the origin is the only legal value, and GTK
        // centres the child by alignment anyway.
        assert_eq!(centered_scroll_value(1663.0, 1663.0, 0.0), 0.0);
        assert_eq!(centered_scroll_value(800.0, 1663.0, 0.0), 0.0);
    }

    #[test]
    fn fit_scale_and_renderer_agree_on_a_rotated_catalog() {
        // The catalog says 6016x4016 but the decoded texture is portrait, so
        // the source the viewer scales from is the swapped pair. The slider's
        // fit scale has to be the renderer's, or 100% on the slider stops
        // meaning native pixels.
        let native = (6016_i64, 4016_i64);
        let intrinsic = (214_i32, 320_i32);
        let viewport = (1663_i32, 937_i32);

        let (source_width, source_height, _) =
            presentation_source_dimensions(native.0, native.1, intrinsic.0, intrinsic.1, false);
        assert_eq!((source_width, source_height), (4016.0, 6016.0));
        let fit = presentation_fit_scale_from_source(
            source_width,
            source_height,
            viewport.0,
            viewport.1,
            1.0,
        );
        assert_eq!(fit, 937.0 / 6016.0);

        // 100% is fit * 1/fit, so the rendered size must be the native one.
        assert_eq!(
            fitted_picture_dimensions(
                native.0,
                native.1,
                intrinsic.0,
                intrinsic.1,
                viewport.0,
                viewport.1,
                1.0 / fit,
                1.0,
            ),
            (4016, 6016)
        );
    }
}



#[cfg(test)]
mod one_to_one_layout_regression {
    use super::*;

    fn settle() {
        let context = glib::MainContext::default();
        for _ in 0..20 {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn native_picture_is_centered_before_the_first_pointer_update() {
        gtk::init().unwrap();
        let lightbox = Lightbox::new();
        // Mount only the image viewport here. Wayland may choose a larger
        // initial window than requested, so use a native image larger than
        // the mapped viewport instead of assuming a 200x120 allocation.
        lightbox.root.remove_overlay(&lightbox.pane.picture_viewport);
        lightbox.pane.picture_viewport.set_size_request(200, 120);
        let window = gtk::Window::builder()
            .default_width(200)
            .default_height(120)
            .child(&lightbox.pane.picture_viewport)
            .build();
        window.present();
        settle();

        let photo: PhotoObject = glib::Object::builder::<PhotoObject>()
            .property("id", 1_i64)
            .property("width", 1200_i64)
            .property("height", 800_i64)
            .build();
        let preview_bytes = glib::Bytes::from_owned(vec![0; 200 * 120 * 4]);
        let preview = gtk::gdk::MemoryTexture::new(
            200,
            120,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &preview_bytes,
            200 * 4,
        );
        lightbox.pane.picture.set_paintable(Some(&preview));
        lightbox.pane.picture.set_can_shrink(true);
        fit_picture(
            &lightbox.pane.picture,
            std::slice::from_ref(&photo),
            0,
            200,
            120,
            0.0,
            "test-fit",
        );
        settle();

        let native_bytes = glib::Bytes::from_owned(vec![0; 1200 * 800 * 4]);
        let native = gtk::gdk::MemoryTexture::new(
            1200,
            800,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &native_bytes,
            1200 * 4,
        );
        lightbox.pane.picture.set_paintable(Some(&native));
        lightbox.pane.picture.set_can_shrink(true);
        fit_centered_picture(
            &lightbox.pane.picture,
            &lightbox.pane.picture_viewport,
            std::slice::from_ref(&photo),
            0,
            lightbox.pane.picture_viewport.width(),
            lightbox.pane.picture_viewport.height(),
            -1.0,
            "test-one-to-one",
        );
        settle();

        let bounds = lightbox
            .pane.picture
            .compute_bounds(&lightbox.pane.picture_viewport)
            .unwrap();
        let h = lightbox.pane.picture_viewport.hadjustment();
        let v = lightbox.pane.picture_viewport.vadjustment();
        eprintln!(
            "1:1 regression geometry: root={:?} scroll={:?} picture={:?} bounds={bounds:?} request={:?} h={}/{}/{}/{} v={}/{}/{}/{}",
            (lightbox.root.width(), lightbox.root.height()),
            (
                lightbox.pane.picture_viewport.width(),
                lightbox.pane.picture_viewport.height()
            ),
            (lightbox.pane.picture.width(), lightbox.pane.picture.height()),
            lightbox.pane.picture.size_request(),
            h.value(), h.lower(), h.upper(), h.page_size(),
            v.value(), v.lower(), v.upper(), v.page_size(),
        );
        assert!((bounds.x() + h.value() as f32).abs() < 1.0);
        assert!((bounds.y() + v.value() as f32).abs() < 1.0);
        // The window manager and window decorations determine the actual
        // content allocation; set_default_size does not guarantee 200×120.
        let (native_width, native_height) = lightbox.pane.picture.size_request();
        let scale = surface_scale(&lightbox.pane.picture);
        assert!(h.page_size() < f64::from(native_width), "test must overflow horizontally");
        assert!(v.page_size() < f64::from(native_height), "test must overflow vertically");
        assert!((f64::from(native_width) * scale - 1200.0).abs() <= scale);
        assert!((f64::from(native_height) * scale - 800.0).abs() <= scale);
        let expected_h = ((f64::from(native_width) - h.page_size()) / 2.0).round_ties_even();
        let expected_v = ((f64::from(native_height) - v.page_size()) / 2.0).round_ties_even();
        assert!((h.value() - expected_h).abs() < 1.0);
        assert!((v.value() - expected_v).abs() < 1.0);

        // Ctrl+wheel uses positive fit-relative zoom factors. Each step must
        // position the newly sized picture before the next pointer event,
        // including consecutive zoom-in, zoom-out, and return-to-Fit steps.
        lightbox.pane.picture.set_can_shrink(true);
        for zoom in [0.0, 3.0, 4.0, 5.0, 4.0, 3.0, 0.0] {
            fit_centered_picture(
                &lightbox.pane.picture,
                &lightbox.pane.picture_viewport,
                std::slice::from_ref(&photo),
                0,
                lightbox.pane.picture_viewport.width(),
                lightbox.pane.picture_viewport.height(),
                zoom,
                "ctrl-wheel",
            );
            settle();
            let bounds = lightbox
                .pane.picture
                .compute_bounds(&lightbox.pane.picture_viewport)
                .unwrap();
            let expected_h = ((f64::from(lightbox.pane.picture.width()) - h.page_size())
                .max(0.0) / 2.0).round_ties_even();
            let expected_v = ((f64::from(lightbox.pane.picture.height()) - v.page_size())
                .max(0.0) / 2.0).round_ties_even();
            assert!((h.value() - expected_h).abs() < 1.0, "zoom={zoom}, h={h:?}");
            assert!((v.value() - expected_v).abs() < 1.0, "zoom={zoom}, v={v:?}");
            assert!(
                (f64::from(bounds.x()) + h.value()).abs() < 1.0,
                "zoom={zoom}, stale horizontal picture origin: bounds={bounds:?}, h={}",
                h.value(),
            );
            assert!(
                (f64::from(bounds.y()) + v.value()).abs() < 1.0,
                "zoom={zoom}, stale vertical picture origin: bounds={bounds:?}, v={}",
                v.value(),
            );
        }
        window.close();
    }
}

#[cfg(test)]
mod lightbox_close_transition_regression {
    use super::*;

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn user_close_fades_then_resets_opacity_and_immediate_close_cancels_fade() {
        gtk::init().unwrap();
        let lightbox = Lightbox::new();
        let window = gtk::Window::new();
        window.set_default_size(640, 480);
        window.set_child(Some(&lightbox.root));
        window.present();
        lightbox.root.set_visible(true);

        let started = Rc::new(Cell::new(0_u32));
        let started_for_handler = started.clone();
        let root_for_started_handler = lightbox.root.clone();
        lightbox.set_close_started_handler(move || {
            assert!(root_for_started_handler.is_visible());
            started_for_handler.set(started_for_handler.get() + 1);
        });
        let prepared = Rc::new(Cell::new(0_u32));
        let prepared_for_handler = prepared.clone();
        lightbox.set_close_prepare_handler(move || {
            prepared_for_handler.set(prepared_for_handler.get() + 1);
        });

        lightbox.request_close();
        lightbox.request_close(); // Repeated input must not start a second fade.
        assert_eq!(started.get(), 1);
        assert_eq!(prepared.get(), 1);

        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(3);
        while lightbox.root.is_visible() && Instant::now() < deadline {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!lightbox.root.is_visible(), "the fade must finish");
        assert!((lightbox.root.opacity() - 1.0).abs() < f64::EPSILON);

        lightbox.root.set_visible(true);
        lightbox.request_close();
        assert_eq!(started.get(), 2);
        lightbox.close();
        assert!(!lightbox.root.is_visible());
        assert!((lightbox.root.opacity() - 1.0).abs() < f64::EPSILON);
        window.close();
    }
}

#[cfg(test)]
mod one_to_one_quality_regression {
    use super::*;

    #[test]
    #[ignore = "requires a GTK display"]
    fn small_photo_stays_fit_when_one_to_one_is_requested() {
        gtk::init().unwrap();
        let path = std::env::temp_dir().join(format!(
            "pic-small-one-to-one-{}.png", std::process::id()
        ));
        image::RgbaImage::from_pixel(640, 426, image::Rgba([120, 80, 40, 255]))
            .save(&path).unwrap();
        let photo: PhotoObject = glib::Object::builder::<PhotoObject>()
            .property("id", 1_i64)
            .property("path", path.to_string_lossy().as_ref())
            .property("width", 0_i64)
            .property("height", 0_i64)
            .build();
        photo.set_original_available(true);
        let lightbox = Lightbox::new();
        let window = gtk::Window::new();
        window.set_default_size(1380, 1094);
        window.set_child(Some(&lightbox.root));
        window.present();
        lightbox.open(vec![photo], 0);
        let scale = surface_scale(&lightbox.pane.picture);
        let expected_fit_size = (
            (640.0 / scale).round() as i32,
            (426.0 / scale).round() as i32,
        );
        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while (picture_intrinsic_dimensions(&lightbox.pane.picture) != (640, 426)
            || lightbox.pane.picture.size_request() != expected_fit_size)
            && Instant::now() < deadline {
            while context.pending() { context.iteration(false); }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(picture_intrinsic_dimensions(&lightbox.pane.picture), (640, 426));
        assert_eq!(lightbox.pane.picture.size_request(), expected_fit_size,
            "Fit must not enlarge the recovered preview to fill the lightbox");
        lightbox.set_one_to_one(true);
        assert!(!lightbox.is_one_to_one(),
            "1:1 should remain off when the whole photo already fits");
        assert_eq!(picture_intrinsic_dimensions(&lightbox.pane.picture), (640, 426));
        assert_eq!(lightbox.pane.zoom.get(), ViewerZoom::Fit);
        window.close();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn one_to_one_waits_for_native_pixels() {
        gtk::init().unwrap();
        let path = std::env::temp_dir().join(format!(
            "pic-one-to-one-quality-{}.png", std::process::id()
        ));
        image::RgbaImage::from_pixel(800, 600, image::Rgba([120, 80, 40, 255]))
            .save(&path).unwrap();
        let photo: PhotoObject = glib::Object::builder::<PhotoObject>()
            .property("id", 1_i64)
            .property("path", path.to_string_lossy().as_ref())
            .property("width", 800_i64)
            .property("height", 600_i64)
            .build();
        photo.set_original_available(true);
        let lightbox = Lightbox::new();
        let window = gtk::Window::new();
        window.set_default_size(240, 180);
        window.set_child(Some(&lightbox.root));
        window.present();
        lightbox.open(vec![photo], 0);
        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while (lightbox.pane.picture.paintable().is_none()
            || picture_intrinsic_dimensions(&lightbox.pane.picture).0 >= 800)
            && Instant::now() < deadline {
            while context.pending() { context.iteration(false); }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(lightbox.pane.picture.paintable().is_some());
        assert!(picture_intrinsic_dimensions(&lightbox.pane.picture).0 < 800);
        let fit_size = lightbox.pane.picture.size_request();
        lightbox.pane.zoom_pointer.set(Some((58.0, 47.0)));
        let anchor = capture_viewport_zoom_anchor(
            &lightbox.pane.picture,
            &lightbox.pane.picture_viewport,
            lightbox.pane.zoom_pointer.get(),
        );
        lightbox.set_one_to_one(true);
        assert!(lightbox.is_one_to_one());
        assert!(lightbox.pane.picture.paintable().is_some(),
            "the Fit preview must remain visible until native pixels are ready");
        assert_eq!(lightbox.pane.picture.size_request(), fit_size,
            "1:1 must not resize the fitted preview before native decode");
        assert!(lightbox.pane.picture.can_shrink(),
            "the preview must stay fitted until native pixels arrive");
        let deadline = Instant::now() + Duration::from_secs(5);
        while picture_intrinsic_dimensions(&lightbox.pane.picture) != (800, 600)
            && Instant::now() < deadline {
            while context.pending() { context.iteration(false); }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(picture_intrinsic_dimensions(&lightbox.pane.picture), (800, 600));
        let display_scale = surface_scale(&lightbox.pane.picture);
        let (logical_width, logical_height) = lightbox.pane.picture.size_request();
        assert!(
            (f64::from(logical_width) * display_scale - 800.0).abs() <= display_scale,
            "1:1 width must map to native source pixels at surface scale {display_scale}: request={logical_width}"
        );
        assert!(
            (f64::from(logical_height) * display_scale - 600.0).abs() <= display_scale,
            "1:1 height must map to native source pixels at surface scale {display_scale}: request={logical_height}"
        );
        let expected_h = zoom_axis_value_at_pointer(
            f64::from(anchor.old_width),
            f64::from(lightbox.pane.picture.size_request().0),
            anchor.old_h_value,
            anchor.old_h_lower,
            anchor.old_h_page,
            lightbox.pane.picture_viewport.hadjustment().lower(),
            lightbox.pane.picture_viewport.hadjustment().page_size(),
            anchor.pointer_x,
        );
        let expected_v = zoom_axis_value_at_pointer(
            f64::from(anchor.old_height),
            f64::from(lightbox.pane.picture.size_request().1),
            anchor.old_v_value,
            anchor.old_v_lower,
            anchor.old_v_page,
            lightbox.pane.picture_viewport.vadjustment().lower(),
            lightbox.pane.picture_viewport.vadjustment().page_size(),
            anchor.pointer_y,
        );
        assert!((lightbox.pane.picture_viewport.hadjustment().value() - expected_h).abs() < 1.0);
        assert!((lightbox.pane.picture_viewport.vadjustment().value() - expected_v).abs() < 1.0);
        assert!(lightbox.pane.picture.can_shrink(),
            "native texture must scale into the logical allocation used for physical 1:1");
        lightbox.set_one_to_one(false);
        assert!(picture_intrinsic_dimensions(&lightbox.pane.picture).0 < 800,
            "returning to fit must restore the fit-sized processed preview");
        assert!(lightbox.pane.picture.can_shrink(),
            "fit preview must be shrinkable after leaving 1:1 mode");
        assert_eq!(lightbox.pane.picture.halign(), gtk::Align::Center,
            "fit preview must be horizontally centered after leaving 1:1 mode");
        assert_eq!(lightbox.pane.picture.valign(), gtk::Align::Center,
            "fit preview must be vertically centered after leaving 1:1 mode");
        lightbox.set_one_to_one(true);
        assert!(lightbox.pane.picture.paintable().is_some(),
            "the second 1:1 activation must reuse the native texture without blanking");
        window.close();
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod wheel_quality_regression {
    use super::*;

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn zoom_uses_scale_matched_edited_pixels_without_entering_one_to_one() {
        gtk::init().unwrap();
        let path =
            std::env::temp_dir().join(format!("pic-wheel-quality-{}.png", std::process::id()));
        image::RgbaImage::from_fn(800, 600, |x, y| {
            let checker = ((x / 8 + y / 8) % 2) as u8;
            image::Rgba([
                40 + checker * 180,
                ((x * 37 + y * 11) % 256) as u8,
                ((x * 13 + y * 29) % 256) as u8,
                255,
            ])
        })
        .save(&path)
        .unwrap();
        let photo: PhotoObject = glib::Object::builder::<PhotoObject>()
            .property("id", 1_i64)
            .property("path", path.to_string_lossy().as_ref())
            .property("width", 800_i64)
            .property("height", 600_i64)
            .build();
        let mut recipe = crate::edit::EditRecipe::default();
        recipe.exposure = 0.24;
        recipe.sharpen = 0.72;
        recipe.grain = 0.58;
        photo.set_edit_recipe(recipe.encode());
        photo.set_original_available(true);
        let lightbox = Lightbox::new();
        let window = gtk::Window::new();
        window.set_default_size(240, 180);
        window.set_child(Some(&lightbox.root));
        window.present();
        lightbox.open(vec![photo.clone()], 0);
        let context = glib::MainContext::default();
        let settle_until = |label: &str, condition: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !condition() && Instant::now() < deadline {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(condition(), "timed out waiting for {label}");
        };
        settle_until("initial preview", &|| {
            lightbox.steps.key_navigation_ready.get() && lightbox.pane.picture.paintable().is_some()
        });
        let fit_dimensions = picture_intrinsic_dimensions(&lightbox.pane.picture);
        assert!(
            fit_dimensions.0 < 800,
            "test must start with a reduced fit preview"
        );
        lightbox.pane.zoom_pointer.set(Some((42.0, 54.0)));
        let anchor = capture_viewport_zoom_anchor(
            &lightbox.pane.picture,
            &lightbox.pane.picture_viewport,
            lightbox.pane.zoom_pointer.get(),
        );
        // This public scale request shares the zoom render path used by both
        // Ctrl+wheel and the InfoBar slider.
        let zoom_scale = lightbox.current_fit_scale() * 1.12;
        lightbox.request_slider_zoom(zoom_scale);
        settle_until("zoom request", &|| lightbox.pane.zoomed_on_screen());
        assert!(!lightbox.is_one_to_one());
        settle_until("zoom-sized edited pixels", &|| {
            let dimensions = picture_intrinsic_dimensions(&lightbox.pane.picture);
            dimensions.0 > fit_dimensions.0 && dimensions.0 < 800
        });
        let expected_h = zoom_axis_value_at_pointer(
            f64::from(anchor.old_width),
            f64::from(lightbox.pane.picture.size_request().0),
            anchor.old_h_value,
            anchor.old_h_lower,
            anchor.old_h_page,
            lightbox.pane.picture_viewport.hadjustment().lower(),
            lightbox.pane.picture_viewport.hadjustment().page_size(),
            anchor.pointer_x,
        );
        let expected_v = zoom_axis_value_at_pointer(
            f64::from(anchor.old_height),
            f64::from(lightbox.pane.picture.size_request().1),
            anchor.old_v_value,
            anchor.old_v_lower,
            anchor.old_v_page,
            lightbox.pane.picture_viewport.vadjustment().lower(),
            lightbox.pane.picture_viewport.vadjustment().page_size(),
            anchor.pointer_y,
        );
        assert!((lightbox.pane.picture_viewport.hadjustment().value() - expected_h).abs() < 1.0);
        assert!((lightbox.pane.picture_viewport.vadjustment().value() - expected_v).abs() < 1.0);
        assert!(lightbox.pane.textures.native_pixels().is_none(),
            "wheel zoom below 1:1 should keep the native-resolution cache reserved for 1:1"
        );
        assert_eq!(recipe.encode(), photo.edit_recipe());
        lightbox.request_slider_zoom(lightbox.current_fit_scale());
        settle_until("fit preview restored after zoom", &|| {
            picture_intrinsic_dimensions(&lightbox.pane.picture) == fit_dimensions
        });
        window.close();
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod opening_transition_regression {
    use super::*;

    fn transition(root: &gtk::Overlay) -> Option<OpeningTransitionImage> {
        let mut child = root.first_child();
        while let Some(widget) = child {
            if let Ok(transition) = widget.clone().downcast::<OpeningTransitionImage>() {
                return Some(transition);
            }
            child = widget.next_sibling();
        }
        None
    }

    fn has_transition(root: &gtk::Overlay) -> bool {
        transition(root).is_some()
    }

    fn spin_until(label: &str, condition: impl Fn() -> bool) {
        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() && Instant::now() < deadline {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(condition(), "timed out waiting for {label}");
    }

    #[test]
    #[ignore = "requires a GTK display; run individually"]
    fn honeycomb_open_uses_fitted_image_transition() {
        gtk::init().unwrap();
        for (width, height) in [(800_u32, 600_u32), (600, 800)] {
            let path = std::env::temp_dir().join(format!(
                "pic-honeycomb-open-{}-{width}.jpg",
                std::process::id()
            ));
            image::RgbImage::from_pixel(width, height, image::Rgb([80, 130, 210]))
                .save(&path)
                .unwrap();
            let texture = gtk::gdk::Texture::from_filename(&path).unwrap();
            let source = gtk::Picture::for_paintable(&texture);
            source.add_css_class("honeycomb-tile");
            let photo: PhotoObject = glib::Object::builder::<PhotoObject>()
                .property("id", 88_i64)
                .property("path", path.to_string_lossy().as_ref())
                .property("width", i64::from(width))
                .property("height", i64::from(height))
                .property("mtime", 1_i64)
                .property("size-bytes", std::fs::metadata(&path).unwrap().len() as i64)
                .property("original-available", true)
                .build();
            let lightbox = Lightbox::new();
            let gallery = gtk::Overlay::new();
            gallery.set_child(Some(&source));
            gallery.add_overlay(&lightbox.root);
            let window = gtk::Window::builder()
                .default_width(640)
                .default_height(480)
                .child(&gallery)
                .build();
            window.present();
            spin_until("mapped source", || source.is_mapped());
            lightbox.open_from_source(
                vec![photo.clone()],
                0,
                Some((source.clone().upcast(), texture.clone().upcast())),
            );
            spin_until("fitted opening animation", || {
                transition(&lightbox.root)
                    .is_some_and(|image| image.widget_name() == "honeycomb-open-transition")
            });
            let (frame_width, frame_height) =
                transition(&lightbox.root).unwrap().requested_frame_size();
            assert!(frame_width <= lightbox.pane.picture.width_request());
            assert!(frame_height <= lightbox.pane.picture.height_request());
            spin_until("animation finished", || {
                !has_transition(&lightbox.root) && lightbox.pane.picture.opacity() >= 0.999
            });
            assert!(lightbox.pane.picture.paintable().is_some());
            let settings = window.settings();
            let animations = settings.is_gtk_enable_animations();
            settings.set_gtk_enable_animations(false);
            lightbox.open_from_source(vec![photo], 0, Some((source.upcast(), texture.upcast())));
            spin_until("instant opening", || lightbox.pane.picture.paintable().is_some());
            assert!(!has_transition(&lightbox.root));
            assert_eq!(lightbox.pane.picture.opacity(), 1.0);
            settings.set_gtk_enable_animations(animations);
            window.close();
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    #[ignore = "requires a GTK display; run individually"]
    fn source_thumbnail_remains_until_jpeg_and_png_decode_handoffs_finish() {
        gtk::init().unwrap();
        let context = glib::MainContext::default();
        for (id, extension, format) in [
            (1_i64, "jpg", image::ImageFormat::Jpeg),
            (2_i64, "png", image::ImageFormat::Png),
        ] {
            let path = std::env::temp_dir().join(format!(
                "pic-open-transition-{}-{id}.{extension}",
                std::process::id()
            ));
            let thumbnail_path = std::env::temp_dir().join(format!(
                "pic-open-transition-{}-{id}-thumbnail.jpg",
                std::process::id()
            ));
            image::RgbImage::from_pixel(800, 600, image::Rgb([80, 130, 210]))
                .save_with_format(&thumbnail_path, image::ImageFormat::Jpeg)
                .unwrap();
            if format == image::ImageFormat::Png {
                image::RgbaImage::from_pixel(800, 600, image::Rgba([80, 130, 210, 0]))
                    .save_with_format(&path, format)
                    .unwrap();
            } else {
                image::RgbImage::from_pixel(800, 600, image::Rgb([80, 130, 210]))
                    .save_with_format(&path, format)
                    .unwrap();
            }
            let source_texture = gtk::gdk::Texture::from_filename(&thumbnail_path).unwrap();
            let source_picture = gtk::Picture::for_paintable(&source_texture);
            source_picture.set_size_request(200, 160);
            source_picture.set_halign(gtk::Align::Center);
            source_picture.set_valign(gtk::Align::Center);
            let source = gtk::Box::new(gtk::Orientation::Vertical, 0);
            source.set_size_request(260, 220);
            source.set_halign(gtk::Align::Start);
            source.set_valign(gtk::Align::Start);
            source.append(&source_picture);
            let source_scroll = gtk::ScrolledWindow::new();
            source_scroll.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
            source_scroll.set_size_request(160, 140);
            source_scroll.set_halign(gtk::Align::Start);
            source_scroll.set_valign(gtk::Align::Start);
            source_scroll.set_child(Some(&source));
            let gallery = gtk::Overlay::new();
            gallery.set_child(Some(&source_scroll));

            let photo: PhotoObject = glib::Object::builder::<PhotoObject>()
                .property("id", id)
                .property("path", path.to_string_lossy().as_ref())
                .property("width", 800_i64)
                .property("height", 600_i64)
                .property("mtime", 1_i64)
                .property("size-bytes", std::fs::metadata(&path).unwrap().len() as i64)
                .property("original-available", true)
                .build();
            let lightbox = Lightbox::new();
            gallery.add_overlay(&lightbox.root);
            let window = gtk::Window::builder()
                .default_width(640)
                .default_height(480)
                .child(&gallery)
                .build();
            window.present();
            spin_until("mapped source thumbnail", || {
                source.is_mapped() && source_scroll.is_mapped()
            });
            lightbox.root.set_visible(true);
            spin_until("allocated transition source", || {
                lightbox.root.width() > 0
                    && source_scroll.width() > 0
                    && source_picture.width() > 0
            });
            let horizontal = source_scroll.hadjustment();
            let vertical = source_scroll.vadjustment();
            horizontal.set_value((horizontal.upper() - horizontal.page_size()).max(0.0));
            vertical.set_value((vertical.upper() - vertical.page_size()).max(0.0));
            let (source_frame, source_clip, _) = lightbox_transition_source_geometry(
                &source.clone().upcast(),
                lightbox.root.upcast_ref(),
            )
            .expect("the nested thumbnail picture should provide source geometry");
            let source_picture_bounds = source_picture
                .compute_bounds(&lightbox.root)
                .expect("the rendered thumbnail picture should have bounds");
            assert_eq!(source_frame, source_picture_bounds);
            assert!(source_clip.width() < source_frame.width());
            assert!(source_clip.height() < source_frame.height());
            lightbox.open_from_source(
                vec![photo.clone()],
                0,
                Some((source.clone().upcast(), source_texture.clone().upcast())),
            );

            spin_until("opening transition overlay", || has_transition(&lightbox.root));
            assert_eq!(lightbox.pane.picture.opacity(), 0.0);
            assert!(has_transition(&lightbox.root));
            spin_until("decoded viewer texture", || lightbox.pane.picture.paintable().is_some());
            if let Some(transition) = transition(&lightbox.root) {
                let (frame_width, frame_height) = transition.requested_frame_size();
                assert!(frame_width > 0 && frame_height > 0);
                assert!(transition.snapshot_count() > 0);
                assert_eq!(lightbox.pane.picture.opacity(), 0.0);
            }
            spin_until("decoded picture and completed handoff", || {
                lightbox.pane.picture.paintable().is_some()
                    && lightbox.pane.picture.opacity() >= 0.999
                    && !has_transition(&lightbox.root)
            });
            assert!(lightbox.root.is_visible());

            // A second opening of the same source exercises the decoded
            // texture cache, then closes during motion to verify the old
            // overlay is removed before the next opening can paint it.
            lightbox.open_from_source(
                vec![photo.clone()],
                0,
                Some((source.clone().upcast(), source_texture.clone().upcast())),
            );
            spin_until("cached opening transition", || has_transition(&lightbox.root));
            lightbox.close();
            assert!(!has_transition(&lightbox.root));
            lightbox.open_from_source(
                vec![photo],
                0,
                Some((source.clone().upcast(), source_texture.clone().upcast())),
            );
            spin_until("reopened cached transition", || has_transition(&lightbox.root));
            spin_until("cached image handoff completion", || {
                lightbox.pane.picture.paintable().is_some()
                    && lightbox.pane.picture.opacity() >= 0.999
                    && !has_transition(&lightbox.root)
            });
            assert!(lightbox.root.is_visible());
            window.close();
            while context.pending() {
                context.iteration(false);
            }
            std::fs::remove_file(path).unwrap();
            std::fs::remove_file(thumbnail_path).unwrap();
        }
    }
}
