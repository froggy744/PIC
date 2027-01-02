use super::*;
use chrono::{Datelike, Local, TimeZone};

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn date_browser_subset_reuses_objects_and_preserves_selection() {
    gtk::init().unwrap();
    let gallery = Rc::new(Gallery::new(
        &[],
        120,
        |_| {},
        |_, _, _| {},
        |_, _, _, _| {},
        |_, _| {},
        |_| {},
    ));
    let photos = (1..=4)
        .map(|id| {
            glib::Object::builder::<PhotoObject>()
                .property("id", id as i64)
                .property("path", format!("/virtual/date-{id}.jpg"))
                .build()
        })
        .collect::<Vec<_>>();
    gallery.current_photos.replace(photos.clone());
    gallery.store.splice(0, 0, &photos);
    gallery.selection.select_item(0, false);
    gallery.selection.select_item(2, false);
    let mut snapshot = gallery.date_browser_snapshot().unwrap();
    assert!(gallery.show_date_browser_subset(&mut snapshot, &[1, 2]));
    assert_eq!(
        gallery.photo_objects(),
        vec![photos[1].clone(), photos[2].clone()]
    );
    assert_eq!(gallery.selected_photo_ids(None), vec![3]);
    gallery.selection.unselect_all();
    gallery.selection.select_item(0, false);
    assert!(gallery.restore_date_browser_snapshot(snapshot));
    assert_eq!(gallery.photo_objects(), photos);
    assert_eq!(gallery.selected_photo_ids(None), vec![1, 2]);

    gallery.selection.unselect_all();
    let mut empty_snapshot = gallery.date_browser_snapshot().unwrap();
    assert!(gallery.show_date_browser_subset(&mut empty_snapshot, &[1, 2]));
    assert_eq!(gallery.selected_photo_ids(None), vec![2]);
    assert!(gallery.restore_date_browser_snapshot(empty_snapshot));

    for layout in [
        PhotoLayout::PhotoWall,
        PhotoLayout::Masonry,
        PhotoLayout::Grid,
    ] {
        gallery.set_layout(layout);
        let mut snapshot = gallery.date_browser_snapshot().unwrap();
        assert!(gallery.show_date_browser_subset(&mut snapshot, &[2, 3]));
        assert_eq!(
            gallery.photo_objects(),
            vec![photos[2].clone(), photos[3].clone()]
        );
        assert!(gallery.restore_date_browser_snapshot(snapshot));
        assert_eq!(gallery.photo_objects(), photos);
    }
    let snapshot = gallery.date_browser_snapshot().unwrap();
    gallery.current_photos.borrow_mut().pop();
    gallery.store.remove(3);
    assert!(!gallery.restore_date_browser_snapshot(snapshot));
    assert_eq!(gallery.photo_objects().len(), 3);
}

/// Photos without a library folder all have folder id 0, so two folders of the
/// same name would have become one.
#[test]
fn folders_of_the_same_name_keep_their_own_heading() {
    let photos = ["/a/Trip/1.jpg", "/a/Trip/2.jpg", "/b/Trip/3.jpg"]
        .map(|path| {
            glib::Object::builder::<PhotoObject>()
                .property("path", path)
                .build()
        })
        .to_vec();
    let ranges = Rc::default();
    rebuild_group_ranges_for(
        &Rc::new(RefCell::new(photos)),
        &Rc::new(Cell::new(GroupMode::Folder)),
        &Rc::new(Cell::new(GroupDate::Taken)),
        &ranges,
    );
    let shown: Vec<_> = (ranges.borrow().iter())
        .map(|range| (range.label.clone(), range.start..range.end))
        .collect();
    assert_eq!(shown, [("Trip".to_owned(), 0..2), ("Trip".to_owned(), 2..3)]);
}

/// Sorted by when PIC added the photos, headed by the files' own dates, the
/// headings were wrong and came back again and again.
#[test]
fn date_added_headings_read_when_pic_added_the_photo() {
    let at = |year, month| {
        let noon = Local.with_ymd_and_hms(year, month, 15, 12, 0, 0);
        noon.single().unwrap().timestamp()
    };
    let photo = |added_at: i64| {
        glib::Object::builder::<PhotoObject>()
            .property("mtime", at(2019, 3))
            .property("added-at", added_at)
            .build()
    };
    let heading = |added_at| group_label(&photo(added_at), GroupMode::Month, GroupDate::Added);
    assert_eq!(heading(at(2025, 8)), "Aug 2025");
    // A photo from before PIC kept the date has its row number there.
    assert_eq!(heading(174_600), "Unknown Date");
    assert_eq!(heading(0), "Unknown Date");
}

