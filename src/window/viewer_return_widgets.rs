//! GTK adapter of the viewer return (candidate 86): the lightbox's close
//! hooks (prepare, ready, visibility) run through [`ViewerReturn`] and its
//! plans are applied to the gallery here, with the 25 ms delayed restore.
//! Diagnostic lines are printed here with their exact text.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk4 as gtk;

use super::navigation_filter::NavigationFilter;
use super::properties_presentation::PropertiesSurface;
use super::properties_widgets::PropertiesWidgets;
use super::viewer_return::{
    focus_gallery_after_restore, ClosePlan, HiddenPlan, RestoreFacts, ViewedPhoto, ViewerReturn,
};
use crate::{grid, lightbox::Lightbox};

/// Everything the viewer return touches. `build()` fills it and calls
/// [`install`].
pub(super) struct ViewerReturnParts {
    pub(super) state: Rc<RefCell<ViewerReturn>>,
    pub(super) lightbox: Rc<Lightbox>,
    pub(super) gallery: Rc<grid::Gallery>,
    pub(super) properties: Rc<PropertiesWidgets>,
    pub(super) one_to_one: gtk::ToggleButton,
    pub(super) search_entry: Rc<RefCell<Option<gtk::SearchEntry>>>,
    pub(super) search_text: Rc<RefCell<String>>,
    pub(super) filter: Rc<NavigationFilter>,
    /// Opens a folder on a photo (Open in Folder's navigation).
    pub(super) navigate_to_folder: Rc<dyn Fn(i64, i64)>,
    /// Clears a search the viewer took over; reports it to the state.
    pub(super) clear_search_for_viewer: Rc<dyn Fn()>,
    /// Only for the `PIC_LIGHTBOX_LAYOUT` trace.
    pub(super) gallery_overlay: gtk::Overlay,
    pub(super) properties_panel: gtk::Box,
}

fn trace() -> bool {
    std::env::var_os("PICASA_TRACE").is_some()
}

pub(super) fn install(parts: ViewerReturnParts) {
    let ViewerReturnParts {
        state,
        lightbox,
        gallery,
        properties,
        one_to_one,
        search_entry,
        search_text,
        filter,
        navigate_to_folder,
        clear_search_for_viewer,
        gallery_overlay,
        properties_panel,
    } = parts;

    // Prepare the correct grid selection behind an animated close. This lets
    // GTK allocate and paint the destination while the lightbox still covers it.
    // Programmatic closes and pending search refreshes keep the old safe path.
    {
        let state = state.clone();
        let gallery = gallery.clone();
        let lightbox_for_prepare = Rc::downgrade(&lightbox);
        lightbox.set_close_prepare_handler(move || {
            // A search typed over the viewer and left half way must not
            // survive the return to the grid (issue #268). Clear it as picking
            // a suggested photo does; that also returns to the viewed photo's
            // folder below instead of showing the partial results.
            clear_search_for_viewer();
            let photo = lightbox_for_prepare
                .upgrade()
                .and_then(|lightbox| lightbox.current_photo());
            if let Some(photo) = photo.as_ref() {
                if trace() {
                    eprintln!(
                        "PIC_LIGHTBOX_LAYOUT stage=prepare photo={} gallery_width={} inspector_width={} inspector_visible={} scroll_y={:.1}",
                        photo.id(),
                        gallery_overlay.width(),
                        properties_panel.width(),
                        properties_panel.is_visible(),
                        gallery.scroll_position()
                    );
                }
            }
            let viewed = photo.as_ref().map(|photo| ViewedPhoto {
                id: photo.id(),
                folder_id: photo.folder_id(),
            });
            let plan = state.borrow_mut().prepare_close(viewed);
            match plan {
                ClosePlan::Nothing => {}
                ClosePlan::NavigateToFolder {
                    folder_id,
                    photo_id,
                } => {
                    if trace() {
                        eprintln!(
                            "PIC_NAV search_close_prepare folder={} photo={}",
                            folder_id, photo_id
                        );
                    }
                    // The navigation reports back to the state; no borrow
                    // may be held across it.
                    navigate_to_folder(folder_id, photo_id);
                    state.borrow_mut().folder_navigation_started();
                }
                ClosePlan::RestoreActivated { photo_id } => {
                    let restored = gallery.restore_activated_photo(photo_id);
                    if trace() {
                        eprintln!(
                            "PIC_LIGHTBOX_LAYOUT stage=restore_requested photo={} found={} scroll_y={:.1}",
                            photo_id,
                            restored,
                            gallery.scroll_position()
                        );
                    }
                    state.borrow_mut().restore_requested(restored);
                }
            }
        });
    }
    {
        let state = state.clone();
        lightbox.set_close_ready_handler(move || state.borrow().close_ready());
    }

    // Search results return to the current photo's folder on close. Other
    // viewer closes restore the shared gallery selection and viewport.
    let lightbox_for_close = lightbox.clone();
    lightbox.root.connect_visible_notify(move |root| {
        if root.is_visible() {
            state.borrow_mut().viewer_shown();
            // A previous Lightbox return may still be easing the Folder view.
            // Once the viewer opens, freeze the hidden gallery exactly where it
            // is so no stale scroll callback can keep moving it underneath us.
            gallery.cancel_sectioned_folder_scroll_animation();
            return;
        }

        one_to_one.set_active(false);
        // Selection may have been restored while the lightbox still covered
        // the grid. Keep an already-open gallery inspector on the returned
        // photo rather than leaving the metadata from the pre-view selection.
        let selected_photo = lightbox_for_close.current_photo();
        if let Some(photo) = selected_photo.as_ref() {
            properties.show_photo(PropertiesSurface::Gallery, Some(photo));
        }
        let plan = state.borrow_mut().viewer_hidden();
        let HiddenPlan::RestoreLater(ticket) = plan else {
            // Selection, viewport and tile focus were already staged during
            // the fade; repeating the restore would create a second movement.
            return;
        };

        let state = state.clone();
        let gallery = gallery.clone();
        let search_entry = search_entry.clone();
        let filter = filter.clone();
        let filter_at_close = filter.get();
        let search_text = search_text.clone();
        let query_at_close = search_text.borrow().clone();
        let root = root.downgrade();
        glib::timeout_add_local(Duration::from_millis(25), move || {
            let facts = RestoreFacts {
                viewer_visible: root.upgrade().is_none_or(|root| root.is_visible()),
                filter_changed: filter.get() != filter_at_close,
                query_changed: *search_text.borrow() != query_at_close,
                // Keep focus in the entry if the viewer was closed while searching.
                search_focused: search_entry
                    .borrow()
                    .as_ref()
                    .is_some_and(|entry| entry.has_focus()),
            };
            if !state.borrow().restore_still_due(ticket, facts) {
                return glib::ControlFlow::Break;
            }
            let restoration_scheduled = selected_photo
                .as_ref()
                .is_some_and(|photo| gallery.restore_activated_photo(photo.id()));
            if focus_gallery_after_restore(
                restoration_scheduled,
                gallery.using_virtual_photo_surface(),
            ) {
                gallery.grab_focus();
            }
            glib::ControlFlow::Break
        });
    });
}
