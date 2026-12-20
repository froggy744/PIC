//! Replacing sidebar rows without losing the user's place: the one way rows
//! are rebuilt, so every refresh keeps the same things.

use super::folders::{folder_ancestor_ids, mark_scroll_location};
use super::keyboard::{focus_row, focused_navigation_row};
use super::*;

/// Run `rebuild`, which clears and fills sidebar rows, and put back what
/// that loses: the marked destination, keyboard focus, the scroll positions
/// and the scroll-location marker. Nothing is opened or navigated to.
pub(super) fn replace_rows(sidebar: &gtk::ScrolledWindow, rebuild: impl FnOnce()) {
    let focus = RowFocus::capture(sidebar);
    let list_scroll = |key| {
        stored_widget::<gtk::ListBox>(sidebar, key)
            .and_then(|list| list.ancestor(gtk::ScrolledWindow::static_type()))
            .and_downcast::<gtk::ScrolledWindow>()
            .filter(|scroll| scroll != sidebar)
    };
    let scrolls = [
        Some(sidebar.clone()),
        stored_widget::<gtk::ScrolledWindow>(sidebar, FOLDER_SCROLL_KEY),
        list_scroll(ALBUM_LIST_KEY),
        list_scroll(SHARE_LIST_KEY),
    ]
    .into_iter()
    .flatten()
    .map(|scroll| scroll.vadjustment())
    .map(|adjustment| (adjustment.value(), adjustment))
    .collect::<Vec<_>>();

    rebuild();

    if let Some(filter) = current_filter(sidebar) {
        sync_filter_selection(sidebar, filter);
    }
    if let Some(focus) = focus {
        focus.restore();
    }
    mark_scroll_location(sidebar);
    // Focusing a row scrolls to it, and the new rows have no height yet.
    glib::idle_add_local_once(move || {
        for (value, adjustment) in scrolls {
            let upper = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
            adjustment.set_value(value.clamp(adjustment.lower(), upper));
        }
    });
}

/// The destination whose row has keyboard focus. Rebuilding removes the
/// row, and GTK then drops the focus or moves it elsewhere.
struct RowFocus {
    list: gtk::ListBox,
    filter: SidebarFilter,
}

impl RowFocus {
    /// `None` when focus is not on a sidebar row, so a rebuild never takes it
    /// from the photos or a text field.
    fn capture(sidebar: &gtk::ScrolledWindow) -> Option<Self> {
        let row = focused_navigation_row(sidebar).filter(|row| row.is_ancestor(sidebar))?;
        Some(Self {
            list: row.parent().and_downcast::<gtk::ListBox>()?,
            filter: unsafe { row.data::<SidebarFilter>("picasa-filter") }
                .map(|filter| unsafe { *filter.as_ref() })?,
        })
    }

    /// Focus the destination's new row, or its nearest shown parent when a
    /// collapsed branch or the imported folders view hides it.
    fn restore(self) {
        let row = row_for_filter(&self.list, self.filter).or_else(|| {
            let SidebarFilter::Folder(id) = self.filter else {
                return None;
            };
            let folders = unsafe { self.list.data::<Vec<Folder>>("picasa-folder-cache") }
                .map(|folders| unsafe { folders.as_ref() }.clone())?;
            folder_ancestor_ids(&folders, id)
                .into_iter()
                .find_map(|parent| row_for_filter(&self.list, SidebarFilter::Folder(parent)))
        });
        if let Some(row) = row {
            focus_row(&self.list, &row);
        }
    }
}