#[test]
fn history_group_labels_bucket_by_edit_age_not_import_date() {
    let today = Local::now().date_naive();
    let noon = |days_before: i64| -> i64 {
        let date = today
            .checked_sub_days(chrono::Days::new(days_before as u64))
            .unwrap_or(today);
        Local
            .from_local_datetime(&date.and_hms_opt(12, 0, 0).unwrap())
            .single()
            .unwrap()
            .timestamp_millis()
    };

    assert_eq!(history_group_label(noon(0)), "Today");
    assert_eq!(history_group_label(noon(1)), "Yesterday");
    assert_eq!(history_group_label(noon(3)), "Earlier This Week");
    assert_eq!(history_group_label(noon(7)), "Earlier This Week");

    // Fixed timestamps that cannot fall into the rolling week/month buckets.
    let august = Local
        .from_local_datetime(
            &chrono::NaiveDate::from_ymd_opt(2025, 8, 15)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap(),
        )
        .single()
        .unwrap()
        .timestamp_millis();
    assert_eq!(history_group_label(august), "Aug 2025");
    let last_year = Local
        .from_local_datetime(
            &chrono::NaiveDate::from_ymd_opt(2020, 6, 15)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap(),
        )
        .single()
        .unwrap()
        .timestamp_millis();
    assert_eq!(history_group_label(last_year), "Jun 2020");
    assert_eq!(history_group_label(0), "Unknown Date");

    // Same calendar month but older than the rolling 7-day week window.
    if today.day() > 10 {
        let same_month = Local
            .from_local_datetime(&today.with_day(1).unwrap().and_hms_opt(12, 0, 0).unwrap())
            .single()
            .unwrap()
            .timestamp_millis();
        let same_month_date = chrono::DateTime::from_timestamp_millis(same_month)
            .unwrap()
            .with_timezone(&Local);
        let age = (today - same_month_date.date_naive()).num_days();
        if age > 7 {
            assert_eq!(history_group_label(same_month), "Earlier This Month");
        }
    }
}

#[test]
fn history_photos_expose_edited_at_for_grouping() {
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.execute_batch(crate::db::SCHEMA).unwrap();
    connection
        .execute(
            "INSERT INTO photos(id,path) VALUES (1,'/history-edit-time.jpg')",
            [],
        )
        .unwrap();
    crate::db::set_edit_recipe(&connection, 1, "edited").unwrap();
    let history = crate::db::history_photos(&connection).unwrap();
    assert_eq!(history.len(), 1);
    assert!(history[0].edited_at > 0);
    let ordinary = crate::db::photo(&connection, 1).unwrap().unwrap();
    assert_eq!(ordinary.edited_at, 0);
}

