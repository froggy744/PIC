fn folder_navigation_scope(
    relationships: impl IntoIterator<Item = (i64, Option<i64>)>,
    target_id: i64,
) -> HashSet<i64> {
    let mut children = HashMap::<i64, Vec<i64>>::new();
    for (folder_id, parent_id) in relationships {
        if let Some(parent_id) = parent_id {
            children.entry(parent_id).or_default().push(folder_id);
        }
    }

    let mut scope = HashSet::from([target_id]);
    let mut pending = vec![target_id];
    while let Some(parent_id) = pending.pop() {
        if let Some(folder_ids) = children.get(&parent_id) {
            for folder_id in folder_ids {
                if scope.insert(*folder_id) {
                    pending.push(*folder_id);
                }
            }
        }
    }
    scope
}

fn navigation_range_for_index(
    index: usize,
    count: usize,
    ranges: &[GroupRange],
    folder_scope: bool,
) -> std::ops::Range<usize> {
    if folder_scope {
        if let Some(range) = ranges
            .iter()
            .find(|range| index >= range.start && index < range.end)
        {
            return range.start..range.end;
        }
    }
    0..count
}

fn adjacent_folder_photo_target(photos: &[PhotoObject], current: usize, direction: i32) -> Option<usize> {
    let folder_id = photos.get(current)?.folder_id();
    let mut folders = Vec::<(i64, usize)>::new();
    let mut seen = HashSet::new();
    for (index, photo) in photos.iter().enumerate() {
        let folder = photo.folder_id();
        if seen.insert(folder) {
            folders.push((folder, index));
        }
    }
    let position = folders.iter().position(|(folder, _)| *folder == folder_id)?;
    let target = if direction < 0 {
        position.checked_sub(1)?
    } else {
        position.checked_add(1).filter(|next| *next < folders.len())?
    };
    Some(folders[target].1)
}

