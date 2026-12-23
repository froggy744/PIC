#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupMode {
    None,
    Day,
    Month,
    Year,
    /// Internal grouping used by Folder mode. This is not a user-selectable
    /// Library grouping preference; it divides the continuous Picasa-style
    /// Folder stream into real, non-sticky scrolling sections.
    Folder,
    /// Internal date grouping for the History stream. Buckets are
    /// Today / Yesterday / Earlier This Week / Earlier This Month / month-year
    /// from `edited_at`, not EXIF or import dates. Not a user preference.
    History,
    /// Find Similar Photos: versions, then look-alikes, as the photo list
    /// marked them (`PhotoObject::section`). Not a user preference.
    Similar,
}

impl GroupMode {
    /// Whether this grouping is drawn as in-flow sections: every group has
    /// its own heading and starts a new row, so a photo can never sit under
    /// another group's heading. Every grouping is (Day, Month, Year, Folder,
    /// History), in Grid and in the wall layouts; only `None` is one flat
    /// stream.
    pub(crate) fn in_flow_sections(self) -> bool {
        self != Self::None
    }
}

/// Whether Grid layout shows `mode`'s photos on the sectioned surface.
fn sectioned_grid_for(mode: GroupMode) -> bool {
    mode.in_flow_sections() && crate::grid::sectioned_folder_view_enabled()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupDate {
    Taken,
    Added,
}

#[derive(Debug, Clone)]
struct GroupRange {
    start: usize,
    end: usize,
    label: String,
    // Folder groups also carry their id so equal basenames do not merge.
    folder_id: i64,
}

impl Gallery {
    /// Whether the gallery shows Find Similar Photos' sections.
    pub fn shows_similar(&self) -> bool {
        self.group_mode.get() == GroupMode::Similar
    }

    pub fn set_grouping(&self, mode: GroupMode, date: GroupDate) {
        let old_mode = self.group_mode.replace(mode);
        let old_date = self.group_date.replace(date);
        let changed = old_mode != mode || old_date != date;
        if changed {
            self.stable_zoom_anchor.set(None);
            self.zoom_anchor_restore_generation
                .set(self.zoom_anchor_restore_generation.get().wrapping_add(1));
        }
        if changed || mode != GroupMode::None {
            self.rebuild_group_ranges();
        }

        if mode == GroupMode::Folder {
            // The sectioned renderer owns full-width in-stream headers. The
            // external sticky heading belongs only to the old GridView fallback.
            if crate::grid::sectioned_folder_view_enabled() {
                self.group_header.set_visible(false);
                self.group_title.set_text("");
                self.group_count.set_text("");
                self.sectioned_folder.refresh_model();
            } else if crate::grid::sectioned_folder_view_enabled() {
                self.update_group_header_for_scroll(self.last_scroll_y.get());
            } else {
                self.group_header.set_visible(false);
                self.group_title.set_text("");
                self.group_count.set_text("");
            }
            if old_mode != GroupMode::Folder && !self.restore_folder_cache() {
                // The current model may still contain All Photos/Favourites in
                // a global date order. Do not briefly render that as hundreds
                // of false folder sections while the correctly ordered Folder
                // stream is loading. The subsequent photo replacement builds
                // the Folder rows once; reapplying Folder grouping must not
                // build the same store a second time.
                self.folder_store.remove_all();
                if crate::grid::sectioned_folder_view_enabled() {
                    self.group_ranges.replace(Vec::new());
                    self.sectioned_folder.refresh_model();
                }
            }
        } else if self.sectioned_grid() {
            // History's date sections: in-flow headings on the sectioned
            // surface, like Folder's, without Folder's stream cache.
            self.group_header.set_visible(false);
            self.group_title.set_text("");
            self.group_count.set_text("");
            self.sectioned_folder.refresh_model();
        } else {
            let visible = mode != GroupMode::None
                && !self.section_headings_in_flow()
                && !self.group_ranges.borrow().is_empty();
            self.group_header.set_visible(visible);
            if visible {
                self.update_group_header_for_scroll(self.last_scroll_y.get());
            } else {
                self.group_title.set_text("");
                self.group_count.set_text("");
            }
        }

        if self.layout() == PhotoLayout::Honeycomb {
            self.group_header.set_visible(false);
            self.sectioned_folder.refresh_model();
        }
        if mode == GroupMode::Folder
            && crate::grid::sectioned_folder_view_enabled()
            && !crate::grid::sectioned_folder_view_enabled()
        {
            self.update_group_header_for_scroll(self.last_scroll_y.get());
        }

        if self.layout() == PhotoLayout::PhotoWall {
            self.sectioned_folder.refresh_model();
        }
        if let Some(handler) = self.folder_view_changed.borrow().as_ref() {
            handler(self.sectioned_groups(), false);
        }
    }

    pub fn set_folder_view_changed_handler(&self, handler: impl Fn(bool, bool) + 'static) {
        let handler: Rc<dyn Fn(bool, bool)> = Rc::new(handler);
        handler(self.sectioned_groups(), false);
        self.folder_view_changed.replace(Some(handler));
    }

    /// Whether the groups are in-flow sections in this session: always for
    /// Folder (the sectioned surface, or the old folder list), and for
    /// History while the sectioned surface is enabled. The folder-view
    /// handler receives this, so the window shows the sectioned scroller.
    pub(crate) fn sectioned_groups(&self) -> bool {
        let mode = self.group_mode.get();
        mode == GroupMode::Folder || sectioned_grid_for(mode)
    }

    /// Whether Grid layout shows its photos on the sectioned surface
    /// (`SectionedFolderView`) instead of the flat `GtkGridView`.
    pub(crate) fn sectioned_grid(&self) -> bool {
        sectioned_grid_for(self.group_mode.get())
    }

    /// Whether the current layout draws the groups as in-flow headings, so
    /// the sticky group heading stays hidden.
    fn section_headings_in_flow(&self) -> bool {
        match self.layout() {
            PhotoLayout::Grid => self.sectioned_groups(),
            _ => self.group_mode.get().in_flow_sections(),
        }
    }

    /// Present freshly rebuilt group ranges: Folder rows, the sectioned
    /// surface's sections, or the sticky heading at `scroll_y`.
    fn present_group_ranges(&self, scroll_y: f64) {
        if self.group_mode.get() == GroupMode::Folder {
            self.rebuild_folder_rows();
        } else if self.sectioned_grid() {
            self.sectioned_folder.refresh_model();
        } else {
            self.update_group_header_for_scroll(scroll_y);
        }
    }

    pub fn update_group_header_for_scroll(&self, scroll_y: f64) {
        if self.layout() == PhotoLayout::Honeycomb {
            self.group_header.set_visible(false);
            return;
        }
        self.last_scroll_y.set(scroll_y.max(0.0));
        let mode = self.group_mode.get();
        if self.section_headings_in_flow() {
            return;
        }
        if mode == GroupMode::None {
            return;
        }

        self.update_group_header_for_index(self.index_for_scroll_position(scroll_y));
    }

    /// Return the photo represented by the leading visible content. Folder
    /// mode reads the virtualized ListView row at the viewport edge; other
    /// modes keep the existing GridView geometry.
    pub fn photo_for_scroll_position(&self, scroll_y: f64) -> Option<PhotoObject> {
        if self.using_virtual_photo_surface() {
            return self.sectioned_folder.photo_for_scroll_position(scroll_y);
        }
        if self.group_mode.get() == GroupMode::Folder
            && !crate::grid::sectioned_folder_view_enabled()
        {
            return self.photo_for_visible_folder_row();
        }
        self.current_photos
            .borrow()
            .get(self.index_for_scroll_position(scroll_y))
            .cloned()
    }

    /// Month and year for the photo nearest a GridView scroll position. This
    /// intentionally bypasses grouping, so a scrub indicator can be useful
    /// even when the regular sticky date heading is disabled.
    pub fn month_label_for_scroll_position(&self, scroll_y: f64, date: GroupDate) -> String {
        // Grouped Grid scrolls the sectioned surface, not the GridView.
        self.photo_for_scroll_position(scroll_y)
            .map(|photo| group_label(&photo, GroupMode::Month, date))
            .unwrap_or_else(|| "Unknown Date".to_string())
    }

    fn index_for_scroll_position(&self, scroll_y: f64) -> usize {
        if self.layout() == PhotoLayout::PhotoWall {
            return self
                .sectioned_folder
                .wall_index_for_y(scroll_y)
                .unwrap_or(0);
        }
        // Grid item padding is 6px on each edge in window.rs. The top grid
        // margin is 20px. Keep this calculation shared with the sticky heading.
        const ITEM_PADDING: f64 = 6.0;
        const GRID_TOP_MARGIN: f64 = 20.0;
        // The tile block already contains the filename caption row, so this
        // stays in step with the real GridView row pitch.
        let row_pitch = gallery_tile_block_height(
            self.tile_height.get(),
            self.show_file_names.get(),
            photos_caption_lines(&self.current_photos),
        )
            as f64
            + ITEM_PADDING * 2.0;
        let row = ((scroll_y - GRID_TOP_MARGIN).max(0.0) / row_pitch).floor() as usize;
        row.saturating_mul(self.current_columns.get().max(1) as usize)
    }

    fn rebuild_group_ranges(&self) {
        let mode = self.group_mode.get();
        let date = self.group_date.get();
        let photos = self.current_photos.borrow();

        let mut ranges = Vec::<GroupRange>::new();
        if mode != GroupMode::None {
            for (index, photo) in photos.iter().enumerate() {
                let label = group_label(photo, mode, date);
                let folder_id = if mode == GroupMode::Folder {
                    photo.folder_id()
                } else {
                    0
                };
                match ranges.last_mut() {
                    Some(last) if last.label == label && last.folder_id == folder_id => {
                        last.end = index + 1
                    }
                    _ => ranges.push(GroupRange {
                        start: index,
                        end: index + 1,
                        label,
                        folder_id,
                    }),
                }
            }
        }
        self.group_ranges.replace(ranges);
        if mode == GroupMode::Folder {
            if crate::grid::sectioned_folder_view_enabled() {
                self.sectioned_folder.refresh_model();
            } else if crate::grid::sectioned_folder_view_enabled() {
                self.update_group_header_for_scroll(self.last_scroll_y.get());
            }
        }
    }

    fn rebuild_folder_rows(&self) {
        if crate::grid::sectioned_folder_view_enabled() {
            // Flat-model Folder renderers (the sectioned surface and the old
            // GridView experiment) never rebuild row membership on zoom.
            if crate::grid::sectioned_folder_view_enabled() {
                self.sectioned_folder.refresh_model();
            }
            self.save_folder_cache();
            return;
        }
        rebuild_folder_rows_for(
            &self.current_photos,
            &self.group_ranges,
            &self.current_columns,
            &self.folder_order,
            &self.folder_catalog,
            &self.folder_store,
        );
        self.save_folder_cache();
    }

    /// Remember the current Folder stream so re-entering Folder mode can reuse
    /// the already built PhotoObjects and virtual rows.
    fn save_folder_cache(&self) {
        if self.group_mode.get() != GroupMode::Folder {
            return;
        }
        save_folder_cache_for(
            &self.folder_cache,
            &self.current_photos,
            &self.group_ranges,
            &self.current_columns,
            &self.folder_order,
        );
    }

    /// Discard membership from a previous query before refreshing the grid.
    pub fn invalidate_folder_cache(&self) {
        self.folder_cache.replace(None);
    }

    /// Restore a previously built Folder stream when re-entering Folder mode.
    ///
    /// Returns true when the cached rows can be reused as-is (tile geometry and
    /// section order unchanged), in which case `folder_store` must not be
    /// cleared. The Folder rows reference the restored PhotoObjects by index and
    /// `selection` reads them through `store`, so both must be replaced.
    pub fn can_restore_folder_cache(&self) -> bool {
        let Some(cache) = self.folder_cache.borrow().as_ref().cloned() else {
            if std::env::var_os("PICASA_TRACE").is_some() { eprintln!("PIC_NAV folder_cache_restore result=reject reason=no_cached_rows"); }
            return false;
        };
        if cache.columns != self.current_columns.get()
            && !crate::grid::sectioned_folder_view_enabled()
        {
            if std::env::var_os("PICASA_TRACE").is_some() { eprintln!("PIC_NAV folder_cache_restore result=reject reason=current_columns_mismatch cached={} current={}", cache.columns, self.current_columns.get()); }
            return false;
        }
        if cache.order != *self.folder_order.borrow() {
            if std::env::var_os("PICASA_TRACE").is_some() { eprintln!("PIC_NAV folder_cache_restore result=reject reason=folder_order_mismatch"); }
            return false;
        }
        if std::env::var_os("PICASA_TRACE").is_some() { eprintln!("PIC_NAV folder_cache_restore result=hit"); }
        true
    }

    fn restore_folder_cache(&self) -> bool {
        let Some(cache) = self.folder_cache.borrow().clone() else {
            return false;
        };
        if (cache.columns != self.current_columns.get()
            && !crate::grid::sectioned_folder_view_enabled())
            || cache.order != *self.folder_order.borrow()
        {
            return false;
        }
        self.current_photos.replace(cache.photos.clone());
        self.group_ranges.replace(cache.ranges.clone());
        self.store.splice(0, self.store.n_items(), &cache.photos);
        if crate::grid::sectioned_folder_view_enabled() {
            self.sectioned_folder.refresh_model();
        }

        true
    }

    /// Supply the folder hierarchy/order used by the sidebar. The catalog is
    /// ordering metadata only: folders without direct photos must not become
    /// empty gallery sections.
    pub fn set_folder_catalog(&self, folders: &[Folder], folder_order: &[i64]) {
        if std::env::var_os("PICASA_TRACE").is_some() && *self.folder_order.borrow() != folder_order { eprintln!("PIC_NAV folder_order_changed old_count={} new_count={}", self.folder_order.borrow().len(), folder_order.len()); }
        let catalog = folders
            .iter()
            .map(|folder| FolderCatalogEntry {
                folder_id: folder.id,
                parent_id: folder.parent_id,
                photo_count: usize::try_from(folder.photo_count.max(0)).unwrap_or(0),
            })
            .collect::<Vec<_>>();
        let catalog_changed = self.folder_catalog.borrow().as_slice() != catalog.as_slice();
        let order_changed = self.folder_order.borrow().as_slice() != folder_order;
        if !catalog_changed && !order_changed {
            return;
        }

        self.folder_catalog.replace(catalog);
        self.folder_order.replace(folder_order.to_vec());
        // Cached rows encode the previous catalog/order. Force the next Folder
        // entry to use the new anchors instead of reusing stale rows.
        self.folder_cache.replace(None);
        if self.group_mode.get() == GroupMode::Folder {
            self.rebuild_folder_rows();
        }
    }

    fn photo_for_visible_folder_row(&self) -> Option<PhotoObject> {
        // A hit-test at the viewport centre can land between columns (especially
        // with an even column count). Falling back to the folder's first photo
        // then jumps thousands of rows. Use actual visible tile bounds instead.
        let mut tiles = Vec::new();
        collect_tiles(self.folder_root.upcast_ref(), &mut tiles);
        let height = self.folder_root.height() as f32;
        let preferred = self.folder_anchor_photo.get();
        tiles
            .into_iter()
            .filter_map(|tile| {
                if !tile.is_mapped() || !tile.is_visible() {
                    return None;
                }
                let photo = tile.imp().photo.borrow().clone()?;
                let bounds = tile.compute_bounds(&self.folder_root)?;
                if bounds.y() + bounds.height() <= 0.0 || bounds.y() >= height {
                    return None;
                }
                Some((bounds.y(), bounds.x(), photo))
            })
            // Keep the same logical photo while it remains in the leading row.
            // Choosing the leftmost slot anew on every 6↔7-column transition
            // rounds backwards each time and gradually scrolls up the folder.
            .min_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then_with(|| (Some(b.2.id()) == preferred).cmp(&(Some(a.2.id()) == preferred)))
                    .then_with(|| a.1.total_cmp(&b.1))
            })
            .map(|(_, _, photo)| photo)
    }

    fn update_group_header_for_index(&self, index: usize) {
        let ranges = self.group_ranges.borrow();
        let Some(range) = ranges
            .iter()
            .find(|range| index >= range.start && index < range.end)
            .or_else(|| ranges.last())
        else {
            self.group_header.set_visible(false);
            return;
        };

        self.group_header.set_visible(true);
        self.group_title.set_text(&range.label);
        let count = range.end.saturating_sub(range.start);
        self.group_count.set_text(&format!(
            "•  {} {}",
            format_count(count),
            if count == 1 { "photo" } else { "photos" }
        ));
    }
}
fn append_group_ranges_for(
    current_photos: &Rc<RefCell<Vec<PhotoObject>>>,
    group_mode: &Rc<Cell<GroupMode>>,
    group_date: &Rc<Cell<GroupDate>>,
    group_ranges: &Rc<RefCell<Vec<GroupRange>>>,
    start: usize,
) {
    let mode = group_mode.get();
    let date = group_date.get();
    if mode == GroupMode::None { return; }
    let photos = current_photos.borrow();
    let mut ranges = group_ranges.borrow_mut();
    for (index, photo) in photos.iter().enumerate().skip(start) {
        let label = group_label(photo, mode, date);
        let folder_id = if mode == GroupMode::Folder { photo.folder_id() } else { 0 };
        match ranges.last_mut() {
            Some(last) if last.label == label && last.folder_id == folder_id => last.end = index + 1,
            _ => ranges.push(GroupRange { start: index, end: index + 1, label, folder_id }),
        }
    }
}

