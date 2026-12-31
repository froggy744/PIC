//! Library settings: what a library brings with it when it opens.
//!
//! Startup and the library switch both open a library through this module,
//! so a per-library preference is read in one place and both paths apply
//! the same values. Opening also clears what lasts one session only (the
//! rating filter and the saved metadata filters). The GTK adapter applies
//! the thumbnail preferences to the gallery without writing them back.
//!
//! Corner style stays with the theme engine, and the per-library window
//! session (view, scroll, sidebar sections) with `SessionState`.

use std::rc::Rc;

use rusqlite::Connection;

use super::{
    grid, grid_thumbnail_size_from_setting, group_date_for_sort, group_mode_from_key, saved_sort,
    RatingFilter, GROUP_MODE_SETTING_KEY, RATING_FILTER_SETTING_KEY,
};
use crate::db;
use crate::thumbnail::ThumbnailQuality;

/// How a library's gallery draws its thumbnails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ThumbnailPreferences {
    pub(super) fit_whole_photo: bool,
    pub(super) show_file_names: bool,
    /// How large cache thumbnails are made (process-wide).
    pub(super) quality: ThumbnailQuality,
    pub(super) zoom_animations: bool,
    pub(super) honeycomb_border_width: u32,
    pub(super) honeycomb_roundness: u32,
    /// The thumbnail size the user picked. `None`: no size of their own, so
    /// the gallery adopts the ~4-per-row default for the session only.
    pub(super) grid_size: Option<i32>,
}

/// Everything a library brings with it when it opens.
#[derive(Clone, Copy, Debug)]
pub(super) struct LibrarySettings {
    /// The saved date grouping, or `None` when the sort is not by a date.
    pub(super) group_mode: grid::GroupMode,
    pub(super) thumbnails: ThumbnailPreferences,
    pub(super) show_tooltips: bool,
    pub(super) show_photo_loading: bool,
    pub(super) photo_hover: crate::photo_hover::Effects,
    pub(super) show_scroll_label: bool,
    pub(super) show_photostrip: bool,
    pub(super) index_page: crate::library_home::look::IndexPage,
    pub(super) photostrip_size: i32,
}

impl LibrarySettings {
    /// Open a library: clear what lasts one session, then read its settings.
    /// The error is the metadata filters that could not be cleared; the
    /// rating filter reset only logs, as both callers always did.
    pub(super) fn open(connection: &Connection) -> Result<Self, String> {
        let cleared =
            db::delete_setting(connection, db::filters::SETTING).map_err(|error| error.to_string());
        // The rating filter is session-only: a stale saved star filter would
        // hide photos while the rating picker shows Clear.
        if let Err(error) = db::set_setting(
            connection,
            RATING_FILTER_SETTING_KEY,
            RatingFilter::All.key(),
        ) {
            eprintln!("Could not clear the photo rating filter of the opened library: {error}");
        }
        // History's All | Collages | Photos switch is session-only too.
        if let Err(error) = db::delete_setting(connection, db::browse_scope::HISTORY_KIND_SETTING) {
            eprintln!("Could not clear the History kind filter of the opened library: {error}");
        }
        cleared.map(|()| Self::read(connection))
    }

    /// Read a library's settings without changing anything.
    pub(super) fn read(connection: &Connection) -> Self {
        let text = |key| {
            db::setting(connection, key)
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        // The Library sort; History's own sort does not decide its grouping.
        let sort = saved_sort(connection, crate::sidebar::SidebarFilter::All);
        let group_mode = if group_date_for_sort(sort).is_some() {
            group_mode_from_key(&text(GROUP_MODE_SETTING_KEY))
        } else {
            grid::GroupMode::None
        };
        let saved_bool = |key| crate::settings::saved_bool(connection, key).unwrap_or(false);
        Self {
            group_mode,
            show_tooltips: crate::settings::tooltips::saved(connection),
            show_photo_loading: crate::photo_loading::saved(connection),
            photo_hover: crate::photo_hover::saved(connection),
            show_scroll_label: super::scroll_label::saved(connection),
            show_photostrip: crate::photostrip::saved(connection),
            index_page: crate::library_home::look::saved(connection),
            photostrip_size: crate::photostrip::saved_size(connection),
            thumbnails: ThumbnailPreferences {
                fit_whole_photo: saved_bool(db::THUMBNAIL_FIT_WHOLE_PHOTO_SETTING_KEY),
                show_file_names: saved_bool(db::THUMBNAIL_FILE_NAMES_SETTING_KEY),
                quality: db::thumbnail_quality(connection),
                zoom_animations: db::zoom_animations_enabled(connection),
                honeycomb_border_width: crate::settings::honeycomb_border_width(connection),
                honeycomb_roundness: crate::settings::honeycomb_roundness(connection),
                grid_size: grid_thumbnail_size_from_setting(connection),
            },
        }
    }
}

/// Apply the process-wide part of a library's thumbnail preferences. The
/// thumbnail cache is shared by every library and does not encode quality:
/// an entry smaller than the new quality is rebuilt in place when shown
/// (`thumbnail_needs_quality_upgrade`), as at startup.
pub(super) fn apply_process_wide(preferences: &ThumbnailPreferences) {
    crate::thumbnail::set_thumbnail_quality(preferences.quality);
}

/// The Thumbnail quality setting. The saved thumbnails stay: every library shares
/// them, and those of an offline drive cannot be made again. One that is too
/// small is replaced when it is shown, as after a library switch.
pub(super) fn change_quality(gallery: &grid::Gallery, quality: ThumbnailQuality) {
    if crate::thumbnail::thumbnail_size() == quality.edge() {
        return;
    }
    crate::thumbnail::set_thumbnail_quality(quality);
    grid::clear_folder_thumbnail_cache();
    gallery.refresh_thumbnails();
}

/// Apply the active library's display preferences without saving them again.
pub(super) fn apply_to_gallery(gallery: &Rc<grid::Gallery>, settings: &LibrarySettings) {
    crate::settings::tooltips::apply(settings.show_tooltips);
    crate::photo_loading::apply(settings.show_photo_loading);
    crate::photo_hover::apply(settings.photo_hover);
    super::scroll_label::apply(settings.show_scroll_label);
    crate::photostrip::apply(settings.show_photostrip);
    crate::photostrip::apply_size(settings.photostrip_size);
    let preferences = &settings.thumbnails;
    apply_process_wide(preferences);
    gallery.set_fit_whole_photo(preferences.fit_whole_photo);
    gallery.set_show_file_names(preferences.show_file_names);
    gallery.set_zoom_animations_enabled(preferences.zoom_animations);
    gallery.set_honeycomb_border_width(preferences.honeycomb_border_width);
    gallery.set_honeycomb_roundness(preferences.honeycomb_roundness);
    crate::library_home::look::apply_roundness(preferences.honeycomb_roundness);
    crate::library_home::look::apply(settings.index_page);
}

#[cfg(test)]
mod tests {
    use super::super::{
        SortDirection, SortField, SORT_DIRECTION_SETTING_KEY, SORT_FIELD_SETTING_KEY,
    };
    use super::*;
    use crate::library_home::look::IndexPage;