/// A History row edited `days_before` days ago at noon, with its caption.
fn history_photo(id: i64, days_before: i64) -> crate::db::Photo {
    let today = Local::now().date_naive();
    let date = today
        .checked_sub_days(chrono::Days::new(days_before as u64))
        .unwrap_or(today);
    let millis = Local
        .from_local_datetime(&date.and_hms_opt(12, 0, 0).unwrap())
        .single()
        .unwrap()
        .timestamp_millis();
    let mut photo = crate::db::Photo {
        id,
        path: format!("/edit-{id}.jpg"),
        folder_id: None,
        folder_path: None,
        taken_at: None,
        camera: None,
        aperture: None,
        lens: None,
        shutter_speed: None,
        iso: None,
        focal_length: None,
        exposure_bias: None,
        width: None,
        height: None,
        size_bytes: None,
        mtime: None,
        added_at: 0,
        rotation: 0,
        edit_recipe: "edited".into(),
        favorite: false,
        rating: 0,
        trashed: false,
        history_caption: None,
        section: None,
        edited_at: millis,
        clip_ms: None,
    };
    photo.history_caption = Some(format!("Photo · {millis}"));
    photo
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn history_group_ranges_merge_contiguous_edit_buckets() {
    gtk::init().unwrap();
    let gallery = Gallery::new(
        &[],
        180,
        |_| {},
        |_, _, _| {},
        |_, _, _, _| {},
        |_, _| {},
        |_| {},
    );
    let photos = vec![
        history_photo(1, 0),
        history_photo(2, 0),
        history_photo(3, 1),
        history_photo(4, 3),
        history_photo(5, 40),
    ];
    gallery.replace(&photos);
    gallery.set_grouping(GroupMode::History, GroupDate::Taken);
    let ranges = gallery.group_ranges.borrow().clone();
    let labels: Vec<_> = ranges.iter().map(|range| range.label.clone()).collect();
    assert_eq!(
        labels,
        vec![
            "Today".to_string(),
            "Yesterday".to_string(),
            "Earlier This Week".to_string(),
            history_group_label(photos[4].edited_at),
        ]
    );
    assert_eq!((ranges[0].start, ranges[0].end), (0, 2));
    assert_eq!((ranges[1].start, ranges[1].end), (2, 3));
    assert_eq!((ranges[2].start, ranges[2].end), (3, 4));
    assert_eq!((ranges[3].start, ranges[3].end), (4, 5));
    gallery.set_grouping(GroupMode::None, GroupDate::Taken);
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn grouped_grid_gives_every_group_its_own_heading_and_rows() {
    gtk::init().unwrap();
    let gallery = Rc::new(Gallery::new(
        &[],
        120,
        |_| {},
        |_, _, _| {},
        |_, _, _, _| {},
        |_, _| {},
        |_| {},
    ));
    let scroll = gtk::ScrolledWindow::builder()
        .child(&gallery.folder_sectioned_root)
        .build();
    gallery.attach_sectioned_folder_scroll(&scroll);
    let window = gtk::Window::builder()
        .default_width(1200)
        .default_height(700)
        .child(&scroll)
        .build();
    window.present();
    let settle = || {
        let context = glib::MainContext::default();
        let until = std::time::Instant::now() + std::time::Duration::from_millis(250);
        while std::time::Instant::now() < until {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let taken = |id: i64, month: u32| crate::db::Photo {
        taken_at: Some(format!("2024-{month:02}-10 12:00:00")),
        history_caption: None,
        section: None,
        edited_at: 0,
        ..history_photo(id, 0)
    };
    // History's edit buckets and the Library's months: groups smaller than
    // a row each, so a flat grid would put two of them on one row.
    let cases = [
        (
            GroupMode::History,
            [(1, 0), (2, 0), (3, 1), (4, 40), (5, 40), (6, 40)]
                .map(|(id, days)| history_photo(id, days)),
        ),
        (
            GroupMode::Month,
            [(1, 3), (2, 3), (3, 2), (4, 1), (5, 1), (6, 1)].map(|(id, month)| taken(id, month)),
        ),
    ];
    for (mode, photos) in cases {
        gallery.replace(&photos);
        gallery.set_grouping(mode, GroupDate::Taken);
        assert!(gallery.using_virtual_photo_surface(), "{mode:?}");
        // Tiles come back from a wall layout, which hides captions.
        gallery.set_layout(PhotoLayout::PhotoWall);
        settle();
        gallery.set_layout(PhotoLayout::Grid);
        settle();
        gallery.sectioned_folder.refresh_model();

        let view = &gallery.sectioned_folder;
        assert!(
            gallery.current_columns.get() > 3,
            "every group fits one row"
        );
        let ranges = view.group_ranges.borrow().clone();
        let geometry = view.geometry.borrow().clone();
        assert_eq!(ranges.len(), 3, "{mode:?}");
        assert_eq!(geometry.len(), 3, "{mode:?}");
        // Only History rows carry the edit caption under the filename.
        let plain = folder_line_height(gallery.tile_height.get(), gallery.show_file_names.get());
        assert_eq!(view.line_height() > plain, mode == GroupMode::History);
        // Each tile shows its own photo's caption; the Library's show none,
        // also on tiles that held a History photo before.
        let tiles = view.live_tiles.borrow();
        assert_eq!(tiles.len(), photos.len(), "{mode:?}");
        for (index, tile) in tiles.iter() {
            let label = tile.tile.imp().history_label.borrow();
            let shown = label.as_ref().filter(|label| label.is_visible());
            assert_eq!(
                shown.map(|label| label.text().to_string()),
                photos[*index as usize].history_caption,
                "{mode:?}"
            );
        }
        drop(tiles);
        let row = f64::from(view.line_height());
        for (range, section) in ranges.iter().zip(&geometry) {
            // Each group's first photo starts its own row under its heading,
            // and its last photo ends before the next heading.
            assert_eq!(
                view.y_for_index(range.start as u32),
                Some(section.first_photo_y),
                "{mode:?}"
            );
            let last = view.y_for_index(range.end as u32 - 1).unwrap();
            assert!(last + row <= section.end_y + 0.5, "{mode:?}");
        }
        for pair in geometry.windows(2) {
            assert!(pair[1].header_y >= pair[0].end_y, "{mode:?}");
        }
    }
    window.close();
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn history_grid_reuses_items_without_leaking_captions_into_other_views() {
    gtk::init().unwrap();
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.execute_batch(crate::db::SCHEMA).unwrap();
    connection
        .execute(
            "INSERT INTO photos(id,path) VALUES (1,'/history-test.jpg')",
            [],
        )
        .unwrap();
    crate::db::set_edit_recipe(&connection, 1, "edited").unwrap();
    let history = crate::db::history_photos(&connection).unwrap();
    let gallery = Gallery::new(
        &[],
        180,
        |_| {},
        |_, _, _| {},
        |_, _, _, _| {},
        |_, _| {},
        |_| {},
    );
    gallery.replace(&history);
    assert!(gallery.current_photos.borrow()[0]
        .history_caption()
        .unwrap()
        .starts_with("Photo · "));

    let ordinary = vec![crate::db::photo(&connection, 1).unwrap().unwrap()];
    gallery.replace(&ordinary);
    assert_eq!(gallery.current_photos.borrow()[0].history_caption(), None);
    gallery.replace(&history);
    assert!(gallery.current_photos.borrow()[0]
        .history_caption()
        .is_some());

    let frame = gtk::Overlay::new();
    let tile = SquareTile::new(180, 120, &frame);
    let plain = PhotoObject::from_photo(&ordinary[0]);
    tile.bind_photo(&plain);
    let (height_before, natural_before, _, _) = tile.measure(gtk::Orientation::Vertical, -1);
    let (width_before, width_natural_before, _, _) = tile.measure(gtk::Orientation::Horizontal, -1);
    tile.set_filename_visible(true);
    // The square thumbnail keeps its full height; only the caption row below
    // it extends the tile's vertical size request.
    let (height_after, natural_after, _, _) = tile.measure(gtk::Orientation::Vertical, -1);
    let (width_after, width_natural_after, _, _) = tile.measure(gtk::Orientation::Horizontal, -1);
    assert_eq!(
        height_after - height_before,
        FILENAME_CAPTION_HEIGHT,
        "filename row must be added below the square, not carved out of it"
    );
    assert_eq!(natural_after - natural_before, FILENAME_CAPTION_HEIGHT);
    assert_eq!(
        width_after, width_before,
        "caption must not change tile width"
    );
    assert_eq!(width_natural_after, width_natural_before);
    let filename = tile
        .last_child()
        .and_downcast::<gtk::Label>()
        .expect("filename caption label");
    assert_eq!(filename.text().as_str(), plain.filename());
    tile.imp()
        .applied_visual_key
        .replace(photo_presentation_key(&plain));
    tile.imp().visual_loaded.set(true);
    tile.bind_photo(&gallery.current_photos.borrow()[0]);
    assert_eq!(
        filename.text().as_str(),
        gallery.current_photos.borrow()[0].filename()
    );
    // The edit line is a row of its own under the filename, never an
    // overlay on the photo, and it extends the tile height.
    assert!(find_overlay_child(&frame, "history-caption").is_none());
    let caption = tile
        .imp()
        .history_label
        .borrow()
        .clone()
        .expect("history caption row");
    assert!(caption.is_visible());
    assert!(caption.text().starts_with("Photo · "));
    let (with_history, _, _, _) = tile.measure(gtk::Orientation::Vertical, -1);
    assert_eq!(with_history - height_after, HISTORY_CAPTION_HEIGHT);
    tile.bind_photo(&plain);
    assert!(!caption.is_visible());
    let (without_history, _, _, _) = tile.measure(gtk::Orientation::Vertical, -1);
    assert_eq!(without_history, height_after);
    tile.set_filename_visible(false);
    assert!(!filename.is_visible());
    plain.set_rotation(90);
    tile.bind_photo(&plain);
    assert!(!tile.imp().visual_loaded.get());
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn metadata_arriving_before_progressive_batches_survives_gallery_build() {
    gtk::init().unwrap();
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.execute_batch(crate::db::SCHEMA).unwrap();
    for id in 1..=4001 {
        connection
            .execute(
                "INSERT INTO photos(id,path) VALUES (?1,?2)",
                rusqlite::params![id, format!("/progressive-{id}.jpg")],
            )
            .unwrap();
    }
    let photos = crate::db::photos(&connection, None, false, None).unwrap();
    let gallery = Gallery::new(
        &[],
        180,
        |_| {},
        |_, _, _| {},
        |_, _, _, _| {},
        |_, _| {},
        |_| {},
    );
    gallery.replace(&photos);
    let mut updated = photos[3000].clone();
    updated.width = Some(6000);
    updated.height = Some(4000);
    updated.camera = Some("arrived before batch".into());
    gallery.update_photo(&updated);
    let context = glib::MainContext::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while gallery.stream_building.get() && std::time::Instant::now() < deadline {
        context.iteration(false);
    }
    assert!(!gallery.stream_building.get());
    let objects = gallery.current_photos.borrow();
    let object = objects
        .iter()
        .find(|photo| photo.id() == updated.id)
        .unwrap();
    assert_eq!(object.width(), 6000);
    assert_eq!(object.camera().as_deref(), Some("arrived before batch"));
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn large_gallery_reorder_yields_and_keeps_objects_metadata_and_latest_navigation() {
    gtk::init().unwrap();
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.execute_batch(crate::db::SCHEMA).unwrap();
    let count = std::env::var("PIC_TEST_GALLERY_PHOTOS")
        .ok()
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(4001)
        .max(4001);
    connection.execute_batch("BEGIN").unwrap();
    for id in 1..=count {
        connection
            .execute(
                "INSERT INTO photos(id,path) VALUES (?1,?2)",
                rusqlite::params![id, format!("/gallery-cooperative/{id}.jpg")],
            )
            .unwrap();
    }
    connection.execute_batch("COMMIT").unwrap();
    let mut photos = crate::db::photos(&connection, None, false, None).unwrap();
    let gallery = Gallery::new(
        &[],
        180,
        |_| {},
        |_, _, _| {},
        |_, _, _, _| {},
        |_, _| {},
        |_| {},
    );
    let context = glib::MainContext::default();
    let settle = |gallery: &Gallery| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while gallery.stream_building() && std::time::Instant::now() < deadline {
            context.iteration(false);
        }
        assert!(!gallery.stream_building());
    };
    gallery.replace(&photos);
    settle(&gallery);
    let old_objects = gallery.photo_objects();
    photos.reverse();
    photos[0].rating = 4;
    photos[0].favorite = true;
    photos[0].rotation = 90;
    let owned = photos.clone();
    let replace_started = std::time::Instant::now();
    gallery.replace_owned_while_current(owned, Rc::new(|| true));
    eprintln!(
        "GALLERY_CHECK photos={} dispatch_ms={}",
        count,
        replace_started.elapsed().as_millis()
    );
    assert!(
        gallery.stream_building(),
        "large same-set reorder must yield before mutating every object"
    );
    assert_eq!(gallery.photo_objects()[0], old_objects[0]);
    settle(&gallery);
    let reordered = gallery.photo_objects();
    eprintln!(
        "GALLERY_CHECK photos={} total_reorder_ms={}",
        count,
        replace_started.elapsed().as_millis()
    );
    assert_eq!(reordered[0], old_objects[count as usize - 1]);
    assert_eq!(reordered[0].rating(), 4);
    assert!(reordered[0].favorite());
    assert_eq!(reordered[0].rotation(), 90);
    assert_eq!(
        reordered.iter().map(|p| p.id()).collect::<Vec<_>>(),
        photos.iter().map(|p| p.id).collect::<Vec<_>>()
    );
    let publications = Rc::new(Cell::new(0));
    let publications_for_signal = publications.clone();
    gallery.store.connect_items_changed(move |_, _, _, _| {
        publications_for_signal.set(publications_for_signal.get() + 1);
    });
    gallery.replace_owned_while_current(photos.clone(), Rc::new(|| true));
    assert!(gallery.stream_building());
    settle(&gallery);
    assert_eq!(
        publications.get(),
        0,
        "unchanged catalog must not republish the store"
    );
    let valid = Rc::new(Cell::new(true));
    let check = valid.clone();
    photos.reverse();
    gallery.replace_while_current(&photos, Rc::new(move || check.get()));
    valid.set(false);
    settle(&gallery);
    assert_eq!(gallery.photo_objects()[0], reordered[0]);
    // A newer small destination must win over every pending large-build batch.
    gallery.replace(&photos);
    gallery.replace(&photos[..1]);
    while context.pending() {
        context.iteration(false);
    }
    assert_eq!(gallery.photo_objects().len(), 1);
    assert_eq!(gallery.photo_objects()[0].id(), photos[0].id);
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn a_replaced_list_keeps_its_photos_but_never_relabels_the_kept_folder_stream() {
    gtk::init().unwrap();
    // A small list, complete at once, and one built in batches.
    for count in [3, 2_500] {
        let photos = (1..=count)
            .map(|id| Photo {
                id,
                path: format!("/kept/{id}.jpg"),
                folder_id: Some(1),
                folder_path: Some("/kept".into()),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let gallery = Gallery::new(
            &[],
            180,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        );
        let show = |photos: &[Photo]| {
            gallery.replace(photos);
            while gallery.stream_building() {
                glib::MainContext::default().iteration(false);
            }
        };
        gallery.set_grouping(GroupMode::Folder, GroupDate::Taken);
        show(&photos);
        let folder = gallery.photo_objects();

        gallery.set_grouping(GroupMode::None, GroupDate::Taken);
        show(&photos[1..]);
        assert_eq!(gallery.photo_objects()[0], folder[1], "{count}");

        let mut edited = photos[1].clone();
        edited.section = Some("Similar");
        show(&[edited]);
        assert_eq!(
            gallery.photo_objects()[0].section(),
            Some("Similar"),
            "{count}"
        );
        assert_eq!(folder[1].section(), None, "{count}");

        gallery.set_grouping(GroupMode::Folder, GroupDate::Taken);
        assert_eq!(gallery.photo_objects(), folder, "{count}");
    }
}

/// A second search shown without any scrolling left network photos without
/// thumbnails: only photos of the last settled viewport were generated.
#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn a_new_photo_list_does_not_wait_for_a_scroll_to_get_its_thumbnails() {
    gtk::init().unwrap();
    let photo = |id: i64| Photo {
        id,
        path: format!("/new-list/{id}.jpg"),
        ..Default::default()
    };
    let gallery = Gallery::new(
        &[photo(1)],
        180,
        |_| {},
        |_, _, _| {},
        |_, _, _, _| {},
        |_, _| {},
        |_| {},
    );
    let shown = photo_presentation_request(&gallery.photo_objects()[0], true).unwrap();
    crate::thumbnail_display::replace_visible_requests(vec![shown]);
    let wanted = |id: i64| {
        crate::thumbnail::current_generation_priority(&format!("/new-list/{id}.jpg"), true)
    };
    assert!(wanted(1) && !wanted(2));

    gallery.replace(&[photo(2)]);
    assert!(wanted(2));
}

#[test]
#[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
fn progressive_gallery_regroups_when_already_published_metadata_changes() {
    gtk::init().unwrap();
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.execute_batch(crate::db::SCHEMA).unwrap();
    for id in 1..=4001 {
        connection
            .execute(
                "INSERT INTO photos(id,path) VALUES (?1,?2)",
                rusqlite::params![id, format!("/late-group-metadata/{id}.jpg")],
            )
            .unwrap();
    }
    let photos = crate::db::photos(&connection, None, false, None).unwrap();
    let gallery = Gallery::new(
        &[],
        180,
        |_| {},
        |_, _, _| {},
        |_, _, _, _| {},
        |_, _| {},
        |_| {},
    );
    gallery.set_grouping(GroupMode::Month, GroupDate::Taken);
    gallery.replace(&photos);
    let context = glib::MainContext::default();
    while gallery.current_photos.borrow().is_empty() {
        context.iteration(false);
    }
    assert!(gallery.stream_building());
    let mut updated = photos[0].clone();
    updated.taken_at = Some("2020-01-02 12:00:00".into());
    gallery.update_photo(&updated);
    while gallery.stream_building() {
        context.iteration(false);
    }
    let ranges = gallery.group_ranges.borrow();
    assert_eq!(ranges[0].label, "Jan 2020");
    assert_eq!(ranges[0].start, 0);
    assert_eq!(ranges[0].end, 1);
    assert_eq!(ranges[1].label, "Unknown Date");
    assert_eq!(ranges[1].end, photos.len());
}
