//! Photo change: the GTK adapter for [`photo_change::plan`].
//!
//! Every place that changes photos writes the change, then calls
//! [`photo_changed`] once with a [`PhotoChange`] carrying the new values.
//! This module gives the values to every photo object on screen (the
//! gallery's, the viewer's own, the photo a menu acted on, the shown one),
//! then does what the plan asks: rewrite or clear the InfoBar and the
//! Properties panel in front, recount the Library and album counts, and
//! keep, trim or rebuild the photos being browsed. It is the only writer of
//! the InfoBar's photo facts and the Library counts after a photo change.

use std::collections::HashSet;

use super::photo_change::{self, ChangeKind, ChangeView, Shown};
use super::photo_marks::{MarkChange, MarkPlan, Membership};
use super::{
    browse_scope, refresh_grid_after_change, reorder_folder_stream, Front, PhotoActionContext,
    PropertiesSurface,
};
use crate::db;
use crate::grid::folder_stream::StreamEvent;
use crate::photo_object::PhotoObject;
use crate::sidebar;

/// A change already written to the database, with the values it wrote.
pub(super) enum PhotoChange<'a> {
    /// New marks; `anchor` is the photo the control acted on.
    Marks {
        plan: &'a MarkPlan,
        anchor: &'a PhotoObject,
    },
    /// New edit recipes, by photo id. A bulk edit reports each slice with
    /// `more_coming`, then its end with no recipes.
    Recipes {
        updates: &'a [(i64, String)],
        more_coming: bool,
    },
    /// The rotation was saved (a quarter turn of this photo).
    Rotated(&'a PhotoObject),
    /// The file and its path were renamed.
    Renamed(&'a PhotoObject),
    /// A tag was added to or removed from these photos.
    Tagged(&'a [i64]),
    /// Moved to the system Trash.
    Trashed(&'a [i64]),
    /// The scanner re-read these photos.
    Indexed(&'a [db::Photo]),
    /// The scanner found these photos gone.
    Removed(&'a [i64]),
}

impl PhotoChange<'_> {
    fn kind(&self) -> ChangeKind {
        match self {
            Self::Marks { plan, .. } => ChangeKind::Marks(plan.membership),
            Self::Recipes { more_coming, .. } => ChangeKind::Recipes {
                more_coming: *more_coming,
            },
            Self::Rotated(_) => ChangeKind::Rotated,
            Self::Renamed(_) => ChangeKind::Renamed,
            Self::Tagged(_) => ChangeKind::Tagged,
            Self::Trashed(_) => ChangeKind::Trashed,
            Self::Indexed(_) => ChangeKind::Indexed,
            Self::Removed(_) => ChangeKind::Removed,
        }
    }

    fn ids(&self) -> Vec<i64> {
        match self {
            Self::Marks { plan, .. } => plan.ids.clone(),
            Self::Recipes { updates, .. } => updates.iter().map(|(id, _)| *id).collect(),
            Self::Rotated(photo) | Self::Renamed(photo) => vec![photo.id()],
            Self::Tagged(ids) | Self::Trashed(ids) | Self::Removed(ids) => ids.to_vec(),
            Self::Indexed(records) => records.iter().map(|record| record.id).collect(),
        }
    }
}

fn lightbox_shown(context: &PhotoActionContext) -> bool {
    context
        .front
        .upgrade()
        .is_some_and(|front| front.current() == Front::Lightbox)
}

/// The viewer or Compare is in front: the viewer's Properties panel is the
/// one shown, for the one photo in front.
fn photo_view_shown(context: &PhotoActionContext) -> bool {
    context
        .front
        .upgrade()
        .is_some_and(|front| matches!(front.current(), Front::Lightbox | Front::Compare))
}

/// Recount the sidebar's Library counts (History included) after a change
/// the photo change fan-out does not see.
pub(super) fn recount_library(
    sidebar: &std::cell::RefCell<Option<gtk4::ScrolledWindow>>,
    connection: &std::cell::RefCell<rusqlite::Connection>,
) {
    if let Some(sidebar) = sidebar.borrow().as_ref() {
        if let Ok(counts) = db::sidebar_counts(&connection.borrow()) {
            sidebar::update_library_counts(sidebar, counts);
        }
    }
}

/// Show `change` everywhere: the photo objects first, then what
/// [`photo_change::plan`] asks for.
pub(super) fn photo_changed(context: &PhotoActionContext, change: PhotoChange) {
    let kind = change.kind();
    let ids = change.ids();
    let wanted: HashSet<i64> = ids.iter().copied().collect();
    let lightbox_shown = lightbox_shown(context);
    let shown = context.info.current_photo();
    let fan_out = {
        let connection = context.connection.borrow();
        let metadata = db::filters::Filters::load(&connection);
        let album_rules = match context.filter.get() {
            sidebar::SidebarFilter::Album(id) => db::album_rules(&connection, id).ok().flatten(),
            _ => None,
        };
        photo_change::plan(
            kind,
            &ChangeView {
                lightbox_shown: photo_view_shown(context),
                shown_changed: shown
                    .as_ref()
                    .is_some_and(|photo| wanted.contains(&photo.id())),
                sidebar: context.filter.get(),
                sort: context.sort.get().field,
                search_active: !context.search.borrow().is_empty(),
                files_check: browse_scope(&connection, sidebar::SidebarFilter::All, "")
                    .files_check()
                    .is_some(),
                metadata: &metadata,
                album_rules: album_rules.as_ref(),
            },
        )
    };

    give_values(context, &change, &wanted, shown.as_ref(), lightbox_shown);
    if let Some(gallery) = context.gallery.borrow().upgrade() {
        let connection = context.connection.borrow();
        let reorder = gallery.folder_stream_event(StreamEvent::PhotosChanged {
            ids: &wanted,
            effect: fan_out.folder_stream,
            record: &|id| db::photo(&connection, id).ok().flatten(),
        });
        if !reorder.is_empty() {
            reorder_folder_stream(&connection, context.sort.get(), &gallery, reorder);
        }
    }

    match fan_out.shown {
        Shown::Keep => {}
        Shown::Refresh(surface) => {
            if let Some(shown) = &shown {
                context.info.photo_updated(shown);
                if let Some(properties) = context.properties.upgrade() {
                    properties.show_photo(surface, Some(shown));
                }
            }
        }
        Shown::Clear => {
            context.info.clear_photo();
            if let Some(properties) = context.properties.upgrade() {
                properties.show_photo(PropertiesSurface::Gallery, None);
                properties.show_photo(PropertiesSurface::Lightbox, None);
            }
        }
    }
    if let Some(change) = fan_out.album_counts {
        context.albums.changed(change);
    }
    if fan_out.library_counts {
        recount_library(&context.sidebar, &context.connection);
    }
    if fan_out.folder_counts {
        if let Some(sidebar) = context.sidebar.borrow().as_ref() {
            if let Ok(folders) = db::folder_rows(&context.connection.borrow()) {
                sidebar::update_folder_counts(sidebar, &folders);
            }
        }
    }

    let gallery = context.gallery.borrow().upgrade();
    let lightbox = context.lightbox.upgrade();
    match fan_out.membership {
        Membership::Keep => {}
        Membership::Remove => {
            if let Some(gallery) = &gallery {
                gallery.remove_photos(&ids);
            }
            if let Some(lightbox) = &lightbox {
                lightbox.remove_photos(&wanted);
            }
        }
        Membership::Rebuild => {
            if let Some(gallery) = &gallery {
                refresh_grid_after_change(
                    &context.connection,
                    context.filter.get(),
                    &context.search.borrow(),
                    context.sort.get(),
                    gallery,
                );
                if let Some(lightbox) = lightbox.as_ref().filter(|_| lightbox_shown) {
                    let mut gone = wanted.clone();
                    gallery.keep_missing(&mut gone);
                    lightbox.remove_photos(&gone);
                }
            }
        }
    }

    if let Some(lightbox) = &lightbox {
        if matches!(change, PhotoChange::Indexed(_)) {
            lightbox.photos_updated_soon();
        } else {
            lightbox.photos_updated();
        }
    }

    // Compare keeps its own photos: they stay when a rebuild drops them
    // from the gallery, and go only when they leave the library.
    if let Some(compare) = context.compare.upgrade() {
        match change {
            PhotoChange::Recipes { .. } | PhotoChange::Rotated(_) => compare.pixels_changed(&ids),
            PhotoChange::Trashed(_) | PhotoChange::Removed(_) => compare.photos_removed(&ids),
            PhotoChange::Marks { .. }
            | PhotoChange::Renamed(_)
            | PhotoChange::Tagged(_)
            | PhotoChange::Indexed(_) => compare.marks_changed(),
        }
    }

    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "UI TRACE photo_change kind={kind:?} ids={} lightbox_shown={lightbox_shown} fan_out={fan_out:?}",
            ids.len(),
        );
    }
}

/// The photo objects outside the gallery that can hold a changed photo: the
/// viewer's own (while it is shown), the shown photo and the one a menu
/// acted on.
fn other_objects(
    context: &PhotoActionContext,
    wanted: &HashSet<i64>,
    extra: &[Option<&PhotoObject>],
    lightbox_shown: bool,
) -> Vec<PhotoObject> {
    let mut objects = Vec::new();
    if lightbox_shown {
        if let Some(lightbox) = context.lightbox.upgrade() {
            objects.extend(lightbox.photos_with_ids(wanted));
        }
    }
    // Compare's photos, even when a rebuild has replaced the gallery's.
    if let Some(compare) = context.compare.upgrade() {
        for photo in compare.photo_objects() {
            if wanted.contains(&photo.id()) && !objects.contains(&photo) {
                objects.push(photo);
            }
        }
    }
    for photo in extra.iter().flatten() {
        if wanted.contains(&photo.id()) && !objects.iter().any(|object| object == *photo) {
            objects.push((*photo).clone());
        }
    }
    objects
}

/// Give the change's values to every photo object that shows them, and
/// redraw the gallery tiles and the viewer's frame they change.
fn give_values(
    context: &PhotoActionContext,
    change: &PhotoChange,
    wanted: &HashSet<i64>,
    shown: Option<&PhotoObject>,
    lightbox_shown: bool,
) {
    let gallery = context.gallery.borrow().upgrade();
    let lightbox = context.lightbox.upgrade();
    let viewer_shows_a_changed_photo = || {
        lightbox_shown
            && lightbox
                .as_ref()
                .and_then(|lightbox| lightbox.current_photo())
                .is_some_and(|photo| wanted.contains(&photo.id()))
    };
    match change {
        PhotoChange::Marks { plan, anchor } => {
            if let Some(gallery) = &gallery {
                match plan.change {
                    MarkChange::Favorite(favorite) => gallery.update_favorites(&plan.ids, favorite),
                    MarkChange::Rating(rating) => gallery.update_ratings(&plan.ids, rating),
                }
            }
            for photo in other_objects(context, wanted, &[Some(anchor), shown], lightbox_shown) {
                match plan.change {
                    MarkChange::Favorite(favorite) => photo.set_favorite(favorite),
                    MarkChange::Rating(rating) => photo.set_rating(rating),
                }
            }
        }
        PhotoChange::Recipes { updates, .. } => {
            if let Some(gallery) = &gallery {
                gallery.update_edit_recipes_batch(updates);
            }
            if let Some(lightbox) = &lightbox {
                lightbox.update_edit_recipes_batch(updates);
            }
            for photo in other_objects(context, wanted, &[shown], false) {
                if let Some((_, recipe)) = updates.iter().find(|(id, _)| *id == photo.id()) {
                    photo.set_edit_recipe(recipe.clone());
                }
            }
            if viewer_shows_a_changed_photo() {
                if let Some(lightbox) = &lightbox {
                    lightbox.refresh_current_after_edit();
                }
            }
        }
        PhotoChange::Rotated(photo) | PhotoChange::Renamed(photo) => {
            // The saved row has every new fact (rotation, path, file name,
            // thumbnail cache path).
            let Ok(Some(record)) = db::photo(&context.connection.borrow(), photo.id()) else {
                return;
            };
            if let Some(gallery) = &gallery {
                gallery.update_photo(&record);
            }
            for object in other_objects(context, wanted, &[Some(photo), shown], lightbox_shown) {
                object.set_from_photo(&record);
            }
            if matches!(change, PhotoChange::Rotated(_)) {
                if let Some(gallery) = &gallery {
                    gallery.refresh_rotated_photo(&record.path);
                }
                if viewer_shows_a_changed_photo() {
                    if let Some(lightbox) = &lightbox {
                        lightbox.refresh_current();
                    }
                }
            }
        }
        PhotoChange::Indexed(records) => {
            for record in records.iter() {
                if let Some(gallery) = &gallery {
                    gallery.update_photo(record);
                }
            }
            for object in other_objects(context, wanted, &[shown], lightbox_shown) {
                if let Some(record) = records.iter().find(|record| record.id == object.id()) {
                    object.set_from_photo(record);
                }
            }
        }
        PhotoChange::Trashed(_) => {
            // The viewer may be showing a trashed photo.
            if let Some(lightbox) = &lightbox {
                lightbox.close();
            }
        }
        PhotoChange::Tagged(_) | PhotoChange::Removed(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::{photo_changed, PhotoChange};
    use std::cell::{Cell, RefCell};
    use std::collections::HashSet;
    use std::rc::Rc;

    fn settle(until: impl Fn() -> bool) {
        let main = glib::MainContext::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !until() && std::time::Instant::now() < deadline {
            main.iteration(false);
        }
    }

    /// A scan re-reading photos while the viewer is in front gives the new
    /// facts to the viewer's own photos and rewrites the viewer's Properties.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_scan_update_reaches_the_viewer_and_its_properties() {
        gtk::init().unwrap();
        let connection = Rc::new(RefCell::new(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        connection.borrow().execute_batch(db::SCHEMA).unwrap();
        connection
            .borrow()
            .execute_batch(
                "INSERT INTO folders(id,path,name) VALUES (1,'/photos','photos');
                 INSERT INTO photos(id,path,folder_id) VALUES
                    (1,'/photos/a.jpg',1),(2,'/photos/b.jpg',1),(3,'/photos/c.jpg',1);",
            )
            .unwrap();
        let record = |id| db::photo(&connection.borrow(), id).unwrap().unwrap();
        let object = |id| crate::photo_object::PhotoObject::from_photo(&record(id));
        let (gallery_photo, shown, neighbour) = (object(1), object(2), object(3));

        let stack = gtk::Stack::new();
        stack.add_named(
            &gtk::Box::new(gtk::Orientation::Vertical, 0),
            Some("photos"),
        );
        stack.set_visible_child_name("photos");
        let lightbox = Rc::new(crate::lightbox::Lightbox::new());
        lightbox.open(vec![shown.clone(), neighbour.clone()], 0);
        lightbox.root.set_visible(true);
        let front = FrontSurface::new(
            &stack,
            &lightbox,
            Rc::new(Cell::new(false)),
            Rc::new(RefCell::new(None)),
        );
        assert_eq!(front.current(), Front::Lightbox);
        let info = Rc::new(InfoBar::new());
        info.photo_updated(&shown);
        let properties = PropertiesWidgets::new(info.clone());
        properties.show_photo(PropertiesSurface::Gallery, Some(&gallery_photo));
        let context = PhotoActionContext {
            info,
            lightbox: Rc::downgrade(&lightbox),
            front: Rc::downgrade(&front),
            properties: Rc::downgrade(&properties),
            ..PhotoActionContext::for_tests(&connection)
        };

        let (mut shown_record, mut neighbour_record) = (record(2), record(3));
        shown_record.width = Some(4000);
        neighbour_record.width = Some(3000);
        photo_changed(
            &context,
            PhotoChange::Indexed(&[shown_record, neighbour_record]),
        );

        assert_eq!((shown.width(), neighbour.width()), (4000, 3000));
        assert_eq!(
            properties
                .photo_for_test(PropertiesSurface::Lightbox)
                .map(|photo| photo.id()),
            Some(2),
            "the viewer panel shows the re-read photo"
        );
        assert_eq!(
            properties
                .photo_for_test(PropertiesSurface::Gallery)
                .map(|photo| photo.id()),
            Some(1),
            "the gallery panel keeps its own photo"
        );
        lightbox.close();
    }

    /// Scan batches find the viewer's photos also after its list changed,
    /// and a run of them updates its strips once.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn scan_batches_follow_the_viewers_list_and_update_its_strips_once() {
        gtk::init().unwrap();
        let photo = |id: i64| {
            glib::Object::builder::<crate::photo_object::PhotoObject>()
                .property("id", id)
                .build()
        };
        let lightbox = Rc::new(crate::lightbox::Lightbox::new());
        let found = |ids: &[i64]| -> Vec<i64> {
            let photos = lightbox.photos_with_ids(ids);
            photos.iter().map(|photo| photo.id()).collect()
        };
        lightbox.open(vec![photo(9), photo(4), photo(7), photo(4)], 0);
        assert_eq!(found(&[4, 5, 9]), [4, 4, 9]);
        lightbox.remove_photos(&HashSet::from([9]));
        assert_eq!(found(&[7, 9]), [7]);
        lightbox.replace_photos(vec![photo(7), photo(2)]);
        assert_eq!(found(&[2, 4, 7]), [2, 7]);
        lightbox.open(vec![photo(5)], 0);
        assert_eq!(found(&[5, 7]), [5]);
        // The shown photo and one before it go: the next one takes its place.
        lightbox.open((1..=5).map(photo).collect(), 3);
        lightbox.remove_photos(&HashSet::from([1, 4]));
        assert_eq!((lightbox.position(), found(&[1, 4, 5])), (2, vec![5]));
        assert_eq!(lightbox.current_photo().map(|photo| photo.id()), Some(5));

        let updates = Rc::new(Cell::new(0));
        let count = updates.clone();
        lightbox.set_photos_changed_handler(move || count.set(count.get() + 1));
        for _ in 0..20 {
            lightbox.photos_updated_soon();
        }
        assert_eq!(updates.get(), 0);
        settle(|| updates.get() > 0);
        assert_eq!(updates.get(), 1);
        lightbox.photos_updated_soon();
        settle(|| updates.get() > 1);
        assert_eq!(updates.get(), 2, "a later batch is not lost");
        lightbox.close();
    }

    /// #323: a photo rated among search results. The Folder stream kept for
    /// the return shows the rating, and is dropped when the rating can move
    /// photos in it.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn rating_a_search_result_keeps_the_hidden_folder_stream_up_to_date() {
        use super::super::photo_marks::{MarkChange, MarkPlan, Membership};
        gtk::init().unwrap();
        let connection = Rc::new(RefCell::new(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        connection.borrow().execute_batch(db::SCHEMA).unwrap();
        connection
            .borrow()
            .execute_batch(
                "INSERT INTO folders(id,path,name) VALUES (1,'/p','p');
                 INSERT INTO photos(id,path,folder_id) VALUES (1,'/p/a.jpg',1),(2,'/p/b.jpg',1);",
            )
            .unwrap();
        let record = |id| db::photo(&connection.borrow(), id).unwrap().unwrap();
        let gallery = Rc::new(grid::Gallery::new(
            &[],
            148,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        ));
        let context = PhotoActionContext {
            gallery: Rc::new(RefCell::new(Rc::downgrade(&gallery))),
            ..PhotoActionContext::for_tests(&connection)
        };
        gallery.set_grouping(grid::GroupMode::Folder, grid::GroupDate::Taken);
        gallery.replace(&[record(1), record(2)]);
        // A search shows its own objects.
        gallery.set_grouping(grid::GroupMode::None, grid::GroupDate::Taken);
        gallery.replace(&[record(2)]);

        let rate = |rating: i32, membership| {
            let sql = format!("UPDATE photos SET rating={rating} WHERE id=2");
            connection.borrow().execute(&sql, []).unwrap();
            let plan = MarkPlan {
                ids: vec![2],
                change: MarkChange::Rating(rating),
                membership,
            };
            let anchor = gallery.photo_objects().last().cloned().unwrap();
            photo_changed(
                &context,
                PhotoChange::Marks {
                    plan: &plan,
                    anchor: &anchor,
                },
            );
        };
        rate(4, Membership::Keep);
        assert!(gallery.folder_stream_kept());
        gallery.set_grouping(grid::GroupMode::Folder, grid::GroupDate::Taken);
        let ratings = |gallery: &grid::Gallery| -> Vec<i32> {
            let photos = gallery.photo_objects();
            photos.iter().map(|photo| photo.rating()).collect()
        };
        assert_eq!(ratings(&gallery), [0, 4]);

        gallery.set_grouping(grid::GroupMode::None, grid::GroupDate::Taken);
        rate(5, Membership::Rebuild);
        assert!(!gallery.folder_stream_kept());
    }

    /// Removing a tag the metadata filter narrows on takes the photo out of
    /// the gallery.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn untagging_under_a_tag_filter_drops_the_photo() {
        gtk::init().unwrap();
        let directory = std::env::current_dir().unwrap().join(format!(
            "target/pic-photo-change-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let connection = Rc::new(RefCell::new(
            db::open(&directory.join("library.db")).unwrap(),
        ));
        connection
            .borrow()
            .execute_batch("INSERT INTO photos (id, path) VALUES (1, '/t/a.jpg'), (2, '/t/b.jpg');")
            .unwrap();
        for id in [1, 2] {
            db::scrapbook_add_tag(&connection.borrow(), id, "Trip").unwrap();
        }
        let mut filters = db::filters::Filters::default();
        filters.toggle(db::filters::Field::Tags, "Trip".into(), true);
        filters.save(&connection.borrow()).unwrap();
        let photos = [1, 2]
            .map(|id| db::photo(&connection.borrow(), id).unwrap().unwrap())
            .to_vec();
        let gallery = Rc::new(grid::Gallery::new(
            &photos,
            148,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        ));
        let context = PhotoActionContext {
            gallery: Rc::new(RefCell::new(Rc::downgrade(&gallery))),
            ..PhotoActionContext::for_tests(&connection)
        };

        db::scrapbook_remove_tag(&connection.borrow(), 1, "Trip").unwrap();
        photo_changed(&context, PhotoChange::Tagged(&[1]));
        settle(|| !gallery.contains_photo(1) && gallery.contains_photo(2));

        assert!(
            !gallery.contains_photo(1),
            "the untagged photo left the view"
        );
        assert!(gallery.contains_photo(2));
        drop(context);
        settle(|| false);
        let _ = std::fs::remove_dir_all(directory);
    }
}