    fn library(settings: &[(&str, &str)]) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        for (key, value) in settings {
            db::set_setting(&connection, key, value).unwrap();
        }
        connection
    }

    #[test]
    fn a_library_with_no_saved_values_opens_with_the_startup_defaults() {
        let connection = library(&[]);
        let settings = LibrarySettings::open(&connection).unwrap();
        let sort = saved_sort(&connection, crate::sidebar::SidebarFilter::All);
        assert_eq!(sort.field, SortField::DateTaken);
        assert_eq!(sort.direction, SortDirection::Descending);
        assert!(settings.show_tooltips);
        assert!(settings.show_photo_loading);
        assert!(settings.show_photostrip);
        assert_eq!(settings.index_page, IndexPage::Honeycomb);
        assert!(settings.show_scroll_label);
        crate::window::scroll_label::save(&connection, false).unwrap();
        assert!(!LibrarySettings::read(&connection).show_scroll_label);
        crate::window::scroll_label::apply(true);
        let hover = settings.photo_hover;
        assert_eq!(hover.motion, crate::photo_hover::Motion::Zoom);
        assert_eq!(hover.size.name, "Standard *");
        assert!(hover.shadow && !hover.outline);
        assert_eq!(settings.photostrip_size, 64);
        assert_eq!(settings.group_mode, grid::GroupMode::None);
        assert_eq!(
            settings.thumbnails,
            ThumbnailPreferences {
                fit_whole_photo: false,
                show_file_names: false,
                quality: ThumbnailQuality::Standard,
                zoom_animations: true,
                honeycomb_border_width: crate::settings::honeycomb_border_width(&library(&[])),
                honeycomb_roundness: 18,
                grid_size: None,
            }
        );
    }

    #[test]
    fn a_library_keeps_every_saved_preference() {
        let connection = library(&[
            (SORT_FIELD_SETTING_KEY, "date-added"),
            (SORT_DIRECTION_SETTING_KEY, "ascending"),
            (GROUP_MODE_SETTING_KEY, "year"),
            (db::THUMBNAIL_FIT_WHOLE_PHOTO_SETTING_KEY, "true"),
            (db::THUMBNAIL_FILE_NAMES_SETTING_KEY, "true"),
            (db::THUMBNAIL_HIGH_QUALITY_SETTING_KEY, "true"),
            (db::ZOOM_ANIMATIONS_ENABLED_SETTING_KEY, "false"),
            ("show-tooltips", "false"),
            ("show-photo-loading", "false"),
            ("show-photostrip", "false"),
            ("index-page", "blocks"),
            ("photo-hover-shadow", "false"),
            ("photo-hover-outline", "true"),
            ("photo-hover-zoom", "true"),
            ("photo-hover-size", "strong"),
            ("photostrip-size", "112"),
            ("honeycomb.gap", "borderless"),
            ("honeycomb.roundness", "60"),
            (super::super::GRID_THUMBNAIL_SIZE_SETTING_KEY, "256"),
        ]);
        let settings = LibrarySettings::read(&connection);
        let sort = saved_sort(&connection, crate::sidebar::SidebarFilter::All);
        assert_eq!(sort.field, SortField::DateAdded);
        assert_eq!(sort.direction, SortDirection::Ascending);
        assert!(!settings.show_tooltips);
        assert!(!settings.show_photo_loading);
        assert!(!settings.show_photostrip);
        assert_eq!(settings.index_page, IndexPage::Blocks);
        let hover = settings.photo_hover;
        assert_eq!(hover.motion, crate::photo_hover::Motion::Zoom);
        assert_eq!(hover.size.name, "Strong");
        assert!(!hover.shadow && hover.outline);
        assert_eq!(settings.photostrip_size, 112);
        assert_eq!(settings.group_mode, grid::GroupMode::Year);
        assert_eq!(
            settings.thumbnails,
            ThumbnailPreferences {
                fit_whole_photo: true,
                show_file_names: true,
                quality: ThumbnailQuality::High,
                zoom_animations: false,
                honeycomb_border_width: 0,
                honeycomb_roundness: 60,
                grid_size: Some(256),
            }
        );
    }

