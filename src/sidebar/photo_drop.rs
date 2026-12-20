//! Photos dragged from the gallery onto the sidebar: onto an album to add
//! them, onto the ALBUMS heading for a new album with them.

use super::*;
use crate::grid::PhotoDrag;

/// Set on the rows of albums that take photos (not Smart Albums).
pub(super) const TAKES_PHOTOS_KEY: &str = "picasa-album-takes-photos";
const DROP_TARGET_CLASS: &str = "sidebar-photo-drop";
/// How near the list's edge a drag scrolls it, and by how much per frame.
const SCROLL_EDGE: f64 = 28.0;
const SCROLL_STEP: f64 = 6.0;

/// Carry out a drop: the album, or `None` for a new one, and the photo ids.
pub type PhotoDrop = Rc<dyn Fn(Option<i64>, Vec<i64>)>;

/// Install the drop targets. They sit on the list and the heading, not on
/// the album rows, so they outlive every row rebuild.
pub fn connect_photo_drop(sidebar: &gtk::ScrolledWindow, on_drop: PhotoDrop) {
    if let Some(list) = stored_widget::<gtk::ListBox>(sidebar, ALBUM_LIST_KEY) {
        install_on_list(&list, on_drop.clone());
    }
    if let Some(heading) = stored_widget::<gtk::Box>(sidebar, ALBUM_HEADING_KEY) {
        let target = photo_target();
        target.connect_enter({
            let heading = heading.downgrade();
            move |_, _, _| {
                if let Some(heading) = heading.upgrade() {
                    heading.add_css_class(DROP_TARGET_CLASS);
                }
                gtk::gdk::DragAction::COPY
            }
        });
        target.connect_leave({
            let heading = heading.downgrade();
            move |_| {
                if let Some(heading) = heading.upgrade() {
                    heading.remove_css_class(DROP_TARGET_CLASS);
                }
            }
        });
        let dropped_on = heading.downgrade();
        target.connect_drop(move |_, value, _, _| {
            // Some desktops send no leave after a drop.
            if let Some(heading) = dropped_on.upgrade() {
                heading.remove_css_class(DROP_TARGET_CLASS);
            }
            let Ok(PhotoDrag(ids)) = value.get::<PhotoDrag>() else {
                return false;
            };
            on_drop(None, ids);
            true
        });
        heading.add_controller(target);
    }
}

fn photo_target() -> gtk::DropTarget {
    gtk::DropTarget::new(PhotoDrag::static_type(), gtk::gdk::DragAction::COPY)
}

fn install_on_list(list: &gtk::ListBox, on_drop: PhotoDrop) {
    let target = photo_target();
    // The pointer's height in the list while photos are over it.
    let pointer: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
    target.connect_enter({
        let list = list.downgrade();
        let pointer = pointer.clone();
        move |target, _, y| {
            let Some(list) = list.upgrade() else {
                return gtk::gdk::DragAction::empty();
            };
            pointer.set(Some(y));
            scroll_while_dragging(&list, target, &pointer);
            offer(&list, y)
        }
    });
    target.connect_motion({
        let list = list.downgrade();
        let pointer = pointer.clone();
        move |_, _, y| {
            pointer.set(Some(y));
            list.upgrade()
                .map_or(gtk::gdk::DragAction::empty(), |list| offer(&list, y))
        }
    });
    target.connect_leave({
        let list = list.downgrade();
        let pointer = pointer.clone();
        move |_| {
            pointer.set(None);
            if let Some(list) = list.upgrade() {
                highlight(&list, None);
            }
        }
    });
    target.connect_drop({
        let list = list.downgrade();
        move |_, value, _, y| {
            pointer.set(None);
            let Some(list) = list.upgrade() else {
                return false;
            };
            highlight(&list, None);
            let album = album_row_at(&list, y).map(|(_, album)| album);
            let (Some(album), Ok(PhotoDrag(ids))) = (album, value.get::<PhotoDrag>()) else {
                return false;
            };
            on_drop(Some(album), ids);
            true
        }
    });
    list.add_controller(target);
}

/// The album that takes photos at a height of the list.
pub(super) fn album_row_at(list: &gtk::ListBox, y: f64) -> Option<(gtk::ListBoxRow, i64)> {
    let row = list.row_at_y(y as i32)?;
    unsafe { row.data::<bool>(TAKES_PHOTOS_KEY) }?;
    let filter = unsafe { row.data::<SidebarFilter>("picasa-filter") }
        .map(|filter| unsafe { *filter.as_ref() })?;
    match filter {
        SidebarFilter::Album(album) => Some((row, album)),
        _ => None,
    }
}

/// Mark the album under the pointer and say whether it takes the photos.
fn offer(list: &gtk::ListBox, y: f64) -> gtk::gdk::DragAction {
    let row = album_row_at(list, y).map(|(row, _)| row);
    highlight(list, row.as_ref());
    if row.is_some() {
        gtk::gdk::DragAction::COPY
    } else {
        gtk::gdk::DragAction::empty()
    }
}

fn highlight(list: &gtk::ListBox, target: Option<&gtk::ListBoxRow>) {
    let mut child = list.first_child();
    while let Some(row) = child {
        if target.is_some_and(|target| target.upcast_ref::<gtk::Widget>() == &row) {
            row.add_css_class(DROP_TARGET_CLASS);
        } else {
            row.remove_css_class(DROP_TARGET_CLASS);
        }
        child = row.next_sibling();
    }
}

/// Scroll a long album list while photos are held near its edge, so every
/// album can be reached. Runs until the drag leaves the list.
fn scroll_while_dragging(
    list: &gtk::ListBox,
    target: &gtk::DropTarget,
    pointer: &Rc<Cell<Option<f64>>>,
) {
    let Some(scroll) = list
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
    else {
        return;
    };
    let pointer = pointer.clone();
    let target = target.downgrade();
    list.add_tick_callback(move |list, _| {
        let Some(y) = pointer.get() else {
            return glib::ControlFlow::Break;
        };
        let adjustment = scroll.vadjustment();
        let in_view = y - adjustment.value();
        let step = if in_view < SCROLL_EDGE {
            -SCROLL_STEP
        } else if in_view > adjustment.page_size() - SCROLL_EDGE {
            SCROLL_STEP
        } else {
            return glib::ControlFlow::Continue;
        };
        let before = adjustment.value();
        let end = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
        adjustment.set_value((before + step).clamp(adjustment.lower(), end));
        let moved = adjustment.value() - before;
        if moved != 0.0 {
            // The list moved under a still pointer, so no motion asks again:
            // the drag must be told the new answer.
            pointer.set(Some(y + moved));
            let action = offer(list, y + moved);
            if let Some(drop) = target.upgrade().and_then(|target| target.current_drop()) {
                drop.status(action, action);
            }
        }
        glib::ControlFlow::Continue
    });
}