fn rebuild_group_ranges_for(
    current_photos: &Rc<RefCell<Vec<PhotoObject>>>,
    group_mode: &Rc<Cell<GroupMode>>,
    group_date: &Rc<Cell<GroupDate>>,
    group_ranges: &Rc<RefCell<Vec<GroupRange>>>,
) {
    group_ranges.borrow_mut().clear();
    append_group_ranges_for(current_photos, group_mode, group_date, group_ranges, 0);
}

fn update_group_header_for_index_for(
    group_mode: &Rc<Cell<GroupMode>>,
    group_ranges: &Rc<RefCell<Vec<GroupRange>>>,
    group_header: &gtk::Box,
    group_title: &gtk::Label,
    group_count: &gtk::Label,
    index: usize,
) {
    if group_mode.get() == GroupMode::None {
        group_header.set_visible(false);
        group_title.set_text("");
        group_count.set_text("");
        return;
    }

    let ranges = group_ranges.borrow();
    let Some(range) = ranges
        .iter()
        .find(|range| index >= range.start && index < range.end)
        .or_else(|| ranges.last())
    else {
        group_header.set_visible(false);
        return;
    };

    group_header.set_visible(true);
    group_title.set_text(&range.label);
    let count = range.end.saturating_sub(range.start);
    group_count.set_text(&format!(
        "•  {} {}",
        format_count(count),
        if count == 1 { "photo" } else { "photos" }
    ));
}