    /// Drift bug 2: the switch grouped by date under a name sort.
    #[test]
    fn date_grouping_needs_a_date_sort() {
        for (sort, expected) in [
            ("date-taken", grid::GroupMode::Month),
            ("date-added", grid::GroupMode::Month),
            ("name", grid::GroupMode::None),
            ("rating", grid::GroupMode::None),
        ] {
            let settings = LibrarySettings::read(&library(&[
                (SORT_FIELD_SETTING_KEY, sort),
                (GROUP_MODE_SETTING_KEY, "month"),
            ]));
            assert_eq!(settings.group_mode, expected, "sort {sort}");
        }
    }

    /// Drift bug 3: the untouched legacy default is no size of the user's own.
    #[test]
    fn the_legacy_default_size_is_no_saved_size() {
        let settings = LibrarySettings::read(&library(&[(
            super::super::GRID_THUMBNAIL_SIZE_SETTING_KEY,
            &super::super::LEGACY_GRID_THUMBNAIL_SIZE.to_string(),
        )]));
        assert_eq!(settings.thumbnails.grid_size, None);
    }

    #[test]
    fn opening_clears_the_session_only_filters_and_reading_does_not() {
        let saved = [
            (RATING_FILTER_SETTING_KEY, "4"),
            (db::filters::SETTING, "{\"rules\":[]}"),
        ];
        let read_only = library(&saved);
        LibrarySettings::read(&read_only);
        assert_eq!(
            db::setting(&read_only, RATING_FILTER_SETTING_KEY)
                .unwrap()
                .as_deref(),
            Some("4")
        );

        let opened = library(&saved);
        LibrarySettings::open(&opened).unwrap();
        assert_eq!(
            db::setting(&opened, RATING_FILTER_SETTING_KEY)
                .unwrap()
                .as_deref(),
            Some(RatingFilter::All.key())
        );
        assert_eq!(db::setting(&opened, db::filters::SETTING).unwrap(), None);
    }

    /// Drift bug 1: High quality follows each library through A → B → A,
    /// including a library that never saved the preference.
    #[test]
    fn high_quality_follows_each_library_through_a_switch() {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::thumbnail::set_high_quality_thumbnails_enabled(self.0);
            }
        }
        let _restore = Restore(crate::thumbnail::high_quality_thumbnails_enabled());
        let a = library(&[(db::THUMBNAIL_HIGH_QUALITY_SETTING_KEY, "true")]);
        let b = library(&[]);
        for (connection, expected) in [(&a, true), (&b, false), (&a, true)] {
            apply_process_wide(&LibrarySettings::open(connection).unwrap().thumbnails);
            assert_eq!(
                crate::thumbnail::high_quality_thumbnails_enabled(),
                expected
            );
            // A 320 px entry left in the shared cache by the other library is
            // rebuilt in place only when this library wants 640 px.
            assert_eq!(
                crate::thumbnail::thumbnail_needs_quality_upgrade(320, 213),
                expected
            );
        }
    }

    #[test]
    fn opening_never_writes_a_preference() {
        let connection = library(&[]);
        LibrarySettings::open(&connection).unwrap();
        let mut keys: Vec<String> = connection
            .prepare("SELECT key FROM settings ORDER BY key")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        keys.retain(|key| key != RATING_FILTER_SETTING_KEY);
        assert!(keys.is_empty(), "opening saved {keys:?}");
    }
}

/// What the library switch display test drives: the window's real switch
/// and the state it must leave behind. Test builds only.
#[cfg(test)]
pub(super) const SWITCH_PROBE: &str = "pic-test-library-switch-probe";

#[cfg(test)]
pub(super) struct SwitchProbe {
    pub(super) switch: Rc<dyn Fn(&str) -> Result<(), String>>,
    pub(super) gallery: Rc<grid::Gallery>,
    pub(super) group_mode: Rc<std::cell::Cell<grid::GroupMode>>,
    pub(super) filter: Rc<super::NavigationFilter>,
    pub(super) open_collage: Rc<dyn Fn(Vec<i64>)>,
    pub(super) open_edit: Rc<dyn Fn(i64)>,
    pub(super) edit_editor: Rc<std::cell::RefCell<Option<crate::edit::EditEditor>>>,
    pub(super) main_stack: gtk4::Stack,
    pub(super) context: super::PhotoActionContext,
}