impl Gallery {
    /// Handle a photo-browser navigation key from the window boundary. This
    /// keeps the commands available when focus was left in the sidebar while
    /// preserving the gallery's existing visual arrow logic when the grid has
    /// focus.
    pub(crate) fn navigate_browser_key(
        &self,
        key: gtk::gdk::Key,
        control: bool,
        current_photo_id: Option<i64>,
    ) -> bool {
        let photos = self.current_photos.borrow().clone();
        if photos.is_empty() {
            return false;
        }
        let current = current_photo_id
            .and_then(|id| photos.iter().position(|photo| photo.id() == id))
            .or_else(|| {
                let selected = self.selection.selection();
                gtk::BitsetIter::init_first(&selected).map(|(_, position)| position as usize)
            })
            .or_else(|| {
                self.viewport_center_photo()
                    .and_then(|photo| photos.iter().position(|item| item.id() == photo.id()))
            })
            .unwrap_or(0)
            .min(photos.len() - 1);

        let ranges = self.group_ranges.borrow();
        let count = photos.len();
        let target = match (key, control) {
            (gtk::gdk::Key::Home, true) => Some(0),
            (gtk::gdk::Key::End, true) => Some(count - 1),
            (gtk::gdk::Key::Home, false) => {
                let scope = self.group_mode.get() == GroupMode::Folder;
                Some(navigation_range_for_index(current, count, &ranges, scope).start)
            }
            (gtk::gdk::Key::End, false) => {
                let scope = self.group_mode.get() == GroupMode::Folder;
                Some(navigation_range_for_index(current, count, &ranges, scope).end - 1)
            }
            (gtk::gdk::Key::Up | gtk::gdk::Key::Down, true) => {
                let direction = if key == gtk::gdk::Key::Up { -1 } else { 1 };
                Some(adjacent_folder_photo_target(&photos, current, direction).unwrap_or(current))
            }
            (gtk::gdk::Key::Left | gtk::gdk::Key::Right, false) => {
                let direction = if key == gtk::gdk::Key::Left { -1 } else { 1 };
                self.sectioned_folder
                    .horizontal_neighbor(current as u32, direction, count as u32)
                    .map(|index| index as usize)
            }
            (gtk::gdk::Key::Up | gtk::gdk::Key::Down, false) => {
                self.keyboard_vertical_target(current, if key == gtk::gdk::Key::Up { -1 } else { 1 }, &ranges)
            }
            (gtk::gdk::Key::Page_Up | gtk::gdk::Key::Page_Down, false) => {
                let direction = if key == gtk::gdk::Key::Page_Up { -1 } else { 1 };
                self.keyboard_page_target(current, direction, &ranges)
            }
            _ => return false,
        };
        drop(ranges);

        // Ctrl+Up/Down is consumed even at the end of the folder list, so it
        // cannot fall through and move a different widget or photo selection.
        if control && matches!(key, gtk::gdk::Key::Up | gtk::gdk::Key::Down) {
            if let Some(target) = target.filter(|target| *target != current) {
                self.focus_keyboard_photo(&photos[target]);
            }
            return true;
        }

        let Some(target) = target else {
            return true;
        };
        self.focus_keyboard_photo(&photos[target]);
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_NAV browse_key key={key:?} control={control} from={} to={} count={count}",
                photos[current].id(), photos[target].id()
            );
        }
        true
    }

    fn focus_keyboard_photo(&self, photo: &PhotoObject) {
        self.select_photo(photo.id());
        self.visible_root().grab_focus();
    }

    fn keyboard_vertical_target(
        &self,
        current: usize,
        direction: i32,
        ranges: &[GroupRange],
    ) -> Option<usize> {
        if self.layout() != PhotoLayout::Grid {
            return self
                .sectioned_folder
                .wall_vertical_neighbor(current as u32, direction)
                .map(|index| index as usize);
        }
        let columns = self.current_columns.get().max(1);
        let preferred = self
            .sectioned_folder
            .column_for_index(current as u32)
            .unwrap_or((current as u32) % columns);
        if ranges.is_empty() {
            let target = current as i64 + i64::from(direction) * i64::from(columns);
            return (target >= 0 && target < self.current_photos.borrow().len() as i64)
                .then_some(target as usize);
        }
        vertical_navigation_target(ranges, current as u32, columns, preferred, direction)
            .map(|index| index as usize)
    }

    fn keyboard_page_target(
        &self,
        current: usize,
        direction: i32,
        ranges: &[GroupRange],
    ) -> Option<usize> {
        if sectioned_folder_view_enabled()
            && (self.group_mode.get() == GroupMode::Folder
                || self.layout() != PhotoLayout::Grid)
        {
            return self
                .sectioned_folder
                .page_navigation_target(current as u32, direction)
                .filter(|target| *target != current as u32)
                .map(|target| target as usize);
        }

        if self.layout() != PhotoLayout::Grid {
            let adjustment = self.sectioned_folder.scroll.borrow().as_ref()?.vadjustment();
            let page = adjustment.page_size().max(1.0);
            let y = self.sectioned_folder.y_for_index(current as u32)?;
            return self
                .sectioned_folder
                .wall_index_for_y((y + f64::from(direction) * page).max(0.0));
        }

        let adjustment = if self.group_mode.get() == GroupMode::Folder
            && !self.using_virtual_photo_surface()
        {
            self.folder_root.vadjustment()
        } else {
            self.root.vadjustment()
        };
        let page_height = adjustment.map_or(0.0, |adjustment| adjustment.page_size());
        let row_pitch = f64::from(folder_line_height(self.tile_height.get(), self.show_file_names.get()).max(1));
        let page_rows = ((page_height / row_pitch).floor() as usize).saturating_sub(1).max(1);
        let columns = self.current_columns.get().max(1);
        let preferred = self
            .sectioned_folder
            .column_for_index(current as u32)
            .unwrap_or((current as u32) % columns);
        let mut target = current as u32;
        for _ in 0..page_rows {
            let next = if ranges.is_empty() {
                let candidate = i64::from(target) + i64::from(direction) * i64::from(columns);
                (candidate >= 0 && candidate < self.current_photos.borrow().len() as i64)
                    .then_some(candidate as u32)
            } else {
                vertical_navigation_target(ranges, target, columns, preferred, direction)
            };
            // A page may be larger than the rows remaining in this folder or
            // at either end of the view. Keep the progress already made so a
            // Page Up/Down can cross section boundaries and land at the view
            // boundary instead of leaving selection stuck at its start.
            let Some(next) = next else {
                break;
            };
            target = next;
        }
        (target != current as u32).then_some(target as usize)
    }

    /// Capture a *photo identity and viewport Y offset*, not a scroll-bar
    /// number. Changing Folder Grid's columns changes every later row's
    /// absolute Y coordinate, so the scrollbar alone cannot preserve focus.
    pub(crate) fn capture_inspector_grid_anchor(&self) -> Option<(i64, f64)> {
        if self.layout() != PhotoLayout::Grid
            || self.group_mode.get() != GroupMode::Folder
            || !sectioned_folder_view_enabled()
        {
            return None;
        }
        self.sectioned_folder.capture_center_anchor()
    }

    /// Restore the same visual photo at the same viewport-relative Y after
    /// the inspector's final width is committed. Does not change selection,
    /// keyboard focus, or photo membership.
    pub(crate) fn restore_inspector_grid_anchor(
        self: &Rc<Self>,
        anchor: (i64, f64),
    ) -> bool {
        if self.layout() != PhotoLayout::Grid
            || self.group_mode.get() != GroupMode::Folder
            || !sectioned_folder_view_enabled()
        {
            return false;
        }
        self.sectioned_folder.restore_anchor(anchor.0, anchor.1)
    }

    /// Signed displacement in screen pixels of the captured photo row.
    /// A stable reveal/close settles at approximately zero, even though
    /// the absolute scroll offset may change by thousands of pixels.
    pub(crate) fn inspector_grid_anchor_error(&self, anchor: (i64, f64)) -> Option<f64> {
        if self.layout() != PhotoLayout::Grid
            || self.group_mode.get() != GroupMode::Folder
            || !sectioned_folder_view_enabled()
        {
            return None;
        }
        let index = self.current_photos.borrow()
            .iter()
            .position(|photo| photo.id() == anchor.0)?;
        let y = self.sectioned_folder.y_for_index(index as u32)?;
        Some(y - self.sectioned_folder.scroll_position() - anchor.1)
    }

    pub fn scroll_position(&self) -> f64 {
        if self.using_virtual_photo_surface() {
            return self.sectioned_folder.scroll_position();
        }
        let folder_list_mode = self.group_mode.get() == GroupMode::Folder
            && !crate::grid::folder_gridview_experiment_enabled();
        let adjustment = if folder_list_mode {
            self.folder_root.vadjustment()
        } else {
            self.root.vadjustment()
        };
        adjustment
            .map(|adjustment| adjustment.value())
            .unwrap_or_else(|| self.last_scroll_y.get())
    }

    /// Return the realized photo nearest the visual centre of the active
    /// viewport. Session restore uses this as its focus anchor: the scrollbar
    /// value restores the exact view, while this id restores keyboard focus to
    /// the middle of what the user was looking at.
    pub fn viewport_center_photo(&self) -> Option<PhotoObject> {
        if self.using_virtual_photo_surface() {
            return self.sectioned_folder.viewport_center_photo();
        }
        let folder_list_mode = self.group_mode.get() == GroupMode::Folder
            && !crate::grid::folder_gridview_experiment_enabled();
        let root: gtk::Widget = if folder_list_mode {
            self.folder_root.clone().upcast()
        } else {
            self.root.clone().upcast()
        };
        let center_x = root.width().max(1) as f32 * 0.5;
        let center_y = root.height().max(1) as f32 * 0.5;
        let mut tiles = Vec::new();
        collect_tiles(&root, &mut tiles);

        tiles
            .into_iter()
            .filter_map(|tile| {
                if !tile.is_mapped() || !tile.is_visible() {
                    return None;
                }
                let photo = tile.imp().photo.borrow().clone()?;
                let bounds = tile.compute_bounds(&root)?;
                if bounds.x() + bounds.width() <= 0.0
                    || bounds.x() >= root.width() as f32
                    || bounds.y() + bounds.height() <= 0.0
                    || bounds.y() >= root.height() as f32
                {
                    return None;
                }
                let dx = bounds.x() + bounds.width() * 0.5 - center_x;
                let dy = bounds.y() + bounds.height() * 0.5 - center_y;
                Some((dx * dx + dy * dy, photo))
            })
            .min_by(|left, right| left.0.total_cmp(&right.0))
            .map(|(_, photo)| photo)
            .or_else(|| self.photo_for_scroll_position(self.scroll_position()))
    }

    /// Restore the most recently activated photo as the visual and keyboard
    /// focus of the grid. Returning `false` lets startup fall back to the
    /// separately saved viewport when that photo is not in the current view.
    pub fn restore_activated_photo(&self, photo_id: i64) -> bool {
        self.return_to_photo(photo_id, true)
    }

    /// Select and focus `photo_id`'s tile with the tile near the middle of
    /// the view, even when part of it is already on screen (Compare's
    /// return: the photo browsed to is where the eye goes).
    pub fn return_to_photo_centered(&self, photo_id: i64) -> bool {
        self.return_to_photo(photo_id, false)
    }

    /// `keep_place`: a tile already on screen stays where it is (the
    /// viewer's return); otherwise the tile is centred.
    fn return_to_photo(&self, photo_id: i64, keep_place: bool) -> bool {
        let Some(position) = self
            .current_photos
            .borrow()
            .iter()
            .position(|photo| photo.id() == photo_id)
        else {
            return false;
        };
        if self.using_virtual_photo_surface() {
            let surface = self.sectioned_folder.clone();
            let viewport_offset = surface.scroll.borrow().as_ref().and_then(|scroll| {
                let adjustment = scroll.vadjustment();
                let top = adjustment.value();
                let bottom = top + adjustment.page_size();
                let y = surface.y_for_index(position as u32)?;
                let height = if surface.is_wall() {
                    surface.wall_state.borrow().layout.item(position)?.height
                } else {
                    f64::from(folder_line_height(
                        surface.tile_height.get(),
                        surface.show_file_names.get(),
                    ))
                };
                (adjustment.page_size() > 0.0 && y < bottom && y + height > top).then_some(y - top)
            });
            let viewport_offset = viewport_offset.filter(|_| keep_place);
            self.selection.select_item(position as u32, true);
            surface.selection_anchor.set(Some(position as u32));
            surface.cancel_scroll_animation();
            let restore_generation = surface.next_photo_restore_generation();
            // A visible Photo Wall/Masonry target already has an allocated
            // coordinate and a live tile. Preserve its captured viewport
            // anchor synchronously so a later focus reveal cannot race a
            // stale return callback or an unrelated pending allocation.
            if surface.is_wall() {
                if let (Some(offset), Some(scroll)) = (
                    viewport_offset,
                    surface.scroll.borrow().as_ref().cloned(),
                ) {
                    let adjustment = scroll.vadjustment();
                    let extent_ready = surface.root.is_mapped()
                        && scroll.is_mapped()
                        && surface.geometry_width.get() == scroll.width()
                        && adjustment.page_size() > 0.0
                        && adjustment.upper() + 1.0 >= surface.total_height.get();
                    let tile = surface
                        .live_tiles
                        .borrow()
                        .get(&(position as u32))
                        .map(|live| live.tile.clone());
                    if extent_ready
                        && tile.as_ref().is_some_and(|tile| tile.is_mapped() && tile.width() > 0)
                        && surface.restore_anchor(photo_id, offset)
                    {
                        let tile = tile.unwrap();
                        tile.grab_focus();
                        let focused = surface
                            .root
                            .root()
                            .and_then(|root| root.focus())
                            .and_then(|widget| widget.downcast::<SquareTile>().ok())
                            .and_then(|tile| tile.photo())
                            .is_some_and(|photo| photo.id() == photo_id);
                        if focused {
                            surface.restore_anchor(photo_id, offset);
                            crate::nav_transition_trace!(
                                "stage=scroll_restore_complete request={restore_generation} photo={photo_id} attempts=0 focused=true wall=true immediate=true value={:.1} upper={:.1} page={:.1}",
                                adjustment.value(),
                                adjustment.upper(),
                                adjustment.page_size(),
                            );
                            if std::env::var_os("PIC_GALLERY_RESTORE_TRACE").is_some() {
                                eprintln!(
                                    "PIC_GALLERY_RESTORE stage=complete_visible photo={} request={} request_anchor={:.1} target={:?} value={:.1} upper={:.1} page={:.1} focus=true",
                                    photo_id,
                                    restore_generation,
                                    offset,
                                    surface.wall_state.borrow().layout.item(position),
                                    adjustment.value(),
                                    adjustment.upper(),
                                    adjustment.page_size(),
                                );
                            }
                            return true;
                        }
                    }
                }
            }
            // Scroll animation cancellation is also used while GTK rebuilds
            // Photo Wall/Masonry geometry after mapping or resizing. It must
            // not cancel this return request: the target remains valid while
            // that layout work publishes the destination scroll extent.
            let layout_generation = surface.layout_switch_generation.get();
            let weak = Rc::downgrade(&surface);
            let attempts = Cell::new(0_u8);
            let restore_applied = Cell::new(false);
            let focus_applied = Cell::new(false);
            type RestoreLayoutSignature = (i32, i32, i32, i32, i32, u64, u64, u64, u64);
            let last_layout_signature = Cell::new(None::<RestoreLayoutSignature>);
            let stable_layout_frames = Cell::new(0_u8);
            let restored_layout_signature = Cell::new(None::<RestoreLayoutSignature>);
            let restored_on_attempt = Cell::new(0_u8);
            let last_scroll_generation = Cell::new(surface.scroll_animation_generation.get());
            let last_scroll_value = Cell::new(surface.scroll_position());
            let trace = std::env::var_os("PIC_GALLERY_RESTORE_TRACE").is_some();
            let nav_trace = crate::nav_transition_trace::enabled();
            let scroll = if nav_trace || trace {
                surface.scroll.borrow().as_ref().cloned()
            } else {
                None
            };
            let adjustment = scroll.as_ref().map(|scroll| scroll.vadjustment());
            if nav_trace {
                crate::nav_transition_trace!(
                    "stage=scroll_restore_request request={} photo={} index={} wall={} layout_generation={} mapped={} root={}x{} scroll={}x{} offset={:?} total={:.1} upper={:.1} page={:.1} value={:.1}",
                    restore_generation,
                    photo_id,
                    position,
                    surface.is_wall(),
                    layout_generation,
                    surface.root.is_mapped(),
                    surface.root.width(),
                    surface.root.height(),
                    scroll.as_ref().map_or(0, |scroll| scroll.width()),
                    scroll.as_ref().map_or(0, |scroll| scroll.height()),
                    viewport_offset,
                    surface.total_height.get(),
                    adjustment.as_ref().map_or(0.0, |adjustment| adjustment.upper()),
                    adjustment.as_ref().map_or(0.0, |adjustment| adjustment.page_size()),
                    adjustment.as_ref().map_or(0.0, |adjustment| adjustment.value()),
                );
            }
            if trace {
                eprintln!(
                    "PIC_GALLERY_RESTORE stage=request photo={} index={} wall={} request={} layout_generation={} mapped={} root={}x{} scroll={}x{} offset={:?} total={:.1} upper={:.1} page={:.1} value={:.1}",
                    photo_id,
                    position,
                    surface.is_wall(),
                    restore_generation,
                    layout_generation,
                    surface.root.is_mapped(),
                    surface.root.width(),
                    surface.root.height(),
                    scroll.as_ref().map_or(0, |scroll| scroll.width()),
                    scroll.as_ref().map_or(0, |scroll| scroll.height()),
                    viewport_offset,
                    surface.total_height.get(),
                    adjustment.as_ref().map_or(0.0, |adjustment| adjustment.upper()),
                    adjustment.as_ref().map_or(0.0, |adjustment| adjustment.page_size()),
                    adjustment.as_ref().map_or(0.0, |adjustment| adjustment.value()),
                );
            }
            surface.root.add_tick_callback(move |_, _| {
                let Some(surface) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if surface.layout_switch_generation.get() != layout_generation
                    || surface.photo_restore_generation.get() != restore_generation
                {
                    if nav_trace {
                        crate::nav_transition_trace!(
                            "stage=scroll_restore_cancel request={restore_generation} photo={photo_id} reason=superseded layout={} expected_layout={} current_request={}",
                            surface.layout_switch_generation.get(),
                            layout_generation,
                            surface.photo_restore_generation.get(),
                        );
                    }
                    if trace {
                        eprintln!(
                            "PIC_GALLERY_RESTORE stage=cancelled photo={} reason=superseded layout={} expected_layout={} request={} current_request={}",
                            photo_id,
                            surface.layout_switch_generation.get(),
                            layout_generation,
                            restore_generation,
                            surface.photo_restore_generation.get(),
                        );
                    }
                    return glib::ControlFlow::Break;
                }
                let Some(index) = surface
                    .current_photos
                    .borrow()
                    .iter()
                    .position(|photo| photo.id() == photo_id)
                else {
                    if nav_trace {
                        crate::nav_transition_trace!(
                            "stage=scroll_restore_cancel request={restore_generation} photo={photo_id} reason=target_missing"
                        );
                    }
                    if trace {
                        eprintln!(
                            "PIC_GALLERY_RESTORE stage=cancelled photo={} request={} reason=target_missing",
                            photo_id, restore_generation,
                        );
                    }
                    return glib::ControlFlow::Break;
                };
                if !surface.selection.is_selected(index as u32) {
                    if nav_trace {
                        crate::nav_transition_trace!(
                            "stage=scroll_restore_cancel request={restore_generation} photo={photo_id} reason=selection_changed"
                        );
                    }
                    if trace {
                        eprintln!(
                            "PIC_GALLERY_RESTORE stage=cancelled photo={} request={} reason=selection_changed",
                            photo_id, restore_generation,
                        );
                    }
                    return glib::ControlFlow::Break;
                }
                // A geometry resize can cancel a scroll animation while the
                // viewport is being allocated. Accept that generation change
                // and continue waiting for the matching adjustment extent.
                // A value change without such an internal operation is user
                // scrolling; let the user's viewport take precedence.
                let scroll_generation = surface.scroll_animation_generation.get();
                let scroll_value = surface.scroll_position();
                if scroll_generation == last_scroll_generation.get()
                    && (scroll_value - last_scroll_value.get()).abs() > 0.5
                {
                    if nav_trace {
                        crate::nav_transition_trace!(
                            "stage=scroll_restore_cancel request={restore_generation} photo={photo_id} reason=user_scroll previous={:.1} current={:.1}",
                            last_scroll_value.get(),
                            scroll_value,
                        );
                    }
                    if trace {
                        eprintln!(
                            "PIC_GALLERY_RESTORE stage=cancelled photo={} reason=user_scroll previous={:.1} current={:.1}",
                            photo_id,
                            last_scroll_value.get(),
                            scroll_value,
                        );
                    }
                    surface.cancel_photo_restore();
                    return glib::ControlFlow::Break;
                }
                last_scroll_generation.set(scroll_generation);
                last_scroll_value.set(scroll_value);
                attempts.set(attempts.get().saturating_add(1));
                let scroll = surface.scroll.borrow().as_ref().cloned();
                let adjustment = scroll.as_ref().map(|scroll| scroll.vadjustment());
                let layout_signature = if surface.is_wall() {
                    scroll.as_ref().zip(adjustment.as_ref()).map(|(scroll, adjustment)| {
                        (
                            surface.root.width(),
                            surface.root.height(),
                            scroll.width(),
                            scroll.height(),
                            surface.geometry_width.get(),
                            surface.wall_state.borrow().generation,
                            adjustment.upper().to_bits(),
                            adjustment.page_size().to_bits(),
                            surface.total_height.get().to_bits(),
                        )
                    })
                } else {
                    None
                };
                let wall_layout_ready = if surface.is_wall() {
                    let ready = scroll.as_ref().zip(adjustment.as_ref()).is_some_and(
                        |(scroll, adjustment)| {
                            surface.root.is_mapped()
                                && scroll.is_mapped()
                                && surface.root.width() > 0
                                && surface.root.width() == scroll.width()
                                && surface.geometry_width.get() == scroll.width()
                                && adjustment.page_size() > 0.0
                                && adjustment.upper() + 1.0 >= surface.total_height.get()
                        },
                    );
                    if let Some(signature) = layout_signature {
                        if last_layout_signature.get() == Some(signature) {
                            stable_layout_frames
                                .set(stable_layout_frames.get().saturating_add(1));
                        } else {
                            if restore_applied.get()
                                && restored_layout_signature.get() != Some(signature)
                                && trace
                            {
                                eprintln!(
                                    "PIC_GALLERY_RESTORE stage=reflow_after_restore photo={} request={} attempt={} previous={:?} current={:?}",
                                    photo_id,
                                    restore_generation,
                                    attempts.get(),
                                    restored_layout_signature.get(),
                                    signature,
                                );
                            }
                            last_layout_signature.set(Some(signature));
                            stable_layout_frames.set(0);
                            if restored_layout_signature.get() != Some(signature) {
                                restore_applied.set(false);
                                focus_applied.set(false);
                            }
                        }
                    }
                    ready && stable_layout_frames.get() >= 1
                } else {
                    true
                };
                if !wall_layout_ready {
                    if nav_trace && attempts.get() == 1 {
                        crate::nav_transition_trace!(
                            "stage=scroll_restore_wait request={restore_generation} photo={photo_id} attempt={} wall={} ready={} root={}x{} scroll={}x{} upper={:.1} page={:.1} value={:.1}",
                            attempts.get(),
                            surface.is_wall(),
                            wall_layout_ready,
                            surface.root.width(),
                            surface.root.height(),
                            scroll.as_ref().map_or(0, |scroll| scroll.width()),
                            scroll.as_ref().map_or(0, |scroll| scroll.height()),
                            adjustment.as_ref().map_or(0.0, |adjustment| adjustment.upper()),
                            adjustment.as_ref().map_or(0.0, |adjustment| adjustment.page_size()),
                            adjustment.as_ref().map_or(0.0, |adjustment| adjustment.value()),
                        );
                    }
                    if trace {
                        eprintln!(
                            "PIC_GALLERY_RESTORE stage=wait_layout photo={} request={} attempt={} root={}x{} scroll={}x{} geometry_width={} geometry_generation={} target={:?} stable_frames={} ready={} upper={:.1} page={:.1} value={:.1}",
                            photo_id,
                            restore_generation,
                            attempts.get(),
                            surface.root.width(),
                            surface.root.height(),
                            scroll.as_ref().map_or(0, |scroll| scroll.width()),
                            scroll.as_ref().map_or(0, |scroll| scroll.height()),
                            surface.geometry_width.get(),
                            surface.wall_state.borrow().generation,
                            surface.wall_state.borrow().layout.item(index as usize).map(|item| (item.x, item.y, item.width, item.height)),
                            stable_layout_frames.get(),
                            scroll.as_ref().zip(adjustment.as_ref()).is_some_and(|(scroll, adjustment)| surface.root.is_mapped() && scroll.is_mapped() && surface.root.width() > 0 && surface.root.width() == scroll.width() && surface.geometry_width.get() == scroll.width() && adjustment.page_size() > 0.0 && adjustment.upper() + 1.0 >= surface.total_height.get()),
                            adjustment.as_ref().map_or(0.0, |adjustment| adjustment.upper()),
                            adjustment.as_ref().map_or(0.0, |adjustment| adjustment.page_size()),
                            adjustment.as_ref().map_or(0.0, |adjustment| adjustment.value()),
                        );
                    }
                    if attempts.get() >= 60 {
                        if nav_trace {
                            crate::nav_transition_trace!(
                                "stage=scroll_restore_exhausted request={restore_generation} photo={photo_id} attempts={} reason=layout_not_stable",
                                attempts.get(),
                            );
                        }
                        if trace {
                            eprintln!(
                                "PIC_GALLERY_RESTORE stage=exhausted photo={} request={} attempts={} reason=layout_not_stable",
                                photo_id, restore_generation, attempts.get(),
                            );
                        }
                        return glib::ControlFlow::Break;
                    }
                    return glib::ControlFlow::Continue;
                }
                // Lightbox close may precede the destination allocation.
                // Restore after mapping/extent publication, then focus the
                // actual tile rather than leaving focus on the container.
                let restore_was_needed = !restore_applied.get();
                let restored = if !restore_was_needed {
                    true
                } else {
                    surface.root.is_mapped()
                        && if let Some(offset) = viewport_offset {
                            surface.restore_anchor(photo_id, offset)
                        } else {
                            surface.scroll_to_index_centered_now(index as u32)
                        }
                };
                if trace {
                    let child = scroll.as_ref().and_then(|scroll| scroll.child());
                    let target = surface
                        .wall_state
                        .borrow()
                        .layout
                        .item(index as usize)
                        .map(|item| (item.x, item.y, item.width, item.height));
                    let root_focus = surface
                        .root
                        .root()
                        .and_then(|root| root.focus());
                    let focused_photo = root_focus
                        .and_then(|widget| widget.downcast::<SquareTile>().ok())
                        .and_then(|tile| tile.photo())
                        .map(|photo| photo.id());
                    eprintln!(
                        "PIC_GALLERY_RESTORE stage=attempt photo={} request={} attempt={} mapped={} restored={} wall={} root={}x{} scroll={}x{} child={}x{} geometry_width={} geometry_generation={} target={:?} focused_photo={:?} total={:.1} upper={:.1} page={:.1} value={:.1}",
                        photo_id,
                        restore_generation,
                        attempts.get(),
                        surface.root.is_mapped(),
                        restored,
                        surface.is_wall(),
                        surface.root.width(),
                        surface.root.height(),
                        scroll.as_ref().map_or(0, |scroll| scroll.width()),
                        scroll.as_ref().map_or(0, |scroll| scroll.height()),
                        child.as_ref().map_or(0, |child| child.width()),
                        child.as_ref().map_or(0, |child| child.height()),
                        surface.geometry_width.get(),
                        surface.wall_state.borrow().generation,
                        target,
                        focused_photo,
                        surface.total_height.get(),
                        adjustment.as_ref().map_or(0.0, |a| a.upper()),
                        adjustment.as_ref().map_or(0.0, |a| a.page_size()),
                        adjustment.as_ref().map_or(0.0, |a| a.value()),
                    );
                }
                last_scroll_generation.set(surface.scroll_animation_generation.get());
                last_scroll_value.set(surface.scroll_position());
                if restored {
                    restore_applied.set(true);
                    if restore_was_needed {
                        if let Some(signature) = layout_signature {
                            restored_layout_signature.set(Some(signature));
                        }
                        restored_on_attempt.set(attempts.get());
                    }
                    let tile = surface
                        .live_tiles
                        .borrow()
                        .get(&(index as u32))
                        .map(|live| live.tile.clone());
                    if let Some(tile) = tile {
                        let mut has_focus = surface
                            .root
                            .root()
                            .and_then(|root| root.focus())
                            .and_then(|widget| widget.downcast::<SquareTile>().ok())
                            .and_then(|tile| tile.photo())
                            .is_some_and(|photo| photo.id() == photo_id);
                        if tile.is_mapped() && tile.width() > 0 && !has_focus {
                            tile.grab_focus();
                            has_focus = surface
                                .root
                                .root()
                                .and_then(|root| root.focus())
                                .and_then(|widget| widget.downcast::<SquareTile>().ok())
                                .and_then(|tile| tile.photo())
                                .is_some_and(|photo| photo.id() == photo_id);
                        }
                        if tile.is_mapped() && tile.width() > 0 && has_focus {
                            // GTK focus can reveal a clipped tile. Preserve the
                            // original viewport even for a partially visible row.
                            if !focus_applied.get() {
                                if let Some(offset) = viewport_offset {
                                    surface.restore_anchor(photo_id, offset);
                                }
                                focus_applied.set(true);
                            }
                            if !surface.is_wall() {
                                if nav_trace {
                                    crate::nav_transition_trace!(
                                        "stage=scroll_restore_complete request={restore_generation} photo={photo_id} attempts={} focused=true value={:.1} upper={:.1} page={:.1}",
                                        attempts.get(),
                                        surface.scroll_position(),
                                        adjustment.as_ref().map_or(0.0, |adjustment| adjustment.upper()),
                                        adjustment.as_ref().map_or(0.0, |adjustment| adjustment.page_size()),
                                    );
                                }
                                if trace {
                                    eprintln!(
                                        "PIC_GALLERY_RESTORE stage=complete photo={} request={} attempt={} focused_photo={:?} value={:.1}",
                                        photo_id,
                                        restore_generation,
                                        attempts.get(),
                                        Some(photo_id),
                                        surface.scroll_position(),
                                    );
                                }
                                return glib::ControlFlow::Break;
                            }
                            if stable_layout_frames.get() >= 1
                                && restored_layout_signature.get() == layout_signature
                                && attempts.get() > restored_on_attempt.get()
                            {
                                if nav_trace {
                                    crate::nav_transition_trace!(
                                        "stage=scroll_restore_complete request={restore_generation} photo={photo_id} attempts={} focused={} wall=true value={:.1} upper={:.1} page={:.1}",
                                        attempts.get(),
                                        has_focus,
                                        surface.scroll_position(),
                                        adjustment.as_ref().map_or(0.0, |adjustment| adjustment.upper()),
                                        adjustment.as_ref().map_or(0.0, |adjustment| adjustment.page_size()),
                                    );
                                }
                                if trace {
                                    eprintln!(
                                        "PIC_GALLERY_RESTORE stage=complete photo={} request={} attempt={} stable_frames={} target={:?} focused_photo={:?} value={:.1}",
                                        photo_id,
                                        restore_generation,
                                        attempts.get(),
                                        stable_layout_frames.get(),
                                        surface.wall_state.borrow().layout.item(index as usize).map(|item| (item.x, item.y, item.width, item.height)),
                                        Some(photo_id),
                                        surface.scroll_position(),
                                    );
                                }
                                return glib::ControlFlow::Break;
                            }
                        }
                    }
                }
                if attempts.get() >= 60 {
                    if trace {
                        eprintln!(
                            "PIC_GALLERY_RESTORE stage=exhausted photo={} attempts={}",
                            photo_id,
                            attempts.get(),
                        );
                    }
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
            return true;
        }
        let folder_list_mode = self.group_mode.get() == GroupMode::Folder
            && !crate::grid::folder_gridview_experiment_enabled();
        let folder_row = folder_list_mode
            .then(|| self.folder_row_index_for_photo(photo_id))
            .flatten();
        let root: gtk::Widget = if folder_list_mode {
            self.folder_root.clone().upcast()
        } else {
            self.root.clone().upcast()
        };
        let adjustment = if folder_list_mode {
            self.folder_root.vadjustment()
        } else {
            self.root.vadjustment()
        };
        let viewport = root.parent().unwrap_or_else(|| root.clone());
        let mut tiles = Vec::new();
        collect_tiles(&root, &mut tiles);
        let viewport_offset = tiles
            .iter()
            .find(|tile| tile.is_mapped() && tile.photo().is_some_and(|p| p.id() == photo_id))
            .and_then(|tile| tile.compute_bounds(&viewport))
            .filter(|bounds| {
                bounds.y() < viewport.height() as f32 && bounds.y() + bounds.height() > 0.0
            })
            .map(|bounds| f64::from(bounds.y()))
            .filter(|_| keep_place);
        let saved_scroll = viewport_offset.and_then(|_| adjustment.as_ref().map(|a| a.value()));
        self.selection.select_item(position as u32, true);
        let grid_root = self.root.clone();
        let folder_root = self.folder_root.clone();
        let selection = self.selection.clone();
        glib::idle_add_local_once(move || {
            if !selection.is_selected(position as u32) {
                return;
            }
            // Container focus may have moved the view before this idle runs.
            // Restore it before asking GTK to focus the already visible tile.
            if let (Some(adjustment), Some(value)) = (adjustment.as_ref(), saved_scroll) {
                adjustment.set_value(value);
            }
            // Focus a visible photo without GTK first scrolling it elsewhere.
            let scroll = viewport_offset.map(|_| {
                let scroll = gtk::ScrollInfo::new();
                scroll.set_enable_horizontal(false);
                scroll.set_enable_vertical(false);
                scroll
            });
            if folder_list_mode {
                if let Some(row) = folder_row {
                    folder_root.scroll_to(row, gtk::ListScrollFlags::FOCUS, scroll);
                }
            } else {
                grid_root.scroll_to(
                    position as u32,
                    gtk::ListScrollFlags::SELECT | gtk::ListScrollFlags::FOCUS,
                    scroll,
                );
            }

            let attempts = Cell::new(0_u8);
            root.add_tick_callback(move |root, _| {
                if !selection.is_selected(position as u32) {
                    return glib::ControlFlow::Break;
                }
                attempts.set(attempts.get().saturating_add(1));
                // Let scroll_to() realize and allocate the destination before
                // measuring its centre; first-frame bounds can belong to a
                // recycled tile at the old viewport position.
                if attempts.get() < 2 {
                    return glib::ControlFlow::Continue;
                }
                let mut tiles = Vec::new();
                collect_tiles(root, &mut tiles);
                let tile = tiles.into_iter().find(|tile| {
                    tile.is_mapped()
                        && tile
                            .imp()
                            .photo
                            .borrow()
                            .as_ref()
                            .is_some_and(|photo| photo.id() == photo_id)
                });
                let Some(tile) = tile else {
                    return if attempts.get() >= 60 {
                        root.grab_focus();
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    };
                };
                let Some(bounds) = tile.compute_bounds(&viewport) else {
                    return glib::ControlFlow::Continue;
                };
                let target = adjustment.as_ref().map(|adjustment| {
                    let offset = viewport_offset.unwrap_or_else(|| {
                        (f64::from(viewport.height()) - f64::from(bounds.height())) * 0.5
                    });
                    let target = adjustment.value() + f64::from(bounds.y()) - offset;
                    let upper =
                        (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
                    target.clamp(adjustment.lower(), upper)
                });
                // GridView's native item owns keyboard focus; unlike the
                // virtual surface, its SquareTile child is not focusable.
                let focus_target = tile
                    .parent()
                    .filter(|parent| parent.is_focusable())
                    .unwrap_or_else(|| tile.clone().upcast());
                if !focus_target.grab_focus() {
                    return if attempts.get() >= 60 {
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    };
                }
                // Focus may reveal a clipped photo. Apply the saved position
                // afterwards, just as the aspect-based virtual surface does.
                if let (Some(adjustment), Some(target)) = (adjustment.as_ref(), target) {
                    adjustment.set_value(target);
                }
                glib::ControlFlow::Break
            });
        });
        true
    }

    /// Return keyboard focus to the realized `SquareTile` for `photo_id` in the
    /// folder stream. A `GtkListView` row may hold several photos, so focusing
    /// the list alone leaves arrow keys without a thumbnail to start from.
    /// Falls back to the `ListView` when the tile is not realized yet.
    fn focus_folder_tile(&self, photo_id: i64) {
        let root = self.folder_root.clone();
        let attempts = Rc::new(Cell::new(0u32));
        let attempts_for_timer = attempts.clone();
        // GtkListView may need a few frames to realize a far target row after
        // scroll_to(). Wait for the exact tile to exist, but never issue another
        // scroll here: repeated scroll requests are what used to fight the
        // smooth Folder scroller.
        glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
            let mut tiles = Vec::new();
            collect_tiles(root.upcast_ref(), &mut tiles);
            if let Some(tile) = tiles.into_iter().find(|tile| {
                tile.imp()
                    .photo
                    .borrow()
                    .as_ref()
                    .is_some_and(|photo| photo.id() == photo_id)
            }) {
                tile.grab_focus();
                return glib::ControlFlow::Break;
            }

            let attempt = attempts_for_timer.get() + 1;
            attempts_for_timer.set(attempt);
            if attempt >= 30 {
                root.grab_focus();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    pub fn restore_view(&self, photo_id: i64, scroll_y: f64) {
        let Some(position) = self
            .current_photos
            .borrow()
            .iter()
            .position(|photo| photo.id() == photo_id)
        else {
            return;
        };
        if self.using_virtual_photo_surface() {
            self.selection.select_item(position as u32, true);
            self.sectioned_folder.set_scroll_y(scroll_y);
            self.sectioned_folder.focus_photo(photo_id);
            // Focusing scrolls a tile the saved viewport cuts off fully into
            // view; the saved scroll is where the user left, so it wins.
            self.sectioned_folder.set_scroll_y(scroll_y);
            return;
        }
        let folder_list_mode = self.group_mode.get() == GroupMode::Folder
            && !crate::grid::folder_gridview_experiment_enabled();
        let folder_row = folder_list_mode
            .then(|| self.folder_row_index_for_photo(photo_id))
            .flatten();
        let root = self.root.clone();
        let folder_root = self.folder_root.clone();
        let selection = self.selection.clone();
        glib::idle_add_local_once(move || {
            selection.select_item(position as u32, true);
            let scroll = gtk::ScrollInfo::new();
            scroll.set_enable_horizontal(false);
            scroll.set_enable_vertical(false);
            if folder_list_mode {
                if let Some(row) = folder_row {
                    folder_root.scroll_to(row, gtk::ListScrollFlags::FOCUS, Some(scroll));
                }
                if let Some(adjustment) = folder_root.vadjustment() {
                    let upper =
                        (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
                    adjustment.set_value(scroll_y.clamp(adjustment.lower(), upper));
                }
            } else {
                root.scroll_to(
                    position as u32,
                    gtk::ListScrollFlags::SELECT | gtk::ListScrollFlags::FOCUS,
                    Some(scroll),
                );
                if let Some(adjustment) = root.vadjustment() {
                    let upper =
                        (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
                    adjustment.set_value(scroll_y.clamp(adjustment.lower(), upper));
                }
            }
        });
        if folder_list_mode {
            self.focus_folder_tile(photo_id);
        }
    }

    pub fn restore_context_view(&self, photo_id: i64, scroll_y: f64) {
        let Some(position) = self
            .current_photos
            .borrow()
            .iter()
            .position(|photo| photo.id() == photo_id)
        else {
            return;
        };
        if self.using_virtual_photo_surface() {
            self.sectioned_folder.set_scroll_y(scroll_y);
            return;
        }
        let folder_list_mode = self.group_mode.get() == GroupMode::Folder
            && !crate::grid::folder_gridview_experiment_enabled();
        let folder_row = folder_list_mode
            .then(|| self.folder_row_index_for_photo(photo_id))
            .flatten();
        let root = self.root.clone();
        let folder_root = self.folder_root.clone();
        glib::idle_add_local_once(move || {
            let scroll = gtk::ScrollInfo::new();
            scroll.set_enable_horizontal(false);
            scroll.set_enable_vertical(false);
            if folder_list_mode {
                if let Some(row) = folder_row {
                    folder_root.scroll_to(row, gtk::ListScrollFlags::FOCUS, Some(scroll));
                }
                if let Some(adjustment) = folder_root.vadjustment() {
                    let upper =
                        (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
                    adjustment.set_value(scroll_y.clamp(adjustment.lower(), upper));
                }
            } else {
                root.scroll_to(position as u32, gtk::ListScrollFlags::FOCUS, Some(scroll));
                if let Some(adjustment) = root.vadjustment() {
                    let upper =
                        (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
                    adjustment.set_value(scroll_y.clamp(adjustment.lower(), upper));
                }
            }
        });
        if folder_list_mode {
            self.focus_folder_tile(photo_id);
        }
    }

    pub fn update_edit_recipes_batch(&self, updates: &[(i64, String)]) {
        if updates.is_empty() {
            return;
        }
        let wanted: std::collections::HashMap<i64, &str> = updates
            .iter()
            .map(|(id, recipe)| (*id, recipe.as_str()))
            .collect();
        for photo in self.current_photos.borrow().iter() {
            if let Some(recipe) = wanted.get(&photo.id()) {
                photo.set_edit_recipe(recipe.to_string());
            }
        }
        let mut tiles = Vec::new();
        collect_tiles(self.root.upcast_ref(), &mut tiles);
        collect_tiles(self.folder_root.upcast_ref(), &mut tiles);
        collect_tiles(self.folder_sectioned_root.upcast_ref(), &mut tiles);
        for tile in tiles {
            let matches = tile
                .imp()
                .photo
                .borrow()
                .as_ref()
                .map(|photo| photo.id())
                .is_some_and(|id| wanted.contains_key(&id));
            if matches {
                tile.refresh_thumbnail();
            }
        }
    }

    /// Refresh all catalog metadata on an existing grid object after a scan.
    ///
    /// A metadata repair can discover more than dimensions (for example RAW
    /// aperture). Updating only width/height leaves both the selected object
    /// and its infobar stale until the entire view is rebuilt.
    pub fn update_photo(&self, updated: &Photo) {
        if self.stream_building.get() {
            self.pending_metadata.borrow_mut().insert(updated.id, updated.clone());
        }
        let photo=self.metadata_index.borrow_mut().photo(
            &self.current_photos.borrow(),self.replace_generation.get(),updated.id);
        if let Some(photo) = photo {
            if self.stream_building.get() &&
                (photo.taken_at() != updated.taken_at
                    || photo.mtime() != updated.mtime.unwrap_or_default()
                    || photo.edited_at() != updated.edited_at
                    || photo.folder_id() != updated.folder_id.unwrap_or_default()
                    || photo.folder_path() != updated.folder_path)
            {
                self.progressive_group_dirty.set(true);
            }
            if self.layout()==PhotoLayout::PhotoWall &&
                ((photo.width(),photo.height())!=(updated.width.unwrap_or_default(),updated.height.unwrap_or_default()) || photo.rotation()!=updated.rotation) {
                self.sectioned_folder.invalidate_geometry();
            }
            photo.set_from_photo(updated);
        }
    }

    /// Keyboard Ctrl+A. In the continuous Folder stream, scope selection to
    /// the exact active folder only; everywhere else select the complete
    /// current gallery model.
    pub fn select_all_keyboard_scope(&self, folder_id: Option<i64>) {
        if self.group_mode.get() == GroupMode::Folder {
            if let Some(folder_id) = folder_id {
                let ranges = self.group_ranges.borrow();
                self.selection.unselect_all();
                for range in ranges.iter().filter(|range| range.folder_id == folder_id) {
                    let len = range.end.saturating_sub(range.start);
                    if len > 0 {
                        self.selection
                            .select_range(range.start as u32, len as u32, false);
                    }
                }
                return;
            }
        }
        self.selection.unselect_all();
        let item_count = self.selection.n_items();
        if item_count > 0 {
            self.selection.select_range(0, item_count, false);
        }
    }

    /// Keyboard Ctrl+D. Clear the real photo selection rather than relying on
    /// whichever GTK view currently owns focus.
    pub fn clear_keyboard_selection(&self) {
        self.selection.unselect_all();
        if self.collage_selection_mode.get() {
            self.collage_selected_ids.borrow_mut().clear();
        }
    }

    /// Folder containing the first photo in the real GTK selection model.
    /// In the continuous Folder view this is the authoritative Ctrl+A scope:
    /// it follows the thumbnail the user actually clicked, not the sidebar's
    /// scroll-follow state which may already point at an adjacent section.
    pub fn selected_folder_id(&self) -> Option<i64> {
        let selected = self.selection.selection();
        let (_, position) = gtk::BitsetIter::init_first(&selected)?;
        self.current_photos
            .borrow()
            .get(position as usize)
            .map(|photo| photo.folder_id())
    }

    pub fn selected_photo_ids(&self, fallback_id: Option<i64>) -> Vec<i64> {
        if self.collage_selection_mode.get() {
            return self.collage_selected_ids.borrow().iter().copied().collect();
        }
        let selected = self.selection.selection();
        let mut ids = Vec::new();
        if let Some((mut iter, first)) = gtk::BitsetIter::init_first(&selected) {
            ids.extend(
                std::iter::once(first)
                    .chain(&mut iter)
                    .filter_map(|position| {
                        self.current_photos.borrow().get(position as usize).cloned()
                    })
                    .map(|photo| photo.id()),
            );
        }
        match fallback_id {
            Some(fallback) if !ids.contains(&fallback) => vec![fallback],
            _ => ids,
        }
    }

    /// The selected photos' objects in selection order (in Collage mode,
    /// the ticked photos). Photo mark commands read marks from these.
    pub fn selected_photos(&self) -> Vec<PhotoObject> {
        let ids = self.selected_photo_ids(None);
        let photos = self.current_photos.borrow();
        let by_id = photos
            .iter()
            .map(|photo| (photo.id(), photo))
            .collect::<std::collections::HashMap<_, _>>();
        ids.iter().filter_map(|id| by_id.get(id).map(|photo| (*photo).clone())).collect()
    }

    pub fn collage_selection_mode(&self) -> bool {
        self.collage_selection_mode.get()
    }

    /// Whether the current view still holds the photo, e.g. after a rebuild.
    pub fn contains_photo(&self, id: i64) -> bool {
        self.current_photos.borrow().iter().any(|photo| photo.id() == id)
    }

    /// Lightweight sample for the selection strip; never decode thousands of photos.
    pub fn selected_photo_preview(&self, limit: usize) -> (usize, Vec<PhotoObject>) {
        let selection = self.selection.selection();
        let count = selection.size() as usize;
        let mut preview = Vec::with_capacity(count.min(limit));
        if let Some((iter, first)) = gtk::BitsetIter::init_first(&selection) {
            let photos = self.current_photos.borrow();
            for index in std::iter::once(first).chain(iter).take(limit) {
                if let Some(photo) = photos.get(index as usize) {
                    preview.push(photo.clone());
                }
            }
        }
        (count, preview)
    }

    /// Update the selection-mode InfoBar once per main-loop turn. The snapshot
    /// is bounded so Ctrl+A in a large gallery never creates thousands of widgets.
    pub fn connect_selection_preview_changed(
        &self,
        limit: usize,
        changed: impl Fn(usize, Vec<PhotoObject>) + 'static,
    ) {
        let changed = Rc::new(changed);
        let queued = Rc::new(Cell::new(false));
        let current_photos = self.current_photos.clone();
        self.selection.connect_selection_changed(move |selection, _, _| {
            if queued.replace(true) {
                return;
            }
            let selection = selection.clone();
            let current_photos = current_photos.clone();
            let changed = changed.clone();
            let queued = queued.clone();
            glib::idle_add_local_once(move || {
                queued.set(false);
                let selected = selection.selection();
                let count = selected.size() as usize;
                let mut preview = Vec::with_capacity(count.min(limit));
                if let Some((iter, first)) = gtk::BitsetIter::init_first(&selected) {
                    let photos = current_photos.borrow();
                    for index in std::iter::once(first).chain(iter).take(limit) {
                        if let Some(photo) = photos.get(index as usize) {
                            preview.push(photo.clone());
                        }
                    }
                }
                changed(count, preview);
            });
        });
    }

    pub fn unselect_photo_by_id(&self, photo_id: i64) {
        if let Some(position) = self.current_photos.borrow().iter().position(|photo| photo.id() == photo_id) {
            self.selection.unselect_item(position as u32);
            self.collage_selected_ids.borrow_mut().remove(&photo_id);
        }
    }

    pub fn set_collage_selection_mode(&self, active: bool) {
        self.collage_selection_mode.set(active);
        if !active {
            self.collage_selected_ids.borrow_mut().clear();
        }
    }

    pub fn set_selected_photo_ids(&self, ids: &[i64]) {
        self.collage_selected_ids
            .borrow_mut()
            .extend(ids.iter().copied());
        self.collage_selected_ids
            .borrow_mut()
            .retain(|id| ids.contains(id));
        self.selection.unselect_all();
        let wanted = ids.iter().copied().collect::<HashSet<_>>();
        for position in 0..self.store.n_items() {
            let Some(photo) = self.store.item(position).and_downcast::<PhotoObject>() else {
                continue;
            };
            if wanted.contains(&photo.id()) {
                self.selection.select_item(position, false);
            }
        }
    }

    fn restore_collage_selection(&self) {
        self.selection.unselect_all();
        let wanted = self.collage_selected_ids.borrow().clone();
        for position in 0..self.store.n_items() {
            if self
                .store
                .item(position)
                .and_downcast::<PhotoObject>()
                .is_some_and(|photo| wanted.contains(&photo.id()))
            {
                self.selection.select_item(position, false);
            }
        }
    }

    fn folder_row_index_for_photo(&self, photo_id: i64) -> Option<u32> {
        for position in 0..self.folder_store.n_items() {
            let Some(row) = self
                .folder_store
                .item(position)
                .and_downcast::<FolderRowObject>()
            else {
                continue;
            };
            if row.contains_photo(photo_id) {
                return Some(position);
            }
        }
        None
    }

    fn folder_header_row_for_target(&self, folder_id: i64) -> Option<u32> {
        let scope = folder_navigation_scope(
            self.folder_catalog
                .borrow()
                .iter()
                .map(|folder| (folder.folder_id, folder.parent_id)),
            folder_id,
        );
        let mut descendant = None;
        for position in 0..self.folder_store.n_items() {
            let Some(row) = self
                .folder_store
                .item(position)
                .and_downcast::<FolderRowObject>()
            else {
                continue;
            };
            let data = row.data();
            if data.kind != FolderRowKind::Header {
                continue;
            }
            if data.folder_id == folder_id {
                return Some(position);
            }
            if descendant.is_none() && scope.contains(&data.folder_id) {
                descendant = Some(position);
            }
        }
        descendant
    }

    pub fn grab_focus(&self) {
        if self.using_virtual_photo_surface() {
            self.folder_sectioned_root.grab_focus();
        } else if self.group_mode.get() == GroupMode::Folder
            && !crate::grid::folder_gridview_experiment_enabled()
        {
            self.folder_root.grab_focus();
        } else {
            self.root.grab_focus();
        }
    }

    /// The list widget that currently owns gallery keyboard input. Folder mode
    /// shows `folder_root` and hides `gallery.root`, so focus helpers must not
    /// hardcode the GridView.
    pub fn visible_root(&self) -> gtk::Widget {
        if self.using_virtual_photo_surface() {
            self.folder_sectioned_root.clone().upcast()
        } else if self.group_mode.get() == GroupMode::Folder
            && !crate::grid::folder_gridview_experiment_enabled()
        {
            self.folder_root.clone().upcast()
        } else {
            self.root.clone().upcast()
        }
    }

    /// Drive Folder-stream keyboard navigation from the photo model. GtkListView
    /// is backed by NoSelection over virtual rows, so GTK's built-in Ctrl+A and
    /// move-cursor bindings never touch the photo MultiSelection.
    pub(crate) fn install_folder_keyboard(
        folder_root: &gtk::ListView,
        selection: &gtk::MultiSelection,
        current_photos: &Rc<RefCell<Vec<PhotoObject>>>,
        activate: &Rc<dyn Fn(Vec<PhotoObject>, usize, Option<(gtk::Widget, gtk::gdk::Paintable)>)>,
    ) {
        let keyboard = gtk::EventControllerKey::new();
        keyboard.set_propagation_phase(gtk::PropagationPhase::Capture);
        let selection = selection.clone();
        let current_photos = current_photos.clone();
        let folder_root_for_key = folder_root.clone();
        let activate_for_key = activate.clone();
        keyboard.connect_key_pressed(move |_, key, _, modifiers| {
            let control = modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK);
            if control && matches!(key, gtk::gdk::Key::a | gtk::gdk::Key::A) {
                selection.unselect_all();
                let item_count = selection.n_items();
                if item_count > 0 {
                    selection.select_range(0, item_count, false);
                }
                return glib::Propagation::Stop;
            }
            if control || modifiers.contains(gtk::gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            if matches!(key, gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter) {
                let typing = folder_root_for_key
                    .root()
                    .and_then(|root| root.downcast::<gtk::Window>().ok())
                    .and_then(|window| gtk::prelude::RootExt::focus(&window))
                    .is_some_and(|focus| {
                        std::iter::successors(Some(focus), |widget| widget.parent())
                            .any(|widget| {
                                widget.is::<gtk::Editable>() || widget.is::<gtk::TextView>()
                            })
                    });
                if typing {
                    return glib::Propagation::Proceed;
                }
                let selected = selection.selection();
                let Some((_, position)) = gtk::BitsetIter::init_first(&selected) else {
                    return glib::Propagation::Proceed;
                };
                let Some(photo) = selection
                    .item(position)
                    .and_downcast::<PhotoObject>()
                else {
                    return glib::Propagation::Proceed;
                };
                let photo_id = photo.id();
                let photos = current_photos.borrow().clone();
                let Some(index) = photos
                    .iter()
                    .position(|photo| photo.id() == photo_id)
                else {
                    return glib::Propagation::Proceed;
                };
                (activate_for_key)(photos, index, None);
                return glib::Propagation::Stop;
            }
            let (dx, dy) = match key {
                gtk::gdk::Key::Left => (-1.0, 0.0),
                gtk::gdk::Key::Right => (1.0, 0.0),
                gtk::gdk::Key::Up => (0.0, -1.0),
                gtk::gdk::Key::Down => (0.0, 1.0),
                _ => return glib::Propagation::Proceed,
            };
            if folder_keyboard_move(
                &folder_root_for_key,
                &selection,
                &current_photos,
                dx,
                dy,
            ) {
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        folder_root.add_controller(keyboard);
    }

    /// True while the gallery is still constructing a progressive replacement.
    /// Folder navigation uses this to keep retrying folder/photo reveal until
    /// the virtualized Folder rows exist.
    pub fn stream_building(&self) -> bool {
        self.stream_building.get()
    }

    pub fn select_photo(&self, photo_id: i64) -> bool {
        let Some(model) = self.selection.model() else {
            return false;
        };
        for position in 0..model.n_items() {
            let matches = model
                .item(position)
                .and_downcast::<PhotoObject>()
                .is_some_and(|photo| photo.id() == photo_id);
            if !matches {
                continue;
            }
            if self.using_virtual_photo_surface() {
                // A newly recycled tile has not necessarily received its new
                // GTK allocation yet. Focusing it on a deep jump can make
                // GTK scroll back to the tile's previous location after our
                // explicit reveal. Only move focus when it was already here.
                let already_visible = self
                    .sectioned_folder
                    .photo_visible_before_scroll(position, photo_id);
                self.selection.select_item(position, true);
                let revealed = self.sectioned_folder.scroll_to_index_centered_now(position);
                if revealed && already_visible {
                    self.sectioned_folder.focus_photo(photo_id);
                }
                return revealed;
            }
            if self.group_mode.get() == GroupMode::Folder
                && !crate::grid::folder_gridview_experiment_enabled()
            {
                // The backing store is filled progressively, but the Folder
                // ListView rows are only built once the whole stream is ready.
                // Selecting the photo is safe early, but report success only
                // when the row exists so callers keep retrying instead of
                // leaving the user parked at the folder header/wrong row.
                self.selection.select_item(position, true);
                let Some(row) = self.folder_row_index_for_photo(photo_id) else {
                    return false;
                };
                self.folder_root
                    .scroll_to(row, gtk::ListScrollFlags::FOCUS, None);
                self.focus_folder_tile(photo_id);
                return true;
            }
            self.selection.select_item(position, true);
            self.root.scroll_to(
                position,
                gtk::ListScrollFlags::SELECT | gtk::ListScrollFlags::FOCUS,
                None,
            );
            return true;
        }
        false
    }

    pub(crate) fn has_folder_navigation_target(&self, folder_id: i64) -> bool {
        let scope = folder_navigation_scope(
            self.folder_catalog
                .borrow()
                .iter()
                .map(|folder| (folder.folder_id, folder.parent_id)),
            folder_id,
        );
        self.current_photos
            .borrow()
            .iter()
            .any(|photo| scope.contains(&photo.folder_id()))
    }

    pub(crate) fn legacy_folder_header_position(&self, folder_id: i64) -> Option<f64> {
        let Some(target_row) = self.folder_header_row_for_target(folder_id) else {
            return None;
        };
        let mut header_y = 0.0;
        for position in 0..target_row {
            let Some(row) = self
                .folder_store
                .item(position)
                .and_downcast::<FolderRowObject>()
            else {
                return None;
            };
            header_y += f64::from(folder_model_row_height(
                row.data().kind,
                self.tile_height.get(),
                self.show_file_names.get(),
            ));
        }
        Some(header_y)
    }

    pub(crate) fn legacy_folder_header_in_view(&self, folder_id: i64) -> bool {
        let Some(header_y) = self.legacy_folder_header_position(folder_id) else {
            return false;
        };
        let Some(adjustment) = self.folder_root.vadjustment() else {
            return false;
        };
        let page = adjustment.page_size();
        if page <= 0.0 || !self.folder_root.is_mapped() {
            return false;
        }
        adjustment.upper() + 1.0 >= header_y + FOLDER_HEADER_HEIGHT as f64
            && viewport_intersects_row(
                header_y,
                FOLDER_HEADER_HEIGHT as f64,
                adjustment.value(),
                page,
            )
    }

    pub(crate) fn align_legacy_folder_header(&self, folder_id: i64) -> bool {
        let Some(header_y) = self.legacy_folder_header_position(folder_id) else {
            return false;
        };
        let Some(adjustment) = self.folder_root.vadjustment() else {
            return false;
        };
        let page = adjustment.page_size();
        if page <= 0.0
            || !self.folder_root.is_mapped()
            || adjustment.upper() + 1.0 < header_y + FOLDER_HEADER_HEIGHT as f64
        {
            return false;
        }
        adjustment.set_value(header_y.clamp(
            adjustment.lower(),
            (adjustment.upper() - page).max(adjustment.lower()),
        ));
        self.legacy_folder_header_in_view(folder_id)
    }

    /// Scroll the continuous Folder stream to the folder's real header row
    /// without rebuilding the gallery. Imported-root rows may not own photos
    /// directly, so the first descendant folder header is a valid target.
    pub fn scroll_to_folder(&self, folder_id: i64, _folder_path: &str) -> bool {
        let scope = folder_navigation_scope(
            self.folder_catalog
                .borrow()
                .iter()
                .map(|folder| (folder.folder_id, folder.parent_id)),
            folder_id,
        );
        let Some(photo_position) = self
            .current_photos
            .borrow()
            .iter()
            .position(|photo| scope.contains(&photo.folder_id()))
        else {
            return false;
        };

        self.selection.select_item(photo_position as u32, true);
        if self.using_virtual_photo_surface() {
            return self
                .sectioned_folder
                .scroll_to_index_smooth(photo_position as u32, true);
        }
        if self.group_mode.get() == GroupMode::Folder
            && !crate::grid::folder_gridview_experiment_enabled()
        {
            let Some(row) = self.folder_header_row_for_target(folder_id) else {
                return false;
            };
            // Scroll only: keyboard focus stays where it is (see
            // SectionedFolderView::scroll_to_index_smooth).
            self.folder_root
                .scroll_to(row, gtk::ListScrollFlags::NONE, None);
        } else {
            self.root.scroll_to(
                photo_position as u32,
                gtk::ListScrollFlags::SELECT | gtk::ListScrollFlags::FOCUS,
                None,
            );
        }
        true
    }

    /// Search-only Folder reveal: center the folder header in the viewport so
    /// the destination name remains visible instead of sitting against the top edge.
    pub fn scroll_to_folder_centered(&self, folder_id: i64, folder_path: &str) -> bool {
        if self.using_virtual_photo_surface() {
            let scope = folder_navigation_scope(
                self.folder_catalog
                    .borrow()
                    .iter()
                    .map(|folder| (folder.folder_id, folder.parent_id)),
                folder_id,
            );
            let Some(photo_position) = self
                .current_photos
                .borrow()
                .iter()
                .position(|photo| scope.contains(&photo.folder_id()))
            else {
                return false;
            };

            self.selection.select_item(photo_position as u32, true);
            return self
                .sectioned_folder
                .scroll_to_index_centered_now(photo_position as u32);
        }

        self.scroll_to_folder(folder_id, folder_path)
    }

    pub fn photo_objects(&self) -> Vec<PhotoObject> {
        self.current_photos.borrow().clone()
    }
}

#[cfg(test)]
mod browser_navigation_tests {
    use super::*;

    fn range(start: usize, end: usize, folder_id: i64) -> GroupRange {
        GroupRange {
            start,
            end,
            label: format!("folder-{folder_id}"),
            folder_id,
        }
    }

    #[test]
    fn home_and_end_scope_to_the_active_folder_unless_control_is_used() {
        let ranges = vec![range(0, 3, 10), range(3, 5, 20), range(5, 9, 30)];
        assert_eq!(navigation_range_for_index(4, 9, &ranges, true), 3..5);
        assert_eq!(navigation_range_for_index(4, 9, &ranges, false), 0..9);
    }

    #[test]
    fn folder_step_uses_first_photo_of_the_adjacent_nonempty_folder() {
        let photos = [
            keyboard_photo(1, 10),
            keyboard_photo(2, 10),
            keyboard_photo(3, 30),
            keyboard_photo(4, 40),
        ];
        assert_eq!(adjacent_folder_photo_target(&photos, 1, 1), Some(2));
        assert_eq!(adjacent_folder_photo_target(&photos, 2, -1), Some(0));
        assert_eq!(adjacent_folder_photo_target(&photos, 0, -1), None);
        assert_eq!(adjacent_folder_photo_target(&photos, 3, 1), None);
    }

    fn keyboard_photo(id: i64, folder_id: i64) -> PhotoObject {
        let photo = Photo {
            id,
            path: format!("/folder-{folder_id}/{id}.jpg"),
            folder_id: Some(folder_id),
            folder_path: Some(format!("/folder-{folder_id}")),
            taken_at: None,
            camera: None,
            aperture: None,
            lens: None,
            shutter_speed: None,
            iso: None,
            focal_length: None,
            exposure_bias: None,
            width: Some(100),
            height: Some(100),
            size_bytes: Some(100),
            mtime: Some(id),
            added_at: id,
            rotation: 0,
            edit_recipe: String::new(),
            favorite: false,
            rating: 0,
            trashed: false,
            history_caption: None,
            edited_at: 0,
        };
        PhotoObject::from_photo(&photo)
    }
}
fn selection_position_for_id(selection: &gtk::MultiSelection, photo_id: i64) -> Option<u32> {
    (0..selection.n_items()).find(|position| {
        selection
            .item(*position)
            .and_downcast::<PhotoObject>()
            .is_some_and(|photo| photo.id() == photo_id)
    })
}

fn find_named_label(root: &gtk::Widget, name: &str) -> Option<gtk::Label> {
    if root.widget_name().as_str() == name {
        if let Ok(label) = root.clone().downcast::<gtk::Label>() {
            return Some(label);
        }
    }
    let mut child = root.first_child();
    while let Some(current) = child {
        if let Some(found) = find_named_label(&current, name) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

fn selected_photo_id_set(selection: &gtk::MultiSelection) -> HashSet<i64> {
    let selected = selection.selection();
    let mut ids = HashSet::new();
    if let Some((mut iter, first)) = gtk::BitsetIter::init_first(&selected) {
        for position in std::iter::once(first).chain(&mut iter) {
            if let Some(photo) = selection.item(position).and_downcast::<PhotoObject>() {
                ids.insert(photo.id());
            }
        }
    }
    ids
}

fn selected_positions(selection: &gtk::MultiSelection) -> Vec<u32> {
    let selected = selection.selection();
    let mut positions = Vec::new();
    if let Some((mut iter, first)) = gtk::BitsetIter::init_first(&selected) {
        for position in std::iter::once(first).chain(&mut iter) {
            positions.push(position);
        }
    }
    positions
}

/// Resolve the folder-click outcomes into a sorted, deduplicated set of model
/// positions. Plain click replaces the selection, Control toggles one position,
/// and Shift selects the inclusive range between the stored anchor and the
/// clicked position.
fn folder_selection_after_click(
    item_count: u32,
    selected: &[u32],
    anchor: Option<u32>,
    position: u32,
    control: bool,
    shift: bool,
) -> Vec<u32> {
    if item_count == 0 {
        return Vec::new();
    }
    let last = item_count - 1;
    let position = position.min(last);
    let mut result = Vec::new();
    if control {
        result.extend_from_slice(selected);
        if let Some(index) = result.iter().position(|item| *item == position) {
            result.remove(index);
        } else {
            result.push(position);
        }
    } else if shift {
        let anchor = anchor.unwrap_or(position).min(last);
        let start = anchor.min(position);
        let end = anchor.max(position);
        result.extend(start..=end);
    } else {
        result.push(position);
    }
    result.sort_unstable();
    result.dedup();
    result
}

fn apply_folder_click_selection(
    selection: &gtk::MultiSelection,
    anchor: &Cell<Option<u32>>,
    position: u32,
    modifiers: gtk::gdk::ModifierType,
) {
    let control = modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK);
    let shift = modifiers.contains(gtk::gdk::ModifierType::SHIFT_MASK);
    let selected = selected_positions(selection);
    let desired = folder_selection_after_click(
        selection.n_items(),
        &selected,
        anchor.get(),
        position,
        control,
        shift,
    );
    if !shift || anchor.get().is_none() {
        anchor.set(Some(position));
    }
    selection.unselect_all();
    for item in desired {
        selection.select_item(item, false);
    }
}

/// Axis-aligned bounds for one realized folder tile, expressed in the folder
/// `ListView` coordinate space so drag hit testing is deterministic.
#[derive(Clone, Copy, Debug)]
struct FolderTileBounds {
    position: u32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn folder_dragged_positions(
    tiles: &[FolderTileBounds],
    start: (f64, f64),
    end: (f64, f64),
) -> Vec<u32> {
    let left = start.0.min(end.0);
    let right = start.0.max(end.0);
    let top = start.1.min(end.1);
    let bottom = start.1.max(end.1);
    let mut positions: Vec<u32> = tiles
        .iter()
        .filter(|tile| {
            tile.width > 0.0
                && tile.height > 0.0
                && tile.x <= right
                && tile.x + tile.width >= left
                && tile.y <= bottom
                && tile.y + tile.height >= top
        })
        .map(|tile| tile.position)
        .collect();
    positions.sort_unstable();
    positions.dedup();
    positions
}

fn folder_drag_rectangle(start: (f64, f64), end: (f64, f64)) -> (f64, f64, f64, f64) {
    (
        start.0.min(end.0),
        start.1.min(end.1),
        (start.0 - end.0).abs(),
        (start.1 - end.1).abs(),
    )
}

#[derive(Default)]
struct FolderDragState {
    start: Option<(f64, f64)>,
    base_ids: HashSet<i64>,
    id_positions: HashMap<i64, u32>,
    positions_ready: bool,
    control: bool,
    active: bool,
    last: Vec<u32>,
}

impl FolderDragState {
    fn clear(&mut self) {
        self.start = None;
        self.base_ids.clear();
        self.id_positions.clear();
        self.positions_ready = false;
        self.control = false;
        self.active = false;
        self.last.clear();
    }
}

/// True when the picked widget sits on the unavailable-source badge button,
/// which owns its own click handler and must be allowed to receive the event.
fn picked_offline_badge(picked: &gtk::Widget) -> bool {
    let mut current = Some(picked.clone());
    while let Some(widget) = current {
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            if button.has_css_class("offline-badge") {
                return true;
            }
        }
        current = widget.parent();
    }
    false
}

/// The drag-selection rectangle over the thumbnails. A theme may colour it
/// with `@define-color pic_rubberband_color` (Terminal); otherwise it keeps
/// the default blue fill and edge.
fn paint_rubberband(
    widget: &gtk::Widget,
    context: &gtk::cairo::Context,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) {
    #[allow(deprecated)] // Theme colour lookup has no GTK 4.12 replacement.
    let themed = widget.style_context().lookup_color("pic_rubberband_color");
    let (fill, edge) = match themed {
        Some(c) => {
            let (r, g, b) = (c.red() as f64, c.green() as f64, c.blue() as f64);
            ((r, g, b, 0.18), (r, g, b, 0.95))
        }
        None => ((0.30, 0.62, 0.86, 0.18), (0.47, 0.73, 0.91, 0.95)),
    };
    context.set_source_rgba(fill.0, fill.1, fill.2, fill.3);
    context.rectangle(x, y, width, height);
    let _ = context.fill_preserve();
    context.set_source_rgba(edge.0, edge.1, edge.2, edge.3);
    context.set_line_width(1.0);
    let _ = context.stroke();
}

#[allow(clippy::too_many_arguments)]
fn install_folder_root_input(
    folder_root: &gtk::ListView,
    selection: &gtk::MultiSelection,
    current_photos: &Rc<RefCell<Vec<PhotoObject>>>,
    activate: &Rc<dyn Fn(Vec<PhotoObject>, usize, Option<(gtk::Widget, gtk::gdk::Paintable)>)>,
    context_menu: &Rc<dyn Fn(PhotoObject, gtk::Widget, f64, f64)>,
    collage_mode: &Rc<Cell<bool>>,
    collage_ids: &Rc<RefCell<HashSet<i64>>>,
) -> gtk::DrawingArea {
    let anchor: Rc<Cell<Option<u32>>> = Rc::new(Cell::new(None));
    let rubberband = gtk::DrawingArea::new();
    rubberband.set_hexpand(true);
    rubberband.set_vexpand(true);
    rubberband.set_can_target(false);
    rubberband.add_css_class("folder-rubberband");
    let rubberband_rect: Rc<Cell<Option<(f64, f64, f64, f64)>>> = Rc::new(Cell::new(None));
    let rubberband_rect_for_draw = rubberband_rect.clone();
    rubberband.set_draw_func(move |area, context, width, height| {
        let Some((x, y, rect_width, rect_height)) = rubberband_rect_for_draw.get() else {
            return;
        };
        let x = x.clamp(0.0, width as f64);
        let y = y.clamp(0.0, height as f64);
        let right = (x + rect_width).clamp(0.0, width as f64);
        let bottom = (y + rect_height).clamp(0.0, height as f64);
        let width = (right - x).max(0.0);
        let height = (bottom - y).max(0.0);
        paint_rubberband(area.upcast_ref(), context, x, y, width, height);
    });
    rubberband.set_visible(false);

    let left_click = gtk::GestureClick::new();
    left_click.set_button(1);
    left_click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let root_for_left = folder_root.clone();
    let selection_for_left = selection.clone();
    let current_photos_for_left = current_photos.clone();
    let activate_for_left = activate.clone();
    let collage_mode_for_left = collage_mode.clone();
    let collage_ids_for_left = collage_ids.clone();
    let anchor_for_left = anchor.clone();
    left_click.connect_pressed(move |gesture, n_press, x, y| {
        let Some(tile) = resolve_folder_tile(&root_for_left, x, y) else {
            return;
        };
        let Some(photo) = tile.imp().photo.borrow().as_ref().cloned() else {
            return;
        };
        let Some(position) = selection_position_for_id(&selection_for_left, photo.id()) else {
            return;
        };

        // Do not claim the sequence here: claiming on press prevents the
        // grouped drag gesture from ever emitting drag-update, which is what
        // broke rubberband selection.
        tile.grab_focus();

        if collage_mode_for_left.get() {
            let mut selected_ids = collage_ids_for_left.borrow_mut();
            if selected_ids.remove(&photo.id()) {
                selection_for_left.unselect_item(position);
            } else {
                selected_ids.insert(photo.id());
                selection_for_left.select_item(position, false);
            }
            return;
        }

        if n_press >= 2 {
            selection_for_left.select_item(position, true);
            let photos = current_photos_for_left.borrow().clone();
            if let Some(index) = photos.iter().position(|item| item.id() == photo.id()) {
                (activate_for_left)(photos, index, None);
            }
            anchor_for_left.set(Some(position));
            return;
        }

        let modifiers = gesture.current_event_state();
        apply_folder_click_selection(&selection_for_left, &anchor_for_left, position, modifiers);
    });
    folder_root.add_controller(left_click.clone());

    let right_click = gtk::GestureClick::new();
    right_click.set_button(3);
    right_click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let root_for_context = folder_root.clone();
    let selection_for_context = selection.clone();
    let context_menu_for_root = context_menu.clone();
    right_click.connect_pressed(move |gesture, _, x, y| {
        let Some(tile) = resolve_folder_tile(&root_for_context, x, y) else {
            return;
        };
        let Some(photo) = tile.imp().photo.borrow().as_ref().cloned() else {
            return;
        };
        let Some(position) = selection_position_for_id(&selection_for_context, photo.id()) else {
            return;
        };
        let Some(frame) = tile.first_child().and_downcast::<gtk::Overlay>() else {
            return;
        };
        let frame_widget = frame.clone().upcast::<gtk::Widget>();
        let local = root_for_context
            .compute_point(
                &frame_widget,
                &gtk::graphene::Point::new(x as f32, y as f32),
            )
            .unwrap_or_else(|| gtk::graphene::Point::new(0.0, 0.0));

        gesture.set_state(gtk::EventSequenceState::Claimed);
        if !selection_for_context.is_selected(position) {
            selection_for_context.select_item(position, true);
        }
        tile.grab_focus();
        (context_menu_for_root)(photo, frame_widget, local.x() as f64, local.y() as f64);
    });
    folder_root.add_controller(right_click);

    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    let drag_state = Rc::new(RefCell::new(FolderDragState::default()));

    let root_for_begin = folder_root.clone();
    let selection_for_begin = selection.clone();
    let collage_mode_for_begin = collage_mode.clone();
    let rubberband_for_begin = rubberband.clone();
    let rubberband_rect_for_begin = rubberband_rect.clone();
    let state_for_begin = drag_state.clone();
    drag.connect_drag_begin(move |gesture, x, y| {
        state_for_begin.borrow_mut().clear();
        rubberband_rect_for_begin.set(None);
        rubberband_for_begin.set_visible(false);
        rubberband_for_begin.queue_draw();
        if collage_mode_for_begin.get() {
            gesture.set_state(gtk::EventSequenceState::Denied);
            return;
        }
        // Rubber-band from anywhere in the folder stream, exactly like the
        // Library GridView: a press on a tile focuses it, while a press in the
        // row padding or the empty tail of a row starts an empty
        // rectangle instead of being rejected.
        if let Some(tile) = resolve_folder_tile(&root_for_begin, x, y) {
            tile.grab_focus();
        }
        let modifiers = gesture.current_event_state();
        let mut state = state_for_begin.borrow_mut();
        state.start = Some((x, y));
        state.active = true;
        state.control = modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK);
        state.base_ids = if state.control {
            selected_photo_id_set(&selection_for_begin)
        } else {
            HashSet::new()
        };
        state.last.clear();
        drop(state);    });

    let root_for_update = folder_root.clone();
    let selection_for_update = selection.clone();
    let current_photos_for_update = current_photos.clone();
    let state_for_update = drag_state.clone();
    let rubberband_for_update = rubberband.clone();
    let rubberband_rect_for_update = rubberband_rect.clone();
    drag.connect_drag_update(move |gesture, offset_x, offset_y| {
        // A stationary press still emits tiny drag updates. Do not claim those,
        // otherwise the click gesture is cancelled and loses its double-click
        // counter, which broke double-click-to-open. Only take over once the
        // pointer has actually travelled.
        if offset_x.hypot(offset_y) < DRAG_CLAIM_THRESHOLD {
            return;
        }
        gesture.set_state(gtk::EventSequenceState::Claimed);
        // Keep the pointer on photo clicks; show crosshair only during a real drag.
        root_for_update.set_cursor_from_name(Some("crosshair"));
        {
            // Build the id -> model-position map only once a real drag starts,
            // so ordinary clicks never pay for a 66k-entry hash map.
            let mut state = state_for_update.borrow_mut();
            if state.active && !state.positions_ready {
                state.id_positions = current_photos_for_update
                    .borrow()
                    .iter()
                    .enumerate()
                    .map(|(index, photo)| (photo.id(), index as u32))
                    .collect();
                state.positions_ready = true;
            }
        }
        let hit = {
            let state = state_for_update.borrow();
            if !state.active {
                return;
            }
            let Some(start) = state.start else {
                return;
            };
            let end = (start.0 + offset_x, start.1 + offset_y);
            rubberband_rect_for_update.set(Some(folder_drag_rectangle(start, end)));
            rubberband_for_update.set_visible(true);
            rubberband_for_update.queue_draw();
            let mut bounds = Vec::new();
            let mut tiles = Vec::new();
            collect_tiles(root_for_update.upcast_ref(), &mut tiles);
            for tile in tiles.iter() {
                if !tile.is_mapped() || tile.height() <= 0 {
                    continue;
                }
                let Some(photo) = tile.imp().photo.borrow().as_ref().cloned() else {
                    continue;
                };
                let Some(position) = state.id_positions.get(&photo.id()).copied() else {
                    continue;
                };
                let Some(rect) = tile.compute_bounds(&root_for_update) else {
                    continue;
                };
                bounds.push(FolderTileBounds {
                    position,
                    x: rect.x() as f64,
                    y: rect.y() as f64,
                    width: rect.width() as f64,
                    height: rect.height() as f64,
                });
            }
            let mut positions = folder_dragged_positions(&bounds, start, end);
            if state.control {
                for id in &state.base_ids {
                    if let Some(position) = state.id_positions.get(id) {
                        positions.push(*position);
                    }
                }
                positions.sort_unstable();
                positions.dedup();
            }
            positions
        };
        {
            let mut state = state_for_update.borrow_mut();
            if state.last == hit {
                return;
            }
            state.last = hit.clone();
        }
        selection_for_update.unselect_all();
        for position in &hit {
            selection_for_update.select_item(*position, false);
        }
    });

    let state_for_end = drag_state.clone();
    let root_for_end = folder_root.clone();
    let rubberband_for_end = rubberband.clone();
    let rubberband_rect_for_end = rubberband_rect.clone();
    drag.connect_drag_end(move |_, _, _| {
        root_for_end.set_cursor_from_name(None);
        rubberband_rect_for_end.set(None);
        rubberband_for_end.set_visible(false);
        rubberband_for_end.queue_draw();
        state_for_end.borrow_mut().clear();
    });

    // Group the click and drag gestures so a click that turns into a drag can
    // hand the sequence over instead of the click denying the drag (the same
    // coordination GTK's own list widgets rely on for rubberband selection).
    // Both gestures must already belong to the same widget before grouping.
    // Grouping first triggered gtk_gesture_group assertions at startup.
    folder_root.add_controller(drag.clone());
    left_click.group_with(&drag);
    rubberband
}

fn refresh_folder_selection_styles(root: &gtk::ListView, selection: &gtk::MultiSelection) {
    let selected_ids = selected_photo_id_set(selection);
    let mut tiles = Vec::new();
    collect_tiles(root.upcast_ref(), &mut tiles);
    for tile in tiles {
        let selected = tile
            .imp()
            .photo
            .borrow()
            .as_ref()
            .is_some_and(|photo| selected_ids.contains(&photo.id()));
        tile.set_manual_selected(selected);
    }
}

/// Move Folder keyboard focus one photo in `(dx, dy)` and sync the photo
/// MultiSelection. Prefers a realized tile in that direction (so Up/Down match
/// the visual grid, including header gaps); falls back to model order at the
/// viewport edge so the stream can scroll.
fn folder_keyboard_move(
    root: &gtk::ListView,
    selection: &gtk::MultiSelection,
    current_photos: &Rc<RefCell<Vec<PhotoObject>>>,
    dx: f64,
    dy: f64,
) -> bool {
    let root_widget: gtk::Widget = root.clone().upcast();
    let mut tiles = Vec::new();
    collect_tiles(&root_widget, &mut tiles);

    let mut candidates = Vec::new();
    for tile in tiles {
        if !tile.is_mapped() || !tile.is_visible() || !tile.can_target() {
            continue;
        }
        let Some(photo) = tile.photo() else {
            continue;
        };
        let Some(bounds) = tile.compute_bounds(&root_widget) else {
            continue;
        };
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            continue;
        }
        let cx = f64::from(bounds.x()) + f64::from(bounds.width()) * 0.5;
        let cy = f64::from(bounds.y()) + f64::from(bounds.height()) * 0.5;
        candidates.push((tile, photo, cx, cy));
    }
    if candidates.is_empty() {
        return false;
    }

    // Anchor: focused tile → selected photo tile → viewport centre.
    let focus = root.root().and_then(|window| window.focus());
    let focus_tile = focus.as_ref().and_then(tile_ancestor);
    let focus_photo_id = focus_tile.as_ref().and_then(|tile| tile.photo().map(|photo| photo.id()));
    let selected_ids = selected_photo_id_set(selection);

    let (anchor_cx, anchor_cy) = if let Some((cx, cy)) = focus_tile.as_ref().and_then(|tile| {
        candidates
            .iter()
            .find(|(candidate, ..)| candidate == tile)
            .map(|(_, _, cx, cy)| (*cx, *cy))
    }) {
        (cx, cy)
    } else if let Some((_, _, cx, cy)) = candidates
        .iter()
        .find(|(_, photo, ..)| selected_ids.contains(&photo.id()))
    {
        (*cx, *cy)
    } else {
        (
            f64::from(root.width()) * 0.5,
            f64::from(root.height()) * 0.5,
        )
    };

    let best = candidates
        .iter()
        .filter_map(|entry @ (tile, photo, cx, cy)| {
            let ax = cx - anchor_cx;
            let ay = cy - anchor_cy;
            if focus_photo_id == Some(photo.id())
                && focus_tile.as_ref().is_some_and(|focus| focus == tile)
            {
                return None;
            }
            let along = if dx != 0.0 { ax } else { ay };
            let across = if dx != 0.0 { ay } else { ax };
            // Require real progress on the primary axis; prefer same-row/column.
            if along * if dx != 0.0 { dx } else { dy } <= 1.0 {
                return None;
            }
            let score = along.abs() + across.abs() * 4.0;
            Some((score, entry))
        })
        .min_by(|left, right| left.0.total_cmp(&right.0));

    if let Some((_, (tile, photo, _, _))) = best {
        if let Some(position) = position_for_photo(selection, current_photos, photo.id()) {
            selection.unselect_all();
            selection.select_item(position, true);
        }
        tile.grab_focus();
        return true;
    }

    // Viewport edge: step the photo model and reveal the destination tile.
    let photos = current_photos.borrow();
    if photos.is_empty() {
        return false;
    }
    let current_id = focus_photo_id.or_else(|| {
        candidates
            .iter()
            .find(|(_, photo, ..)| selected_ids.contains(&photo.id()))
            .map(|(_, photo, ..)| photo.id())
    });
    // Prefer the realized row length; otherwise fall back to a single step.
    let row_len = candidates
        .iter()
        .filter(|(_, _, _, cy)| (cy - anchor_cy).abs() < 8.0)
        .count();
    let columns = row_len.max(1);
    let current_pos = current_id
        .and_then(|id| photos.iter().position(|photo| photo.id() == id))
        .unwrap_or_else(|| {
            selected_ids
                .iter()
                .find_map(|id| photos.iter().position(|photo| photo.id() == *id))
                .unwrap_or(0)
        });
    let next = if dx < 0.0 {
        match current_pos.checked_sub(1) {
            Some(next) => next,
            None => return false,
        }
    } else if dx > 0.0 {
        let next = current_pos + 1;
        if next >= photos.len() {
            return false;
        }
        next
    } else if dy < 0.0 {
        match current_pos.checked_sub(columns) {
            Some(next) => next,
            None => return false,
        }
    } else {
        let next = current_pos + columns;
        if next >= photos.len() {
            // Near the end: allow a one-step walk to the final photo.
            if current_pos + 1 < photos.len() && columns > 1 {
                current_pos + 1
            } else {
                return false;
            }
        } else {
            next
        }
    };
    let photo_id = photos[next].id();
    drop(photos);
    if let Some(position) = position_for_photo(selection, current_photos, photo_id) {
        selection.unselect_all();
        selection.select_item(position, true);
    }
    if let Some(row) = folder_row_index_for_photo_id(root, photo_id) {
        root.scroll_to(row, gtk::ListScrollFlags::FOCUS, None);
    }
    let root_for_timer = root.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
        let mut revealed = Vec::new();
        collect_tiles(root_for_timer.upcast_ref(), &mut revealed);
        if let Some(tile) = revealed.into_iter().find(|tile| {
            tile.photo()
                .as_ref()
                .is_some_and(|photo| photo.id() == photo_id)
        }) {
            tile.grab_focus();
        }
        glib::ControlFlow::Break
    });
    true
}

fn position_for_photo(
    selection: &gtk::MultiSelection,
    current_photos: &Rc<RefCell<Vec<PhotoObject>>>,
    photo_id: i64,
) -> Option<u32> {
    if let Some(position) = current_photos
        .borrow()
        .iter()
        .position(|photo| photo.id() == photo_id)
    {
        return Some(position as u32);
    }
    let model = selection.model()?;
    (0..model.n_items()).find(|&position| {
        model
            .item(position)
            .and_downcast::<PhotoObject>()
            .is_some_and(|photo| photo.id() == photo_id)
    })
}

fn folder_row_index_for_photo_id(root: &gtk::ListView, photo_id: i64) -> Option<u32> {
    let model = root.model()?;
    for position in 0..model.n_items() {
        let Some(row) = model.item(position).and_downcast::<FolderRowObject>() else {
            continue;
        };
        if row.contains_photo(photo_id) {
            return Some(position);
        }
    }
    None
}

/// Nearest `SquareTile` ancestor of a picked widget, if any.
fn tile_ancestor(widget: &gtk::Widget) -> Option<SquareTile> {
    let mut current = Some(widget.clone());
    while let Some(candidate) = current {
        if let Ok(tile) = candidate.clone().downcast::<SquareTile>() {
            return Some(tile);
        }
        current = candidate.parent();
    }
    None
}

/// Resolve a point inside the Folder ListView to the bound SquareTile under it.
/// Folder rows now contain direct tile children, so GTK's normal `pick` result
/// is sufficient; there is no nested FlowBox child to resolve manually.
fn resolve_folder_tile(root: &gtk::ListView, x: f64, y: f64) -> Option<SquareTile> {
    let picked = root.pick(x, y, gtk::PickFlags::DEFAULT)?;
    if picked_offline_badge(&picked) {
        return None;
    }
    let tile = tile_ancestor(&picked)?;
    if tile.imp().photo.borrow().is_some() {
        Some(tile)
    } else {
        None
    }
}