fn group_label(photo: &PhotoObject, mode: GroupMode, date: GroupDate) -> String {
    if mode == GroupMode::History {
        return history_group_label(photo.edited_at());
    }
    if mode == GroupMode::Similar {
        return photo.section().unwrap_or_default().to_owned();
    }
    if mode == GroupMode::Folder {
        let folder_path = photo.folder_path().unwrap_or_default();
        if folder_path.is_empty() {
            return "Unknown Folder".to_string();
        }
        return crate::db::folder_name(&folder_path);
    }

    let value = match date {
        GroupDate::Taken => photo.taken_at().and_then(|value| parse_photo_date(&value)),
        GroupDate::Added => {
            let mtime = photo.mtime();
            (mtime > 0)
                .then(|| Local.timestamp_opt(mtime, 0).single())
                .flatten()
        }
    };

    let Some(value) = value else {
        return "Unknown Date".to_string();
    };

    match mode {
        GroupMode::None => String::new(),
        GroupMode::Folder => unreachable!("folder grouping returns before date grouping"),
        GroupMode::History => unreachable!("history grouping returns before date grouping"),
        GroupMode::Similar => unreachable!("similar grouping returns before date grouping"),
        GroupMode::Year => value.format("%Y").to_string(),
        GroupMode::Month => value.format("%b %Y").to_string(),
        GroupMode::Day => {
            let date = value.date_naive();
            let today = Local::now().date_naive();
            if date == today {
                "Today".to_string()
            } else if date == today.pred_opt().unwrap_or(today) {
                "Yesterday".to_string()
            } else {
                // Match the bottom bar's dd Mmm yyyy date style so headers
                // and the infobar agree across All Photos/Favourites views.
                value.format("%d %b %Y").to_string()
            }
        }
    }
}

