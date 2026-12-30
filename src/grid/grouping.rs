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

// Grid item padding is 6px on each edge in window.rs. The top grid margin is
// 20px. Shared with the sticky heading.
const GRID_ITEM_PADDING: f64 = 6.0;
const GRID_TOP_MARGIN: f64 = 20.0;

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
            // The sectioned surface owns the full-width in-stream headings.
            self.group_header.set_visible(false);
            self.group_title.set_text("");
            self.group_count.set_text("");
            self.sectioned_folder.refresh_model();
            if old_mode != GroupMode::Folder && !self.show_kept_folder_stream() {
                // The current model may still contain All Photos/Favourites in
                // a global date order. Do not briefly render that as hundreds
                // of false folder sections while the correctly ordered Folder
                // stream is loading. The subsequent photo replacement builds
                // the Folder sections once.
                self.group_ranges.replace(Vec::new());
                self.sectioned_folder.refresh_model();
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
        if self.layout() == PhotoLayout::PhotoWall {
            self.sectioned_folder.refresh_model();
        }
        if let Some(handler) = self.folder_view_changed.borrow().as_ref() {
            handler(self.sectioned_grid(), false);
        }
    }

    pub fn set_folder_view_changed_handler(&self, handler: impl Fn(bool, bool) + 'static) {
        let handler: Rc<dyn Fn(bool, bool)> = Rc::new(handler);
        handler(self.sectioned_grid(), false);
        self.folder_view_changed.replace(Some(handler));
    }

    /// Whether Grid layout shows its photos on the sectioned surface
    /// (`SectionedFolderView`), as every grouping does, instead of the flat
    /// `GtkGridView`. The folder-view handler receives this, so the window
    /// shows the sectioned scroller.
    pub(crate) fn sectioned_grid(&self) -> bool {
        self.group_mode.get().in_flow_sections()
    }

    /// Whether the current layout draws the groups as in-flow headings, so
    /// the sticky group heading stays hidden.
    fn section_headings_in_flow(&self) -> bool {
        self.group_mode.get().in_flow_sections()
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

    /// The photo at the leading edge of the viewport for `scroll_y`.
    pub fn photo_for_scroll_position(&self, scroll_y: f64) -> Option<PhotoObject> {
        if self.using_virtual_photo_surface() {
            return self.sectioned_folder.photo_for_scroll_position(scroll_y);
        }
        self.current_photos
            .borrow()
            .get(self.index_for_scroll_position(scroll_y))
            .cloned()
    }

    /// The first photo of the page a scrollbar drag stopped at. A little below
    /// the edge, as rounding may leave a pixel of the row before.
    pub(crate) fn first_photo_of_page(&self, scroll_y: f64) -> Option<PhotoObject> {
        self.photo_for_scroll_position(scroll_y + GRID_ITEM_PADDING * 2.0)
    }

    fn index_for_scroll_position(&self, scroll_y: f64) -> usize {
        if self.using_virtual_photo_surface() {
            return self
                .sectioned_folder
                .with_layout(|layout| layout.photo_at(scroll_y))
                .unwrap_or(0);
        }
        let row = ((scroll_y - GRID_TOP_MARGIN).max(0.0) / self.grid_row_pitch()).floor() as usize;
        row.saturating_mul(self.current_columns.get().max(1) as usize)
    }

    fn grid_row_pitch(&self) -> f64 {
        // The tile block already contains the filename caption row, so this
        // stays in step with the real GridView row pitch.
        f64::from(gallery_tile_block_height(
            self.tile_height.get(),
            self.show_file_names.get(),
            photos_caption_lines(&self.current_photos),
        )) + GRID_ITEM_PADDING * 2.0
    }

    /// The scroll positions that put a line of photos in view at the top, in
    /// order. By the photos furthest left: every second line of Honeycomb is
    /// set in, and in Masonry each column has its own lines.
    fn lines_in_view(&self, scroll_y: f64, page: f64) -> Vec<f64> {
        if !self.using_virtual_photo_surface() {
            let pitch = self.grid_row_pitch();
            let first = ((scroll_y - GRID_TOP_MARGIN) / pitch).floor().max(0.0);
            return (0..)
                .map(|row| GRID_TOP_MARGIN + (first + f64::from(row)) * pitch)
                .take_while(|line| *line < scroll_y + page)
                .collect();
        }
        self.sectioned_folder.with_layout(|layout| {
            let places: Vec<_> = layout
                .visible(scroll_y, scroll_y + page)
                .into_iter()
                .filter_map(|photo| layout.place(photo.index))
                .collect();
            let left = places.iter().map(|place| place.column).min();
            let mut lines: Vec<f64> = places
                .iter()
                .filter(|place| Some(place.column) == left)
                .map(|place| (place.y - GRID_ITEM_PADDING).max(0.0))
                .collect();
            lines.sort_by(f64::total_cmp);
            lines
        })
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
            self.sectioned_folder.refresh_model();
        }
    }

    fn rebuild_folder_rows(&self) {
        self.sectioned_folder.refresh_model();
        self.keep_folder_stream();
    }

    /// Remember the current Folder stream so re-entering Folder mode can reuse
    /// the already built PhotoObjects.
    fn keep_folder_stream(&self) {
        if self.group_mode.get() == GroupMode::Folder {
            self.kept_folder_stream.keep(folder_stream_shown(
                &self.current_photos,
                &self.group_ranges,
                &self.sectioned_folder,
            ));
        }
    }

    pub(crate) fn folder_stream_epoch(&self) -> u64 {
        self.kept_folder_stream.epoch()
    }

    /// Build the Folder stream before its first visit from `source`, photo
    /// objects already loaded for another list, so it costs next to no memory.
    /// `order` is every photo of the stream. Runs in idle batches; dropped
    /// when `epoch` is over (the library changed or a stream was kept) or when
    /// `source` lacks a photo.
    pub(crate) fn prepare_folder_stream(
        &self,
        source: Vec<PhotoObject>,
        order: Vec<i64>,
        pair_folders: HashSet<i64>,
        epoch: u64,
    ) {
        const BATCH: usize = 4_000;
        let kept = self.kept_folder_stream.clone();
        let mode = Rc::new(Cell::new(GroupMode::Folder));
        let date = self.group_date.clone();
        let photos = Rc::new(RefCell::new(Vec::with_capacity(order.len())));
        let ranges = Rc::new(RefCell::new(Vec::new()));
        let mut by_id = HashMap::with_capacity(source.len());
        let mut indexed = 0;
        let mut pair_folders = Some(pair_folders);
        let started = Instant::now();
        glib::idle_add_local(move || {
            if kept.epoch() != epoch {
                return glib::ControlFlow::Break;
            }
            if indexed < source.len() {
                let end = (indexed + BATCH).min(source.len());
                by_id.extend(source[indexed..end].iter().map(|photo| (photo.id_direct(), photo.clone())));
                indexed = end;
                return glib::ControlFlow::Continue;
            }
            let start = photos.borrow().len();
            let end = (start + BATCH).min(order.len());
            for id in &order[start..end] {
                let Some(photo) = by_id.remove(id) else {
                    return glib::ControlFlow::Break;
                };
                photos.borrow_mut().push(photo);
            }
            append_group_ranges_for(&photos, &mode, &date, &ranges, start);
            if end < order.len() {
                return glib::ControlFlow::Continue;
            }
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!("PIC_NAV folder_stream_prepared photos={end} elapsed_ms={}", started.elapsed().as_millis());
            }
            kept.keep(Kept {
                photos: photos.take(),
                ranges: ranges.take(),
                pair_folders: pair_folders.take().unwrap_or_default(),
            });
            glib::ControlFlow::Break
        });
    }

    /// Tell the kept Folder stream what happened; it decides whether it can
    /// still be shown again ([`folder_stream`]).
    /// Returns the photos to put in order again (`prepare_folder_stream`).
    pub(crate) fn folder_stream_event(&self, event: StreamEvent) -> Vec<PhotoObject> {
        self.kept_folder_stream
            .after(&event, self.group_mode.get() == GroupMode::Folder)
    }

    /// Whether re-entering Folder mode shows the kept stream, with no rebuild.
    pub fn folder_stream_kept(&self) -> bool {
        let kept = self.kept_folder_stream.is_kept();
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_NAV folder_stream_kept={kept}");
        }
        kept
    }

    /// Show the kept Folder stream again. `selection` reads the photos
    /// through `store`, so both are replaced together.
    fn show_kept_folder_stream(&self) -> bool {
        let Some(Kept { photos, ranges, pair_folders }) = self.kept_folder_stream.stream() else {
            return false;
        };
        self.sectioned_folder.raw_jpeg_pair_folders.replace(pair_folders);
        self.current_photos.replace(photos.clone());
        self.group_ranges.replace(ranges);
        self.store.splice(0, self.store.n_items(), &photos);
        self.sectioned_folder.refresh_model();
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
        self.folder_stream_event(StreamEvent::Reloaded);
        if self.group_mode.get() == GroupMode::Folder {
            self.rebuild_folder_rows();
        }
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
/// The Folder stream the gallery shows now, to keep.
fn folder_stream_shown(
    current_photos: &RefCell<Vec<PhotoObject>>,
    group_ranges: &RefCell<Vec<GroupRange>>,
    sectioned_folder: &SectionedFolderView,
) -> Kept {
    Kept {
        photos: current_photos.borrow().clone(),
        ranges: group_ranges.borrow().clone(),
        pair_folders: sectioned_folder.raw_jpeg_pair_folders.borrow().clone(),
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

pub(crate) fn group_label(photo: &PhotoObject, mode: GroupMode, date: GroupDate) -> String {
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
        GroupDate::Added => added_seconds(photo)
            .and_then(|seconds| Local.timestamp_opt(seconds, 0).single()),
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

/// When PIC added the photo, which "Date added" sorts by; not the file's own
/// date. `None` for a photo from before PIC kept it: `added_at` then holds its
/// row number, for the order only (`db/core.rs`).
pub(crate) fn added_seconds(photo: &PhotoObject) -> Option<i64> {
    const YEAR_2000: i64 = 946_684_800;
    Some(photo.added_at()).filter(|seconds| *seconds >= YEAR_2000)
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
