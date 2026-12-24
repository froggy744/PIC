/// A panel beside the gallery whose slide holds the wall's width. Each has
/// its own hold (a bit), so one ending never releases the other's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SlidingPanel {
    Sidebar = 1,
    Properties = 2,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PhotoLayout {
    #[default]
    Grid,
    PhotoWall,
    Masonry,
    Honeycomb,
}

#[derive(Default)]
struct PhotoWallState {
    generation: u64,
    layout: photo_wall_layout::PhotoWallLayout,
}

impl SectionedFolderView {
    fn is_wall(&self) -> bool {
        // Aspect-based views share the virtual tile surface and interactions.
        self.layout_mode.get() != PhotoLayout::Grid
    }

    fn calculate_wall_geometry(&self, width: i32) {
        let target = self.tile_width.get();
        let caption = 0;
        if self.geometry_width.get() == width && self.geometry_row_height.get() == target + caption
        {
            return;
        }
        // Width-only change with unchanged membership and tile size: do NOT
        // refit. The wall behaves like a resized picture; rows, membership and
        // viewport stay exactly as they were and only the scale changes.
        let old_width = self.geometry_width.get();
        if self.layout_mode.get() != PhotoLayout::Honeycomb
            && old_width > 1
            && old_width != width
            && self.geometry_row_height.get() == target + caption
            && !self.wall_state.borrow().layout.rows.is_empty()
        {
            if self.scale_wall_geometry(width) {
                return;
            }
        }
        let resize_anchor = if self.layout_mode.get() == PhotoLayout::Honeycomb
            && old_width > 1
            && old_width != width
        {
            self.honeycomb_width_anchor.get().and_then(|(id, offset)| {
                self.current_photos.borrow().iter().position(|photo| photo.id() == id)
                    .map(|index| (index, offset))
            }).or_else(|| self.scroll.borrow().as_ref().and_then(|scroll| {
                let value = scroll.vadjustment().value();
                let state = self.wall_state.borrow();
                let row = state.layout.rows.partition_point(|row| row.y < value);
                state
                    .layout
                    .rows
                    .get(row)
                    .and_then(|row| state.layout.items.get(row.item_range.start))
                    .map(|item| (item.photo_index, item.y - value))
            }))
        } else {
            None
        };
        let photos = self.current_photos.borrow();
        let ratios = photos
            .iter()
            .map(PhotoObject::photo_wall_aspect_ratio)
            .collect::<Vec<_>>();
        let sections = if self.group_mode.get().in_flow_sections() {
            self.group_ranges
                .borrow()
                .iter()
                .map(|range| photo_wall_layout::PhotoWallSection {
                    photo_range: range.start..range.end,
                    header_height: SECTIONED_HEADER_HEIGHT,
                })
                .collect::<Vec<_>>()
        } else {
            vec![photo_wall_layout::PhotoWallSection {
                photo_range: 0..photos.len(),
                header_height: 0.0,
            }]
        };
        let layout = if self.layout_mode.get() == PhotoLayout::Honeycomb {
            photo_wall_layout::PhotoWallLayout::calculate_honeycomb(
                photos.len(),
                &sections,
                width,
                target,
                if self.honeycomb_borderless.get() {
                    0.0
                } else {
                    honeycomb::GAP
                },
            )
        } else if self.layout_mode.get() == PhotoLayout::Masonry {
            photo_wall_layout::PhotoWallLayout::calculate_masonry(&ratios, &sections, width, target)
        } else {
            photo_wall_layout::PhotoWallLayout::calculate(
                &ratios,
                &sections,
                width as f64,
                target as f64,
                caption as f64,
            )
        };
        self.geometry.replace(
            layout
                .sections
                .iter()
                .map(|section| SectionedFolderGeometry {
                    header_y: section.header_y,
                    first_photo_y: section.first_photo_y,
                    end_y: section.end_y,
                })
                .collect(),
        );
        self.total_height.set(layout.total_height);
        let mut state = self.wall_state.borrow_mut();
        state.generation = state.generation.wrapping_add(1);
        state.layout = layout;
        self.geometry_width.set(width);
        self.geometry_row_height.set(target + caption);
        let mapped = resize_anchor
            .and_then(|(index, offset)| state.layout.item(index).map(|item| item.y - offset));
        drop(state);
        drop(photos);
        if let (Some(value), Some(scroll)) = (mapped, self.scroll.borrow().as_ref()) {
            let adj = scroll.vadjustment();
            let page = adj.page_size();
            let upper = self.total_height.get().ceil().max(page);
            adj.configure(
                value.clamp(adj.lower(), (upper - page).max(adj.lower())),
                adj.lower(),
                upper,
                adj.step_increment(),
                adj.page_increment(),
                page,
            );
        }
    }