/// Sticky History heading buckets from the last edit time, newest bucket
/// first. "Earlier This Week" is a rolling 7-day window (excluding today and
/// yesterday); "Earlier This Month" is the rest of the current calendar month.
pub(crate) fn history_group_label(edited_at: i64) -> String {
    if edited_at <= 0 {
        return "Unknown Date".to_string();
    }
    let Some(value) = chrono::DateTime::from_timestamp_millis(edited_at) else {
        return "Unknown Date".to_string();
    };
    let value = value.with_timezone(&Local);
    let date = value.date_naive();
    let today = Local::now().date_naive();
    if date == today {
        return "Today".to_string();
    }
    if date == today.pred_opt().unwrap_or(today) {
        return "Yesterday".to_string();
    }
    let age_days = (today - date).num_days();
    if age_days <= 7 {
        return "Earlier This Week".to_string();
    }
    if value.format("%Y-%m").to_string() == today.format("%Y-%m").to_string() {
        return "Earlier This Month".to_string();
    }
    value.format("%b %Y").to_string()
}

pub(crate) fn parse_photo_date(value: &str) -> Option<chrono::DateTime<Local>> {
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(value) {
        return Some(parsed.with_timezone(&Local));
    }
    if let Ok(parsed) = chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S") {
        return Local.from_local_datetime(&parsed).single();
    }
    if let Ok(parsed) = chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H-%M-%S") {
        return Local.from_local_datetime(&parsed).single();
    }
    None
}

fn format_count(value: usize) -> String {
    let digits = value.to_string();
    let mut result = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            result.push(',');
        }
        result.push(character);
    }
    result
}