/// The real window switching A → B → A. Each library differs in the three
/// preferences the switch used to drift on; B saves none of them.
///
/// Uses the library registry, so it refuses to run unless `XDG_DATA_HOME`
/// and `XDG_CACHE_HOME` point into the temporary directory:
///
///   d=$(mktemp -d); xvfb-run -a -s "-screen 0 1920x1080x24" env -u WAYLAND_DISPLAY \
///     GDK_BACKEND=x11 GSK_RENDERER=cairo XDG_DATA_HOME=$d/data XDG_CACHE_HOME=$d/cache \
///     XDG_CONFIG_HOME=$d/config cargo test --locked \
///     a_library_switch_applies_the_settings_startup_applies -- --ignored --test-threads=1
#[cfg(test)]
mod switch_tests {
    use super::super::{SORT_DIRECTION_SETTING_KEY, SORT_FIELD_SETTING_KEY};
    use super::*;
    use gtk4::{gio, glib};
    use libadwaita as adw;
    use libadwaita::prelude::*;
    use std::time::{Duration, Instant};

    fn settle() {
        let context = glib::MainContext::default();
        let until = Instant::now() + Duration::from_millis(900);
        while Instant::now() < until {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn private_directory(variable: &str) -> std::path::PathBuf {
        let path = std::path::PathBuf::from(
            std::env::var_os(variable)
                .unwrap_or_else(|| panic!("{variable} must point into the temporary directory")),
        );
        assert!(
            path.starts_with(std::env::temp_dir()),
            "{variable} must point into the temporary directory, not {}",
            path.display()
        );
        path
    }

    /// A few photos in one folder, shown in All Photos when the library opens.
    fn add_photos(connection: &Connection, directory: &std::path::Path) {
        // These tests open on the gallery, not on Home.
        db::set_start_on_home(connection, false).unwrap();
        std::fs::create_dir_all(directory).unwrap();
        connection
            .execute(
                "INSERT INTO folders(id,path,name) VALUES (1,?1,'Switch test')",
                [directory.to_str().unwrap()],
            )
            .unwrap();
        for id in 1..=6 {
            let path = directory.join(format!("photo-{id}.png"));
            image::RgbImage::from_pixel(32, 24, image::Rgb([80, 140, 210]))
                .save(&path)
                .unwrap();
            connection
                .execute(
                    "INSERT INTO photos(id,path,folder_id,width,height,added_at) VALUES (?1,?2,1,32,24,?1)",
                    rusqlite::params![id, path.to_str().unwrap()],
                )
                .unwrap();
        }
        super::super::record_session(
            connection,
            super::super::SessionChange::View(crate::sidebar::SidebarFilter::All),
        )
        .unwrap();
    }

    #[test]
    #[ignore = "requires a GTK display and private XDG directories; see the module comment"]
    fn high_quality_sharpens_saved_thumbnails_and_deletes_none() {
        private_directory("XDG_CACHE_HOME");
        adw::init().unwrap();
        let folder = std::env::temp_dir().join(format!("pic-quality-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        for id in 1..=2 {
            let path = folder.join(format!("{id}.jpg"));
            image::RgbImage::from_pixel(1200, 800, image::Rgb([80, 140, 210]))
                .save(&path)
                .unwrap();
            connection
                .execute(
                    "INSERT INTO photos(id,path,width,height,mtime,size_bytes)
                     VALUES (?1,?2,1200,800,5,6)",
                    rusqlite::params![id, path.to_str().unwrap()],
                )
                .unwrap();
        }
        crate::thumbnail::set_high_quality_thumbnails_enabled(false);
        let photos = db::photos(&connection, None, false, None).unwrap();
        let saved: Vec<_> = photos
            .iter()
            .map(|photo| crate::thumbnail::create(&photo.path, photo.mtime, photo.size_bytes))
            .collect::<Result<_, _>>()
            .unwrap();
        let size = |path| image::image_dimensions(path).unwrap().0;
        assert_eq!(size(&saved[0]), 320);

        // Only the first photo is shown; the other stands for the rest.
        let gallery = grid::Gallery::new(
            &photos[..1],
            220,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        );
        let window = adw::Window::builder()
            .default_width(900)
            .default_height(700)
            .content(&gallery.root)
            .build();
        window.present();
        settle();
        // The main window does this with every frame.
        gallery.present_frame();
        let shown = photos[0].path.clone();
        let (shown, other) = saved.iter().partition::<Vec<_>, _>(|path| {
            **path == crate::thumbnail::cache_path(&shown, Some(5), Some(6)).unwrap()
        });
        change_quality(&gallery, ThumbnailQuality::High);
        assert!(
            saved.iter().all(|path| path.is_file()),
            "a thumbnail is gone"
        );
        let until = Instant::now() + Duration::from_secs(8);
        while size(shown[0]) != 640 && Instant::now() < until {
            settle();
        }
        assert_eq!((size(shown[0]), size(other[0])), (640, 320));
        crate::thumbnail::set_high_quality_thumbnails_enabled(false);
        window.close();
        std::fs::remove_dir_all(folder).unwrap();
    }

    fn find_class(widget: &gtk4::Widget, class: &str) -> Option<gtk4::Widget> {
        if widget.has_css_class(class) {
            return Some(widget.clone());
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            if let Some(found) = find_class(&widget, class) {
                return Some(found);
            }
            child = widget.next_sibling();
        }
        None
    }

    fn saved_size(path: &std::path::Path) -> Option<String> {
        db::setting(
            &db::open_existing(path).unwrap(),
            super::super::GRID_THUMBNAIL_SIZE_SETTING_KEY,
        )
        .unwrap()
    }

    #[test]
    #[ignore = "requires a GTK display and private XDG directories; see the module comment"]
    fn a_library_switch_applies_the_settings_startup_applies() {
        let data = private_directory("XDG_DATA_HOME");
        private_directory("XDG_CACHE_HOME");
        adw::init().unwrap();
        let app = adw::Application::builder()
            .application_id("io.pic.LibrarySwitchTest")
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();

        let root = data.join(format!("library-switch-{}", std::process::id()));
        let a = db::create_library(&root.join("a.db"), "A", "").unwrap();
        let b = db::create_library(&root.join("b.db"), "B", "").unwrap();
        // C is empty, so it opens on the Library page with the gallery hidden.
        let c = db::create_library(&root.join("c.db"), "C", "").unwrap();
        let connection_a = db::open(&a.path).unwrap();
        add_photos(&connection_a, &root.join("photos-a"));
        for (key, value) in [
            (db::THUMBNAIL_HIGH_QUALITY_SETTING_KEY, "true"),
            (SORT_FIELD_SETTING_KEY, "date-taken"),
            (GROUP_MODE_SETTING_KEY, "month"),
            (super::super::GRID_THUMBNAIL_SIZE_SETTING_KEY, "256"),
        ] {
            db::set_setting(&connection_a, key, value).unwrap();
        }
        {
            // B saves a name sort with month grouping, and no quality or size.
            let connection_b = db::open(&b.path).unwrap();
            add_photos(&connection_b, &root.join("photos-b"));
            db::set_setting(&connection_b, SORT_FIELD_SETTING_KEY, "name").unwrap();
            db::set_setting(&connection_b, GROUP_MODE_SETTING_KEY, "month").unwrap();
        }

        let window = super::super::build(&app, connection_a);
        window.present();
        settle();
        let probe = unsafe { window.data::<SwitchProbe>(SWITCH_PROBE).unwrap().as_ref() };
        let gallery_width = || probe.gallery.current_zoom_width();
        assert!(
            crate::thumbnail::high_quality_thumbnails_enabled(),
            "startup: A's quality"
        );
        assert_eq!(
            probe.group_mode.get(),
            grid::GroupMode::Month,
            "startup: A's grouping"
        );
        assert_eq!(gallery_width(), 256, "startup: A's size");

        // The filter panel's pin is the user's: it goes along (issue #314).
        let pin = find_class(window.upcast_ref(), "metadata-filter-pin");
        let pin = pin.and_downcast::<gtk4::ToggleButton>().unwrap();
        let saved_pin = |path: &std::path::Path| {
            db::setting(&db::open_existing(path).unwrap(), "metadata_filter_pinned").unwrap()
        };
        pin.set_active(true);

        (probe.switch)(&b.id).unwrap();
        settle();
        assert!(pin.is_active());
        assert_eq!(saved_pin(&b.path).as_deref(), Some("1"), "B starts pinned");
        pin.set_active(false);
        // Collect every drift so one run shows each bug red or green.
        let mut drift = Vec::new();
        if crate::thumbnail::high_quality_thumbnails_enabled() {
            drift.push("bug 1: B keeps A's High quality thumbnails");
        }
        if probe.group_mode.get() != grid::GroupMode::None {
            drift.push("bug 2: B groups by month under a name sort");
        }
        if gallery_width() == 256 {
            drift.push("bug 3: B keeps A's thumbnail size");
        }
        assert!(drift.is_empty(), "{drift:#?}");
        assert_eq!(saved_size(&b.path), None, "B's missing size was saved");
        let surface = probe.gallery.zoom_surface_width_for_tests();
        assert!(surface > 0, "B's gallery is on screen");
        assert_eq!(
            gallery_width(),
            crate::grid::zoom_level_for_four_columns(surface),
            "B adopts the ~4-per-row default, as at startup"
        );

        (probe.switch)(&a.id).unwrap();
        settle();
        assert!(!pin.is_active());
        assert_eq!(saved_pin(&a.path).as_deref(), Some("0"), "unpinned in B");
        assert!(
            crate::thumbnail::high_quality_thumbnails_enabled(),
            "back to A's quality"
        );
        assert_eq!(
            probe.group_mode.get(),
            grid::GroupMode::Month,
            "back to A's grouping"
        );
        assert_eq!(gallery_width(), 256, "back to A's size");
        assert_eq!(
            saved_size(&a.path).as_deref(),
            Some("256"),
            "A's size changed"
        );
        // Applying B's settings wrote none of the preferences B never saved.
        let connection_b = db::open_existing(&b.path).unwrap();
        for key in [
            super::super::GRID_THUMBNAIL_SIZE_SETTING_KEY,
            db::THUMBNAIL_HIGH_QUALITY_SETTING_KEY,
            db::THUMBNAIL_FIT_WHOLE_PHOTO_SETTING_KEY,
            db::THUMBNAIL_FILE_NAMES_SETTING_KEY,
            db::ZOOM_ANIMATIONS_ENABLED_SETTING_KEY,
            "honeycomb.border-width",
            "honeycomb.roundness",
            SORT_DIRECTION_SETTING_KEY,
        ] {
            assert_eq!(
                db::setting(&connection_b, key).unwrap(),
                None,
                "B saved {key}"
            );
        }
        assert_eq!(
            db::setting(&connection_b, GROUP_MODE_SETTING_KEY)
                .unwrap()
                .as_deref(),
            Some("month"),
            "B's own grouping preference must survive, only its use is gated"
        );

        // An empty library opens on the Library page: the gallery adopts the
        // default for the width it last had, or startup's fallback size if
        // it never had one.
        (probe.switch)(&c.id).unwrap();
        settle();
        let surface = probe.gallery.zoom_surface_width_for_tests();
        let expected = if surface > 0 {
            crate::grid::zoom_level_for_four_columns(surface)
        } else {
            super::super::DEFAULT_GRID_THUMBNAIL_SIZE
        };
        assert_eq!(gallery_width(), expected, "C's size");
        assert_eq!(saved_size(&c.path), None, "C's missing size was saved");
        window.close();
    }

    /// A library left in one of its albums reopens there, whatever albums
    /// the library PIC started with has. A library that cannot be read
    /// changes nothing: the open one stays open. Needs the same private
    /// directories as the test above.
    #[test]
    #[ignore = "requires a GTK display and private XDG directories; see the module comment"]
    fn a_library_switch_reopens_its_own_album_or_keeps_the_open_library() {
        let data = private_directory("XDG_DATA_HOME");
        private_directory("XDG_CACHE_HOME");
        adw::init().unwrap();
        let app = adw::Application::builder()
            .application_id("io.pic.LibrarySwitchAlbumTest")
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();

        let root = data.join(format!("library-album-{}", std::process::id()));
        let a = db::create_library(&root.join("a.db"), "A", "").unwrap();
        let b = db::create_library(&root.join("b.db"), "B", "").unwrap();
        let broken = db::create_library(&root.join("broken.db"), "Broken", "").unwrap();
        let connection_a = db::open(&a.path).unwrap();
        add_photos(&connection_a, &root.join("photos-a"));
        let album = {
            let connection = db::open(&b.path).unwrap();
            add_photos(&connection, &root.join("photos-b"));
            let album = db::create_album(&connection, "Only in B").unwrap().id;
            super::super::record_session(
                &connection,
                super::super::SessionChange::View(crate::sidebar::SidebarFilter::Album(album)),
            )
            .unwrap();
            album
        };
        {
            // It opens, but its folder list cannot be read.
            let connection = db::open(&broken.path).unwrap();
            add_photos(&connection, &root.join("photos-broken"));
            connection
                .execute("UPDATE folders SET name = x'ff'", [])
                .unwrap();
        }
        db::select_library(&a.id).unwrap();

        let window = super::super::build(&app, connection_a);
        window.present();
        settle();
        let probe = unsafe { window.data::<SwitchProbe>(SWITCH_PROBE).unwrap().as_ref() };

        let mut wrong = Vec::new();
        assert!((probe.switch)(&broken.id).is_err());
        settle();
        if db::active_database_path().unwrap() != a.path {
            wrong.push("a failed switch left the other library active".to_owned());
        }
        assert_eq!(probe.filter.get(), crate::sidebar::SidebarFilter::All);
        assert_eq!(probe.gallery.photo_objects().len(), 6);

        (probe.switch)(&b.id).unwrap();
        settle();
        if probe.filter.get() != crate::sidebar::SidebarFilter::Album(album) {
            wrong.push(format!("B opened on {:?}", probe.filter.get()));
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        window.close();
    }

    /// Work open in one library ends there: its collage is saved as that
    /// library's draft, its edit on that library's photo, and nothing of it
    /// reaches the library that opens. Needs the same private directories as
    /// the tests above.
    #[test]
    #[ignore = "requires a GTK display and private XDG directories; see the module comment"]
    fn a_library_switch_ends_open_work_in_its_own_library() {
        let data = private_directory("XDG_DATA_HOME");
        private_directory("XDG_CACHE_HOME");
        adw::init().unwrap();
        let app = adw::Application::builder()
            .application_id("io.pic.LibrarySwitchWorkTest")
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();

        let root = data.join(format!("library-work-{}", std::process::id()));
        let a = db::create_library(&root.join("a.db"), "A", "").unwrap();
        let b = db::create_library(&root.join("b.db"), "B", "").unwrap();
        let connection_a = db::open(&a.path).unwrap();
        add_photos(&connection_a, &root.join("photos-a"));
        add_photos(&db::open(&b.path).unwrap(), &root.join("photos-b"));
        let draft_key = crate::collage::DRAFT_SETTING_KEY;
        let setting = |path: &std::path::Path| {
            db::setting(&db::open_existing(path).unwrap(), draft_key).unwrap()
        };
        let recipe = |path: &std::path::Path| {
            db::photo(&db::open_existing(path).unwrap(), 2)
                .unwrap()
                .unwrap()
                .edit_recipe
        };
        db::select_library(&a.id).unwrap();
        let window = super::super::build(&app, connection_a);
        window.present();
        settle();
        let probe = unsafe { window.data::<SwitchProbe>(SWITCH_PROBE).unwrap().as_ref() };
        let page = || probe.main_stack.visible_child_name().unwrap().to_string();

        let mut wrong = Vec::new();
        (probe.open_collage)(vec![1, 2, 3]);
        settle();
        assert_eq!(page(), "collage");
        (probe.switch)(&b.id).unwrap();
        settle();
        if setting(&a.path).is_none() {
            wrong.push("A lost its collage draft".to_owned());
        }
        if setting(&b.path).is_some() {
            wrong.push("A's collage became B's draft".to_owned());
        }

        // The collage picking photos in the gallery ends too.
        db::set_setting(&db::open_existing(&b.path).unwrap(), draft_key, "").unwrap();
        (probe.open_collage)(vec![1, 2, 3]);
        settle();
        let window_widget = window.clone().upcast::<gtk4::Widget>();
        let button = |text: &str| {
            widgets(&window_widget)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk4::Button>().ok())
                .find(|button| {
                    button.is_mapped()
                        && (has_label(button.upcast_ref(), text)
                            || button.tooltip_text().is_some_and(|tip| tip == text))
                })
        };
        button("Add photos from library")
            .expect("Add Photos")
            .emit_clicked();
        settle();
        assert!(button("Add Selected to Collage").is_some());
        (probe.switch)(&a.id).unwrap();
        settle();
        if button("Add Selected to Collage").is_some() {
            wrong.push("B's collage still picks photos in A".to_owned());
        }

        // An unsaved edit is saved on the photo it was made on.
        (probe.open_edit)(2);
        settle();
        assert_eq!(page(), "edit");
        probe
            .edit_editor
            .borrow()
            .as_ref()
            .unwrap()
            .change_for_tests();
        (probe.switch)(&b.id).unwrap();
        settle();
        if recipe(&a.path).is_empty() {
            wrong.push("the edit made in A was lost".to_owned());
        }
        if !recipe(&b.path).is_empty() {
            wrong.push("the edit made in A was saved in B".to_owned());
        }

        // An editor still on its way in does not arrive in the next library.
        (probe.open_edit)(3);
        (probe.switch)(&a.id).unwrap();
        for _ in 0..3 {
            settle();
        }
        if page() == "edit" {
            wrong.push("B's editor opened over A".to_owned());
        }

        // Locate opens the photo's folder, in the library it was asked in.
        let locate = |library: &std::path::Path| {
            let photo = db::photo(&db::open_existing(library).unwrap(), 2);
            let path = photo.unwrap().unwrap().path;
            let progress = &probe.context.operation_progress;
            progress.locate_for_tests(path.into());
        };
        let in_folder = || matches!(probe.filter.get(), crate::sidebar::SidebarFilter::Folder(_));
        assert!(!in_folder());
        locate(&a.path);
        (probe.switch)(&b.id).unwrap();
        settle();
        if in_folder() {
            wrong.push("a photo located in A opened a folder of B".to_owned());
        }
        locate(&b.path);
        settle();
        if !in_folder() {
            wrong.push("Locate did not open the photo's folder".to_owned());
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        window.close();
    }

    /// What is shown follows the library: the Sort menu after a switch, the
    /// Albums page after a rating filter, and every surface after the library
    /// is cleared under an open folder. Needs the same private directories as
    /// the tests above.
    #[test]
    #[ignore = "requires a GTK display and private XDG directories; see the module comment"]
    fn a_library_switch_or_clear_reaches_every_surface() {
        use crate::sidebar::SidebarFilter;
        let data = private_directory("XDG_DATA_HOME");
        private_directory("XDG_CACHE_HOME");
        adw::init().unwrap();
        let app = adw::Application::builder()
            .application_id("io.pic.LibraryChangeTest")
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();

        let root = data.join(format!("library-change-{}", std::process::id()));
        let a = db::create_library(&root.join("a.db"), "A", "").unwrap();
        let b = db::create_library(&root.join("b.db"), "B", "").unwrap();
        let connection_a = db::open(&a.path).unwrap();
        add_photos(&connection_a, &root.join("photos-a"));
        db::set_setting(&connection_a, SORT_FIELD_SETTING_KEY, "date-taken").unwrap();
        db::set_setting(&connection_a, GROUP_MODE_SETTING_KEY, "month").unwrap();
        {
            let connection = db::open(&b.path).unwrap();
            add_photos(&connection, &root.join("photos-b"));
            db::set_setting(&connection, SORT_FIELD_SETTING_KEY, "name").unwrap();
            let album = db::create_album(&connection, "Trip").unwrap().id;
            db::add_photos_to_album(&connection, album, &[1, 2]).unwrap();
        }
        db::select_library(&a.id).unwrap();
        let window = super::super::build(&app, connection_a);
        window.present();
        settle();
        let window_widget = window.clone().upcast::<gtk4::Widget>();
        let probe = unsafe { window.data::<SwitchProbe>(SWITCH_PROBE).unwrap().as_ref() };
        let radios = |text: &str| -> Vec<gtk4::CheckButton> {
            widgets(&window_widget)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk4::CheckButton>().ok())
                .filter(|radio| radio.label().is_some_and(|label| label == text))
                .collect()
        };
        let ticked = |text: &str| radios(text).iter().any(|radio| radio.is_active());
        assert!(ticked("Date taken") && ticked("Month"), "startup");

        let mut wrong = Vec::new();
        (probe.switch)(&b.id).unwrap();
        settle();
        if !ticked("Name") || !ticked("None") {
            wrong.push("143: the Sort menu still shows A's choices");
        }

        let enter = |filter| {
            let connection = probe.context.connection.borrow();
            super::super::record_session(&*connection, super::super::SessionChange::View(filter))
                .unwrap();
            drop(connection);
            probe.filter.set(filter);
        };
        // The Albums page counts what the rating filter lets through.
        let card_count = |count: &str| {
            widgets(&window_widget).iter().any(|widget| {
                widget.has_css_class("album-photo-count")
                    && widget
                        .downcast_ref::<gtk4::Label>()
                        .is_some_and(|label| label.label().starts_with(count))
            })
        };
        enter(SidebarFilter::Albums);
        probe
            .context
            .albums
            .changed(super::super::AlbumChange::Shown);
        settle();
        assert!(card_count("2"), "the album starts with its two photos");
        // No test photo has a rating.
        radios("★★★★★ 5")
            .first()
            .expect("the rating filter")
            .set_active(true);
        settle();
        if card_count("2") {
            wrong.push("145: the Albums page ignores the rating filter");
        }

        // Clear all, with a folder open.
        enter(SidebarFilter::Folder(1));
        db::clear_all(&probe.context.connection.borrow()).unwrap();
        super::super::library_changed(&probe.context, super::super::LibraryChange::Cleared);
        settle();
        if probe.filter.get() != SidebarFilter::All {
            wrong.push("142: the removed folder is still the open destination");
        }
        let saved: i64 = probe
            .context
            .connection
            .borrow()
            .query_row(
                "SELECT count(*) FROM settings WHERE value = 'folder:1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        if saved > 0 {
            wrong.push("142: the removed folder is still the saved view");
        }
        if !probe.gallery.photo_objects().is_empty() {
            wrong.push("144: the gallery still shows cleared photos");
        }
        let row = widgets(&window_widget)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk4::ListBoxRow>().ok())
            .any(|row| has_label(row.upcast_ref(), "Trip"));
        if row {
            wrong.push("144: the sidebar still lists a cleared album");
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        window.close();
    }

    fn widgets(widget: &gtk4::Widget) -> Vec<gtk4::Widget> {
        let mut found = vec![widget.clone()];
        let mut child = widget.first_child();
        while let Some(widget) = child {
            found.extend(widgets(&widget));
            child = widget.next_sibling();
        }
        found
    }

    fn has_label(widget: &gtk4::Widget, text: &str) -> bool {
        widgets(widget).iter().any(|child| {
            child
                .downcast_ref::<gtk4::Label>()
                .is_some_and(|label| label.label() == text)
        })
    }

    /// The date browser month All Photos was left on belongs to that
    /// library: another one opens All Photos as a plain gallery. Needs the
    /// same private directories as the tests above.
    #[test]
    #[ignore = "requires a GTK display and private XDG directories; see the module comment"]
    fn a_library_switch_forgets_the_month_all_photos_was_left_on() {
        let data = private_directory("XDG_DATA_HOME");
        private_directory("XDG_CACHE_HOME");
        adw::init().unwrap();
        let app = adw::Application::builder()
            .application_id("io.pic.LibrarySwitchMonthTest")
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();

        let root = data.join(format!("library-month-{}", std::process::id()));
        let a = db::create_library(&root.join("a.db"), "A", "").unwrap();
        let b = db::create_library(&root.join("b.db"), "B", "").unwrap();
        let connection_a = db::open(&a.path).unwrap();
        add_photos(&connection_a, &root.join("photos-a"));
        add_photos(&db::open(&b.path).unwrap(), &root.join("photos-b"));
        db::select_library(&a.id).unwrap();
        let window = super::super::build(&app, connection_a);
        window.set_default_size(1500, 900);
        window.present();
        settle();
        let root = window.clone().upcast::<gtk4::Widget>();
        let probe = unsafe { window.data::<SwitchProbe>(SWITCH_PROBE).unwrap().as_ref() };
        let date_browser = widgets(&root)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk4::ToggleButton>().ok())
            .find(|toggle| {
                toggle
                    .tooltip_text()
                    .is_some_and(|text| text.starts_with("Browse by date"))
            })
            .expect("the date browser button");
        let open_row = |text: &str| {
            widgets(&root)
                .into_iter()
                .filter_map(|widget| widget.downcast::<gtk4::ListBoxRow>().ok())
                .find(|row| row.is_mapped() && has_label(row.upcast_ref(), text))
                .unwrap_or_else(|| panic!("no sidebar row '{text}'"))
                .activate();
            settle();
            settle();
        };

        date_browser.emit_clicked();
        settle();
        // The test photos have no capture date.
        widgets(&root)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk4::Button>().ok())
            .find(|button| button.is_mapped() && has_label(button.upcast_ref(), "Unknown Date"))
            .expect("the Unknown Date tile")
            .emit_clicked();
        settle();
        open_row("Favourites");
        open_row("All Photos");
        assert!(
            date_browser.is_active(),
            "the same library comes back to it"
        );

        open_row("Favourites");
        (probe.switch)(&b.id).unwrap();
        settle();
        open_row("Favourites");
        open_row("All Photos");
        assert!(!date_browser.is_active(), "B has no month to come back to");
        assert_eq!(probe.gallery.photo_objects().len(), 6);
        window.close();
    }
}