    /// Scale the existing wall geometry to `width` and carry the scroll
    /// position along with it, applied immediately so the very next frame is
    /// already consistent (no dependence on a later GTK allocation).
    fn scale_wall_geometry(&self, width: i32) -> bool {
        let old_width = self.geometry_width.get().max(1);
        let factor = f64::from(width.max(1)) / f64::from(old_width);
        let adjustment = self.scroll.borrow().as_ref().map(|s| s.vadjustment());
        let old_value = adjustment.as_ref().map_or(0.0, |a| a.value());
        self.cancel_scroll_animation();
        let new_value = {
            let mut state = self.wall_state.borrow_mut();
            let mapped = if self.layout_mode.get() == PhotoLayout::Masonry {
                let Some(mapped) = state.layout.resize_masonry(width, old_value) else {
                    return false;
                };
                mapped
            } else {
                state.layout.scale_photo_area(factor, old_value)
            };
            state.generation = state.generation.wrapping_add(1);
            self.geometry.replace(
                state
                    .layout
                    .sections
                    .iter()
                    .map(|section| SectionedFolderGeometry {
                        header_y: section.header_y,
                        first_photo_y: section.first_photo_y,
                        end_y: section.end_y,
                    })
                    .collect(),
            );
            self.total_height.set(state.layout.total_height);
            mapped
        };
        self.geometry_width.set(width);
        if let Some(adjustment) = adjustment {
            // GTK only learns the new content height on the next allocation,
            // so a plain set_value would be clamped against the old upper.
            let page = adjustment.page_size();
            let lower = adjustment.lower();
            let upper = self.total_height.get().ceil().max(page);
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_WALL_SCROLL_MAP old_width={old_width} new_width={width} old_scroll={old_value:.3} mapped={new_value:.3} target={:.3} upper={upper:.3} page={page:.3}",
                    new_value.clamp(lower, (upper - page).max(lower)),
                );
            }
            adjustment.configure(
                new_value.clamp(lower, (upper - page).max(lower)),
                lower,
                upper,
                adjustment.step_increment(),
                adjustment.page_increment(),
                page,
            );
        }
        true
    }

    fn wall_vertical_neighbor(&self, index: u32, direction: i32) -> Option<u32> {
        let state = self.wall_state.borrow();
        if self.layout_mode.get() == PhotoLayout::Masonry {
            return state.layout.masonry_vertical_neighbor(index as usize, direction)
                .map(|i| i as u32);
        }
        let item = state.layout.item(index as usize)?;
        let row = if direction < 0 {
            item.row.checked_sub(1)?
        } else {
            item.row + 1
        };
        let row = state.layout.rows.get(row)?;
        let center = item.x + item.width * 0.5;
        state.layout.items[row.item_range.clone()]
            .iter()
            .min_by(|a, b| {
                (a.x + a.width * 0.5 - center)
                    .abs()
                    .total_cmp(&(b.x + b.width * 0.5 - center).abs())
            })
            .map(|item| item.photo_index as u32)
    }

    /// Left/Right target. Grid, Photo Wall and Honeycomb place photos in
    /// order along rows, so the next photo is the one beside it; Masonry
    /// asks its columns which tile is beside it on screen.
    fn horizontal_neighbor(&self, index: u32, direction: i32, count: u32) -> Option<u32> {
        if self.layout_mode.get() == PhotoLayout::Masonry {
            if let Some(next) = self
                .wall_state
                .borrow()
                .layout
                .masonry_horizontal_neighbor(index as usize, direction)
            {
                return Some(next as u32);
            }
            if self.wall_state.borrow().layout.item(index as usize).is_some() {
                return None;
            }
        }
        if direction < 0 {
            index.checked_sub(1)
        } else {
            index.checked_add(1).filter(|&next| next < count)
        }
    }

    fn wall_index_for_y(&self, y: f64) -> Option<usize> {
        let state = self.wall_state.borrow();
        if self.layout_mode.get() == PhotoLayout::Masonry {
            let rows = state.layout.visible_row_indices(y, y + 1.0);
            return rows.first().map(|&row| state.layout.items[row].photo_index)
                .or_else(|| state.layout.items.last().map(|item| item.photo_index));
        }
        let row = state
            .layout
            .rows
            .partition_point(|row| row.y + row.block_height <= y);
        let row = state
            .layout
            .rows
            .get(row)
            .or_else(|| state.layout.rows.last())?;
        Some(state.layout.items.get(row.item_range.start)?.photo_index)
    }

    fn wall_photo_for_y(&self, y: f64) -> Option<PhotoObject> {
        self.current_photos
            .borrow()
            .get(self.wall_index_for_y(y)?)
            .cloned()
    }

    fn defer_restore_anchor(
        self: &Rc<Self>,
        anchor: ViewAnchor,
        on_complete: Option<Rc<dyn Fn()>>,
    ) {
        let generation = self.wall_state.borrow().generation;
        let restore_generation = self.photo_restore_generation.get();
        let weak = Rc::downgrade(self);
        let attempts = Cell::new(0);
        self.root.add_tick_callback(move |_, _| {
            let Some(surface) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if surface.wall_state.borrow().generation != generation
                || (surface.layout_mode.get() == PhotoLayout::Honeycomb
                    && surface.photo_restore_generation.get() != restore_generation)
            {
                return glib::ControlFlow::Break;
            }
            attempts.set(attempts.get() + 1);
            let restored = surface.restore_anchor(anchor.photo_id, anchor.viewport_y_offset);
            if restored || attempts.get() >= 12 {
                if !restored {
                    crate::nav_transition_trace!(
                        "stage=layout_anchor_restore_exhausted mode={:?} attempts={}",
                        surface.layout_mode.get(), attempts.get(),
                    );
                }
                if let Some(on_complete) = on_complete.as_ref() {
                    on_complete();
                }
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn wall_center_anchor(&self) -> Option<(i64, f64)> {
        let scroll = self.scroll.borrow().as_ref()?.clone();
        let adjustment = scroll.vadjustment();
        // PIC_HONEYCOMB_INSPECTOR_EASE_V1: the viewport centre may fall in a
        // gap between staggered Honeycomb rows. wall_photo_for_y() then returns
        // None and inspector resizing has no stable photo to preserve.
        if self.layout_mode.get() == PhotoLayout::Honeycomb {
            let centre = adjustment.value() + adjustment.page_size() * 0.5;
            let wall = self.wall_state.borrow();
            let rows = &wall.layout.rows;
            if rows.is_empty() {
                return None;
            }
            let row = rows.partition_point(|row| row.y + row.block_height < centre)
                .min(rows.len() - 1);
            let chosen = rows.get(row)?;
            let item = wall.layout.items.get(chosen.item_range.start)?;
            let id = self.current_photos.borrow().get(item.photo_index)?.id();
            return Some((id, item.y - adjustment.value()));
        }
        let photo = self.wall_photo_for_y(adjustment.value() + adjustment.page_size() * 0.5)?;
        let index = self
            .current_photos
            .borrow()
            .iter()
            .position(|item| item.id() == photo.id())?;
        Some((
            photo.id(),
            self.y_for_index(index as u32)? - adjustment.value(),
        ))
    }

    fn wall_scroll_to(self: &Rc<Self>, index: u32, header: bool, center: bool) -> bool {
        self.refresh();
        let Some(scroll) = self.scroll.borrow().as_ref().cloned() else {
            return false;
        };
        let state = self.wall_state.borrow();
        let Some(item) = state.layout.item(index as usize) else {
            return false;
        };
        let y = if header {
            state.layout.sections[item.section].header_y
        } else {
            item.y
        };
        let height = if header {
            SECTIONED_HEADER_HEIGHT
        } else {
            state.layout.rows[item.row].block_height
        };
        let adjustment = scroll.vadjustment();
        let page = adjustment.page_size();
        if page <= 0.0
            || !sectioned_scroll_extent_is_ready(
                state.layout.total_height,
                page,
                adjustment.upper(),
            )
        {
            return false;
        }
        let target = if center {
            y + height * 0.5 - page * 0.5
        } else if header {
            // A folder destination: its heading at the top with its photos
            // below, as in the Grid layout (#310).
            y
        } else if y < adjustment.value() {
            y
        } else if y + height > adjustment.value() + page {
            y + height - page
        } else {
            adjustment.value()
        };
        drop(state);
        self.cancel_scroll_animation();
        adjustment.set_value(target.clamp(
            adjustment.lower(),
            (adjustment.upper() - page).max(adjustment.lower()),
        ));
        self.refresh();
        true
    }
}

impl Gallery {
    pub fn set_honeycomb_border_width(self: &Rc<Self>, width: u32) {
        if width > 0 {
            self.sectioned_folder
                .honeycomb_border_width
                .set(width.clamp(2, 16) as f64);
        }
        self.set_honeycomb_borderless(width == 0);
        if self.layout() == PhotoLayout::Honeycomb {
            self.sectioned_folder.refresh();
        }
    }

    pub fn set_honeycomb_borderless(self: &Rc<Self>, borderless: bool) {
        if self
            .sectioned_folder
            .honeycomb_borderless
            .replace(borderless)
            == borderless
        {
            return;
        }
        if self.layout() != PhotoLayout::Honeycomb {
            return;
        }
        let anchor = self.capture_view_anchor();
        self.sectioned_folder.invalidate_geometry();
        self.sectioned_folder.refresh();
        if let Some(anchor) = anchor {
            self.restore_view_anchor(anchor);
        }
    }

    pub fn layout(&self) -> PhotoLayout {
        self.sectioned_folder.layout_mode.get()
    }
    pub fn using_virtual_photo_surface(&self) -> bool {
        self.layout() != PhotoLayout::Grid || self.sectioned_grid()
    }

    /// The width the wall is laid out for.
    #[cfg(test)]
    pub(crate) fn wall_width_for_tests(&self) -> i32 {
        self.sectioned_folder.geometry_width.get()
    }

    /// Freeze Photo Wall and Honeycomb geometry while `panel` slides. Once
    /// no panel holds it any more, unfreezing consumes the final viewport
    /// width and preserves the anchor.
    pub fn set_photo_wall_width_frozen(self: &Rc<Self>, panel: SlidingPanel, frozen: bool) {
        let holds = &self.sectioned_folder.wall_width_holds;
        if frozen {
            holds.set(holds.get() | panel as u8);
            if self.layout() == PhotoLayout::Honeycomb
                && !self.sectioned_folder.wall_width_frozen.get()
            {
                self.sectioned_folder.cancel_scroll_animation();
                self.sectioned_folder.cancel_photo_restore();
                self.sectioned_folder.honeycomb_width_anchor
                    .set(self.sectioned_folder.capture_center_anchor());
            }
            if matches!(self.layout(), PhotoLayout::PhotoWall | PhotoLayout::Honeycomb)
                && self.sectioned_folder.geometry_width.get() == 0
            {
                self.sectioned_folder.refresh();
            }
            self.sectioned_folder.wall_width_frozen.set(true);
            return;
        }

        holds.set(holds.get() & !(panel as u8));
        if holds.get() != 0 || !self.sectioned_folder.wall_width_frozen.get() {
            return;
        }
        if !matches!(self.layout(), PhotoLayout::PhotoWall | PhotoLayout::Honeycomb) {
            self.sectioned_folder.wall_width_frozen.set(false);
            self.sectioned_folder.honeycomb_width_anchor.set(None);
            return;
        }

        let honeycomb_before = if self.layout() == PhotoLayout::Honeycomb {
            let view = &self.sectioned_folder;
            let previous = view.live_tiles.borrow().iter()
                .filter_map(|(&index, tile)| tile.position.get().map(|xy| (index, xy)))
                .collect::<std::collections::HashMap<_, _>>();
            let scroll_y = view.scroll.borrow().as_ref()
                .map(|s| s.vadjustment().value()).unwrap_or(0.0);
            Some((previous, scroll_y))
        } else { None };
        self.sectioned_folder.wall_width_frozen.set(false);
        self.sectioned_folder.refresh();
        if self.layout() == PhotoLayout::Honeycomb {
            if let Some((id, offset)) = self.sectioned_folder.honeycomb_width_anchor.take() {
                self.sectioned_folder.cancel_scroll_animation();
                // The new GtkViewport allocation can still be pending at the
                // end of the sidebar slide. restore_anchor() explicitly returns
                // false until GtkAdjustment knows the new content height.
                // Do not silently drop that failure, or the viewport can land
                // several Honeycomb rows away from the photo we started on.
                let _ = self.sectioned_folder.restore_anchor(id, offset);
                let restore_generation = self.sectioned_folder.photo_restore_generation.get();
                let weak = Rc::downgrade(self);
                let frames = Cell::new(0_u8);
                let successful_frames = Cell::new(0_u8);
                self.sectioned_folder.root.add_tick_callback(move |_, _| {
                    let Some(gallery) = weak.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    let view = &gallery.sectioned_folder;
                    // Rapid Properties toggles, layout changes and new restore
                    // requests cancel this callback instead of replaying an
                    // obsolete photo/scroll position.
                    if gallery.layout() != PhotoLayout::Honeycomb
                        || view.wall_width_frozen.get()
                        || view.photo_restore_generation.get() != restore_generation
                    {
                        return glib::ControlFlow::Break;
                    }
                    let frame = frames.get().saturating_add(1);
                    frames.set(frame);
                    if view.restore_anchor(id, offset) {
                        successful_frames.set(successful_frames.get().saturating_add(1));
                        if successful_frames.get() >= 3 {
                            return glib::ControlFlow::Break;
                        }
                    } else {
                        successful_frames.set(0);
                    }
                    if frame >= 60 {
                        eprintln!(
                            "PIC Honeycomb inspector: anchor restore did not settle after 60 frames (photo={id})"
                        );
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            }
        }
        if let Some((before, before_scroll)) = honeycomb_before {
            // The instant logical resize still determines final geometry.
            // Easing is purely a view transform for shared visible tiles.
            self.ease_honeycomb_inspector_tiles(before, before_scroll);
        }
    }

    // Gently reposition surviving tiles following the *single* final inspector
    // reflow. New/recycled photos remain in their correct final locations.
    // Cancel on scroll, rapid toggle, layout change or subsequent geometry work.
    fn ease_honeycomb_inspector_tiles(
        self: &Rc<Self>,
        before: std::collections::HashMap<u32, (f64, f64)>,
        before_scroll: f64,
    ) {
        let surface = &self.sectioned_folder;
        if self.layout() != PhotoLayout::Honeycomb || before.is_empty()
            || !surface.root.settings().is_gtk_enable_animations()
        {
            return;
        }
        let Some(scroll) = surface.scroll.borrow().as_ref().cloned() else { return; };
        let new_scroll = scroll.vadjustment().value();
        let mut moves = Vec::new();
        {
            let tiles = surface.live_tiles.borrow();
            for (&index, tile) in tiles.iter() {
                // Recycled virtual tiles can exist before GTK has allocated
                // their internal GtkOverlay. Do not animate those widgets.
                if !tile.tile.is_mapped() || tile.tile.width() <= 0 || tile.tile.height() <= 0 {
                    continue;
                }
                let (Some(&(old_x, old_y)), Some((end_x, end_y))) =
                    (before.get(&index), tile.position.get())
                else { continue; };
                let start_y = old_y - before_scroll + new_scroll;
                // Avoid animating tiles from distant sections after a large
                // reflow. Such photos are already correctly placed by refresh.
                if (start_y - end_y).abs() > 450.0 || (old_x - end_x).abs() > 450.0 {
                    continue;
                }
                if (start_y - end_y).abs() < 0.5 && (old_x - end_x).abs() < 0.5 {
                    continue;
                }
                moves.push((index, old_x, start_y, end_x, end_y));
            }
        }
        if moves.is_empty() { return; }
        let generation = surface.reflow_animation_generation.get().wrapping_add(1);
        surface.reflow_animation_generation.set(generation);
        let geometry_generation = surface.wall_state.borrow().generation;
        let weak = Rc::downgrade(surface);
        let started = Cell::new(None::<i64>);
        // Start at final logical geometry and animate only the visible widget
        // positions. This never changes the scroll extent or mask crop data.
        surface.root.add_tick_callback(move |_, clock| {
            let Some(surface) = weak.upgrade() else { return glib::ControlFlow::Break; };
            let invalidated = surface.layout_mode.get() != PhotoLayout::Honeycomb
                || surface.wall_width_frozen.get()
                || surface.reflow_animation_generation.get() != generation
                || surface.wall_state.borrow().generation != geometry_generation
                || (scroll.vadjustment().value() - new_scroll).abs() > 2.0;
            let start = started.get().unwrap_or_else(|| {
                let now = clock.frame_time(); started.set(Some(now)); now
            });
            let t = if invalidated { 1.0 } else {
                (clock.frame_time().saturating_sub(start) as f64 / 250_000.0)
                    .clamp(0.0, 1.0)
            };
            let ease = if t < 0.5 { 4.0*t*t*t } else { 1.0 - (-2.0*t + 2.0).powi(3) / 2.0 };
            // No GtkFixed move while its subtree is unallocated. GTK may
            // recycle a tile between the reflow snapshot and this frame.
            if !surface.root.is_mapped() || surface.root.width() <= 0 || surface.root.height() <= 0 {
                return glib::ControlFlow::Break;
            }
            let tiles = surface.live_tiles.borrow();
            for &(index, start_x, start_y, end_x, end_y) in &moves {
                if let Some(tile) = tiles.get(&index) {
                    if !tile.tile.is_mapped() || tile.tile.width() <= 0 || tile.tile.height() <= 0 {
                        continue;
                    }
                    tile.move_to(&surface.root,
                        start_x + (end_x - start_x) * ease,
                        start_y + (end_y - start_y) * ease);
                }
            }
            if t >= 1.0 { glib::ControlFlow::Break }
            else { glib::ControlFlow::Continue }
        });
    }

    pub(crate) fn honeycomb_viewport_width(&self) -> Option<i32> {
        if self.layout() != PhotoLayout::Honeycomb {
            return None;
        }
        let scroll = self.sectioned_folder.scroll.borrow();
        scroll.as_ref().map(|scroll| self.sectioned_folder.viewport_width(scroll))
    }

    /// Lay the wall out afresh for the width it has now. A width-only change
    /// normally rescales the existing wall (columns and rows kept, so a live
    /// window resize never reshuffles photos). A gallery that was first laid
    /// out at a transient width, such as startup before the sidebar takes its
    /// space, would keep that width's columns; call this once its width has
    /// settled, before a saved viewport is restored on it.
    pub fn refit_wall_to_width(&self) {
        if self.layout() == PhotoLayout::Grid {
            return;
        }
        let surface = &self.sectioned_folder;
        surface.invalidate_geometry();
        surface.refresh();
        // GTK only learns the new content height on the next allocation; a
        // viewport restored before then would be clamped to the old range.
        if let Some(scroll) = surface.scroll.borrow().as_ref() {
            let adjustment = scroll.vadjustment();
            let page = adjustment.page_size();
            let lower = adjustment.lower();
            let upper = surface.total_height.get().ceil().max(page);
            adjustment.configure(
                adjustment.value().clamp(lower, (upper - page).max(lower)),
                lower,
                upper,
                adjustment.step_increment(),
                adjustment.page_increment(),
                page,
            );
        }
    }

    pub fn set_layout(self: &Rc<Self>, layout: PhotoLayout) {
        if self.layout() == layout {
            crate::nav_transition_trace!(
                "stage=layout_switch_ignored requested={layout:?} current={:?} group={:?}",
                self.layout(),
                self.group_mode.get()
            );
            return;
        }
        crate::nav_transition_trace!(
            "stage=layout_switch_requested from={:?} to={layout:?} group={:?}",
            self.layout(),
            self.group_mode.get()
        );
        let anchor = self.capture_view_anchor();
        // The wall layouts stop at a smaller maximum than the Grid; keep the
        // Grid's larger size and give it back when the Grid returns.
        let current_width = self.current_zoom_width();
        let chosen_width = if layout == PhotoLayout::Grid {
            self.grid_zoom_width.take().unwrap_or(current_width)
        } else {
            if self.layout() == PhotoLayout::Grid
                && clamp_zoom_for_layout(layout, current_width) != current_width
            {
                self.grid_zoom_width.set(Some(current_width));
            }
            clamp_zoom_for_layout(layout, current_width)
        };
        let layout_generation = self
            .sectioned_folder
            .layout_switch_generation
            .get()
            .wrapping_add(1);
        self.sectioned_folder
            .layout_switch_generation
            .set(layout_generation);
        if let Some(source) = self.zoom_reflow_source.borrow_mut().take() {
            source.remove();
        }
        self.pending_zoom_width.set(None);
        self.zoom_animation_generation
            .set(self.zoom_animation_generation.get().wrapping_add(1));
        self.zoom_anchor_restore_generation
            .set(self.zoom_anchor_restore_generation.get().wrapping_add(1));
        self.stable_zoom_anchor.set(None);
        self.zoom_anchor.set(None);
        self.zoom_animation_layout_width.set(None);
        for (tile, _) in self.zoom_scale_tiles.borrow_mut().drain(..) {
            tile.set_presentation_scale(1.0);
        }
        set_grid_zoom_animation_active(false);
        if chosen_width != self.tile_width.get() {
            self.tile_width.set(chosen_width);
            self.tile_height.set(
                (DEFAULT_TILE_HEIGHT as f64 * chosen_width as f64 / DEFAULT_TILE_WIDTH as f64)
                    .round() as i32,
            );
            (self.on_zoom_changed)(chosen_width);
        }
        self.cancel_resize_flip();
        self.sectioned_folder.cancel_zoom_settle();
        self.sectioned_folder.cancel_scroll_animation();
        self.sectioned_folder.layout_mode.set(layout);
        self.group_header.set_visible(
            self.group_mode.get() != GroupMode::None
                && !self.section_headings_in_flow()
                && !self.group_ranges.borrow().is_empty(),
        );
        self.sectioned_folder.refresh_model();
        if layout == PhotoLayout::Grid {
            let mut tiles = Vec::new();
            collect_tiles(self.root.upcast_ref(), &mut tiles);
            for tile in tiles {
                tile.set_tile_size(self.tile_width.get(), self.tile_height.get());
            }
            self.last_layout_width.set(0);
            self.update_width(
                self.last_layout_width
                    .get()
                    .max(self.folder_sectioned_root.width())
                    .max(self.root.width()),
            );
        }
        if let Some(changed) = self.folder_view_changed.borrow().as_ref() {
            changed(self.sectioned_groups(), true);
        }
        // Publish readiness only AFTER a destination renderer has completed
        // its deferred scroll/anchor restoration, not just after set_layout()
        // changes a mode flag. Stale generation callbacks cannot reveal a
        // newer transition.
        let weak_ready = Rc::downgrade(self);
        let ready: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(gallery) = weak_ready.upgrade() {
                if gallery.sectioned_folder.layout_switch_generation.get() == layout_generation {
                    gallery.layout_presentation_settled_generation.set(layout_generation);
                    crate::nav_transition_trace!(
                        "stage=layout_presentation_ready generation={layout_generation} layout={:?} group={:?} scroll={:.1}",
                        gallery.layout(),
                        gallery.group_mode.get(),
                        gallery.scroll_position(),
                    );
                }
            }
        });
        let model_generation = self.sectioned_folder.model_generation.get();
        let weak = Rc::downgrade(self);
        self.visible_root().add_tick_callback(move |root, _| {
            let Some(gallery) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if gallery.sectioned_folder.layout_switch_generation.get() != layout_generation
                || gallery.layout() != layout
                || gallery.sectioned_folder.model_generation.get() != model_generation
            {
                return glib::ControlFlow::Break;
            }
            if !root.is_mapped() || root.width() <= 1 || root.height() <= 1 {
                return glib::ControlFlow::Continue;
            }
            if gallery.using_virtual_photo_surface() {
                gallery.sectioned_folder.refresh();
            }
            if let Some(anchor) = anchor {
                gallery.restore_view_anchor_with_notify(anchor, Some(ready.clone()));
            } else {
                ready();
            }
            glib::ControlFlow::Break
        });
    }
}

impl Gallery {
    /// Whether the gallery holds exactly these photos, in this order.
    pub(crate) fn shows_photos(&self, ids: &[i64]) -> bool {
        let photos = self.current_photos.borrow();
        photos.len() == ids.len() && photos.iter().zip(ids).all(|(photo, id)| photo.id() == *id)
    }

    /// Show the first photos of a destination whose photos were just handed
    /// to `replace_owned_while_current`: the scroll position still belongs to
    /// the photos before them.
    pub(crate) fn show_from_top(self: &Rc<Self>) {
        // A large set arrives in later turns, and a destination with another
        // layout first puts the old view's position back. Give up after that.
        const MOST_FRAMES: u32 = 120;
        let arrived = Rc::new(Cell::new(!self.stream_building()));
        let waiting = (!arrived.get()).then(|| {
            let arrived = arrived.clone();
            self.store
                .connect_items_changed(move |_, _, _, _| arrived.set(true))
        });
        self.scroll_to_top();
        let layout_generation = self.layout_presentation_generation();
        let model_generation = self.navigation_model_generation();
        let ready = move |gallery: &Self| {
            arrived.get()
                && gallery.layout_presentation_settled_generation.get() >= layout_generation
        };
        if ready(self) {
            return;
        }
        let waiting = Cell::new(waiting);
        let frames = Cell::new(0);
        let weak = Rc::downgrade(self);
        self.visible_root().add_tick_callback(move |_, _| {
            let Some(gallery) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            frames.set(frames.get() + 1);
            let current = gallery.layout_presentation_generation() == layout_generation
                && gallery.navigation_model_generation() == model_generation;
            if current && !ready(&gallery) && frames.get() < MOST_FRAMES {
                return glib::ControlFlow::Continue;
            }
            if let Some(waiting) = waiting.take() {
                gallery.store.disconnect(waiting);
            }
            if current && ready(&gallery) {
                gallery.scroll_to_top();
            }
            glib::ControlFlow::Break
        });
    }

    fn scroll_to_top(&self) {
        if !self.using_virtual_photo_surface() {
            // GtkGridView keeps its own place; moving only the adjustment
            // right after the photos changed lands somewhere else.
            if self.store.n_items() > 0 {
                self.root.scroll_to(0, gtk::ListScrollFlags::NONE, None);
            }
            return;
        }
        self.sectioned_folder.cancel_scroll_animation();
        if let Some(scroll) = self.sectioned_folder.scroll.borrow().as_ref() {
            let adjustment = scroll.vadjustment();
            adjustment.set_value(adjustment.lower());
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ViewAnchor {
    photo_id: i64,
    viewport_y_offset: f64,
}

impl Gallery {
    fn capture_view_anchor(&self) -> Option<ViewAnchor> {
        if self.using_virtual_photo_surface() {
            return self.sectioned_folder.capture_center_anchor().map(
                |(photo_id, viewport_y_offset)| ViewAnchor {
                    photo_id,
                    viewport_y_offset,
                },
            );
        }
        let photo = self.viewport_center_photo()?;
        let mut tiles = Vec::new();
        collect_tiles(self.root.upcast_ref(), &mut tiles);
        let viewport_y_offset = tiles
            .iter()
            .find(|tile| tile.photo().is_some_and(|p| p.id() == photo.id()))
            .and_then(|tile| tile.compute_bounds(&self.root))
            .map(|bounds| bounds.y() as f64)
            .unwrap_or(0.0);
        Some(ViewAnchor {
            photo_id: photo.id(),
            viewport_y_offset,
        })
    }

    fn restore_view_anchor(self: &Rc<Self>, anchor: ViewAnchor) {
        self.restore_view_anchor_with_notify(anchor, None);
    }

    fn restore_view_anchor_with_notify(
        self: &Rc<Self>,
        anchor: ViewAnchor,
        on_complete: Option<Rc<dyn Fn()>>,
    ) {
        if self.using_virtual_photo_surface() {
            self.sectioned_folder.defer_restore_anchor(anchor, on_complete);
            return;
        }
        let generation = self.sectioned_folder.wall_state.borrow().generation;
        let weak = Rc::downgrade(self);
        let attempts = Cell::new(0);
        let root = self.visible_root();
        root.add_tick_callback(move |_, _| {
            let Some(gallery) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if gallery.sectioned_folder.wall_state.borrow().generation != generation {
                return glib::ControlFlow::Break;
            }
            attempts.set(attempts.get() + 1);
            let index = gallery
                .current_photos
                .borrow()
                .iter()
                .position(|photo| photo.id() == anchor.photo_id)
                .or_else(|| {
                    selected_positions(&gallery.selection)
                        .first()
                        .copied()
                        .map(|i| i as usize)
                });
            let Some(index) = index else {
                if let Some(on_complete) = on_complete.as_ref() {
                    on_complete();
                }
                return glib::ControlFlow::Break;
            };
            let id = gallery.current_photos.borrow()[index].id();
            if gallery.using_virtual_photo_surface() {
                if gallery
                    .sectioned_folder
                    .restore_anchor(id, anchor.viewport_y_offset)
                {
                    if let Some(on_complete) = on_complete.as_ref() {
                        on_complete();
                    }
                    return glib::ControlFlow::Break;
                }
            } else {
                let mut tiles = Vec::new();
                collect_tiles(gallery.root.upcast_ref(), &mut tiles);
                if let Some(bounds) = tiles
                    .iter()
                    .find(|tile| tile.photo().is_some_and(|p| p.id() == id))
                    .and_then(|tile| tile.compute_bounds(&gallery.root))
                {
                    if let Some(adjustment) = gallery.root.vadjustment() {
                        let target =
                            adjustment.value() + bounds.y() as f64 - anchor.viewport_y_offset;
                        adjustment.set_value(target.clamp(
                            adjustment.lower(),
                            (adjustment.upper() - adjustment.page_size()).max(adjustment.lower()),
                        ));
                        if let Some(on_complete) = on_complete.as_ref() {
                            on_complete();
                        }
                        return glib::ControlFlow::Break;
                    }
                } else {
                    gallery
                        .root
                        .scroll_to(index as u32, gtk::ListScrollFlags::NONE, None);
                }
            }
            if attempts.get() >= 12 {
                crate::nav_transition_trace!(
                    "stage=layout_anchor_restore_exhausted mode={:?} attempts={}",
                    gallery.layout(), attempts.get(),
                );
                if let Some(on_complete) = on_complete.as_ref() {
                    on_complete();
                }
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn apply_wall_zoom(self: &Rc<Self>, width: i32) {
        let pointer_anchor = if self.layout() == PhotoLayout::Honeycomb {
            self.stable_zoom_anchor.take()
        } else {
            None
        };
        let width = clamp_zoom_for_layout(self.layout(), nearest_zoom_level(width));
        if width == self.tile_width.get() {
            return;
        }
        // A real zoom in a wall layout replaces any Grid size kept from before.
        self.grid_zoom_width.set(None);
        // Calculate final Wall/Masonry positions exactly once. Ease a clipped,
        // fully opaque image from 103% to 100% within each destination cell;
        // never interpolate X/Y or row/column membership.
        let settle = self.sectioned_folder.prepare_wall_zoom_settle();
        let anchor = if self.layout() == PhotoLayout::Honeycomb {
            pointer_anchor
                .filter(|anchor| anchor.kind == ZoomAnchorKind::Pointer)
                .map(|anchor| ViewAnchor {
                    photo_id: anchor.photo_id,
                    viewport_y_offset: anchor.desired_y,
                })
                .or_else(|| self.capture_view_anchor())
        } else {
            self.capture_view_anchor()
        };
        self.sectioned_folder.cancel_scroll_animation();
        self.auto_default_zoom.set(false);
        if let Some(source) = self.zoom_reflow_source.borrow_mut().take() {
            source.remove();
        }
        self.pending_zoom_width.set(None);
        self.tile_width.set(width);
        self.tile_height.set(
            (DEFAULT_TILE_HEIGHT as f64 * width as f64 / DEFAULT_TILE_WIDTH as f64).round() as i32,
        );
        (self.on_zoom_changed)(width);
        self.sectioned_folder.invalidate_geometry();
        self.sectioned_folder.refresh();
        if let (Some(anchor), Some(scroll)) = (
            anchor,
            self.sectioned_folder.scroll.borrow().as_ref().cloned(),
        ) {
            let index = self
                .current_photos
                .borrow()
                .iter()
                .position(|photo| photo.id() == anchor.photo_id);
            if let Some(y) = index.and_then(|index| self.sectioned_folder.y_for_index(index as u32))
            {
                // Commit the new extent and anchor together. Deferring the
                // anchor until a later tick painted the refitted wall at the
                // old scroll position for one frame on every zoom-in step.
                let adjustment = scroll.vadjustment();
                let page = adjustment.page_size();
                let lower = adjustment.lower();
                let upper = self.sectioned_folder.total_height.get().ceil().max(page);
                adjustment.configure(
                    (y - anchor.viewport_y_offset).clamp(lower, (upper - page).max(lower)),
                    lower,
                    upper,
                    adjustment.step_increment(),
                    adjustment.page_increment(),
                    page,
                );
                self.sectioned_folder.refresh();
                // Apply the viewport's translation now, as the resize path
                // does, so its child cannot paint using the previous shift.
                if let Some(viewport) = self
                    .sectioned_folder
                    .root
                    .ancestor(gtk::Viewport::static_type())
                    .and_downcast::<gtk::Viewport>()
                {
                    let (x, y) = viewport
                        .parent()
                        .and_then(|parent| viewport.compute_bounds(&parent))
                        .map(|bounds| (bounds.x().round() as i32, bounds.y().round() as i32))
                        .unwrap_or((0, 0));
                    viewport.size_allocate(
                        &gtk::Allocation::new(x, y, viewport.width(), viewport.height()),
                        viewport.baseline(),
                    );
                }
            }
        }
        self.sectioned_folder.start_wall_zoom_settle(settle);
    }

    fn wall_target_requests(&self, scroll_y: f64, viewport_height: f64, budget: usize) -> usize {
        if budget == 0 {
            return 0;
        }
        let state = self.sectioned_folder.wall_state.borrow();
        let photos = self.current_photos.borrow();
        let mut requests = Vec::new();
        for row in state
            .layout
            .visible_row_indices(scroll_y, scroll_y + viewport_height)
        {
            for item in &state.layout.items[state.layout.rows[row].item_range.clone()] {
                if requests.len() >= budget {
                    break;
                }
                if let Some(photo) = photos.get(item.photo_index) {
                    if let Some(mut request) = photo_presentation_request(photo, true) {
                        request.display_width = self.tile_width.get();
                        if folder_thumbnail_cache_get(&request.key).is_none() {
                            requests.push(request);
                        }
                    }
                }
            }
        }
        crate::thumbnail_display::replace_visible_requests(requests)
    }

    fn wall_apply_cached(&self) -> usize {
        let surface = &self.sectioned_folder;
        let Some(scroll) = surface.scroll.borrow().as_ref().cloned() else {
            return 0;
        };
        let adjustment = scroll.vadjustment();
        let state = surface.wall_state.borrow();
        let tiles = surface.live_tiles.borrow();
        let mut applied = 0;
        for row in state.layout.visible_row_indices(
            adjustment.value(),
            adjustment.value() + adjustment.page_size(),
        ) {
            for item in &state.layout.items[state.layout.rows[row].item_range.clone()] {
                if let Some(tile) = tiles.get(&(item.photo_index as u32)) {
                    if let Some(photo) = tile.tile.photo() {
                        if let Some(key) = photo_presentation_key(&photo) {
                            if let Some(paintable) = folder_thumbnail_cache_get(&key) {
                                tile.tile.apply_presentation_paintable(&key, &paintable);
                                applied += 1;
                            }
                        }
                    }
                }
            }
        }
        applied
    }

    fn wall_prefetch(&self, budget: usize, direction: f64) -> usize {
        let Some(scroll) = self.sectioned_folder.scroll.borrow().as_ref().cloned() else {
            return 0;
        };
        let adjustment = scroll.vadjustment();
        let state = self.sectioned_folder.wall_state.borrow();
        let visible = state.layout.visible_rows(
            adjustment.value(),
            adjustment.value() + adjustment.page_size(),
        );
        let ahead = visible.len().max(1) * 3;
        let band = if direction < 0.0 {
            visible.start.saturating_sub(ahead)..visible.start
        } else {
            visible.end..(visible.end + ahead).min(state.layout.rows.len())
        };
        let photos = self.current_photos.borrow();
        queue_prefetch_photos(band.flat_map(|row| {
            state.layout.items[state.layout.rows[row].item_range.clone()].iter()
                .filter_map(|item| photos.get(item.photo_index))
            }),
            budget,
        )
    }
}
