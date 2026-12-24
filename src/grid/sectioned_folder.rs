const SECTIONED_HEADER_HEIGHT: f64 = 70.0;
const SECTIONED_SIDE_MARGIN: f64 = 20.0;
const SECTIONED_OVERSCAN_PX: f64 = 320.0;
const SECTIONED_TILE_POOL_CAP: usize = 180;
const SECTIONED_HEADER_POOL_CAP: usize = 12;

#[derive(Clone, Copy, Debug)]
struct SectionedFolderGeometry {
    header_y: f64,
    first_photo_y: f64,
    end_y: f64,
}

#[derive(Clone)]
struct SectionedReflowSnapshot {
    old_columns: u32,
    old_geometry: Vec<SectionedFolderGeometry>,
    tile_width: i32,
    tile_height: i32,
    old_scroll_y: f64,
    visual_px: HashMap<u32, f32>,
}

#[derive(Clone)]
struct SectionedFolderTile {
    tile: SquareTile,
    index: Rc<Cell<Option<u32>>>,
    position: Rc<Cell<Option<(f64, f64)>>>,
}

impl SectionedFolderTile {
    fn move_to(&self, root: &gtk::Fixed, x: f64, y: f64) {
        if self.position.get() != Some((x, y)) {
            root.move_(&self.tile, x, y);
            self.position.set(Some((x, y)));
        }
    }
}

fn placed(done: bool) -> Attempt {
    if done {
        Attempt::Placed
    } else {
        Attempt::NotYet
    }
}

fn sectioned_scroll_extent_is_ready(content_height: f64, page_height: f64, upper: f64) -> bool {
    content_height <= page_height + 1.0 || upper + 1.0 >= content_height
}

fn visible_section_span(
    geometry: &[SectionedFolderGeometry],
    top: f64,
    bottom: f64,
) -> std::ops::Range<usize> {
    let start = geometry.partition_point(|section| section.end_y < top);
    let end = geometry.partition_point(|section| section.header_y <= bottom);
    start.min(end)..end
}

fn section_index_for_photo(ranges: &[GroupRange], photo_index: usize) -> Option<usize> {
    let index = ranges.partition_point(|range| range.end <= photo_index);
    ranges
        .get(index)
        .filter(|range| photo_index >= range.start && photo_index < range.end)
        .map(|_| index)
}

fn vertical_navigation_target(
    ranges: &[GroupRange],
    current: u32,
    columns: u32,
    preferred_column: u32,
    direction: i32,
) -> Option<u32> {
    let columns = columns.max(1) as usize;
    let section = section_index_for_photo(ranges, current as usize)?;
    let current_range = ranges.get(section)?;
    let local = current as usize - current_range.start;
    let row = local / columns;

    let pick_row = |range: &GroupRange, row: usize| -> Option<u32> {
        let count = range.end.saturating_sub(range.start);
        if count == 0 {
            return None;
        }
        let row_start = row.saturating_mul(columns);
        if row_start >= count {
            return None;
        }
        let row_len = (count - row_start).min(columns);
        let column = (preferred_column as usize).min(row_len.saturating_sub(1));
        Some((range.start + row_start + column) as u32)
    };

    if direction < 0 {
        if row > 0 {
            return pick_row(current_range, row - 1);
        }
        for range in ranges[..section].iter().rev() {
            let count = range.end.saturating_sub(range.start);
            if count == 0 {
                continue;
            }
            return pick_row(range, (count - 1) / columns);
        }
    } else if direction > 0 {
        let count = current_range.end.saturating_sub(current_range.start);
        let last_row = count.saturating_sub(1) / columns;
        if row < last_row {
            return pick_row(current_range, row + 1);
        }
        for range in ranges.iter().skip(section + 1) {
            if range.start < range.end {
                return pick_row(range, 0);
            }
        }
    }
    None
}

fn upper_edge_anchor(
    ranges: &[GroupRange],
    geometry: &[SectionedFolderGeometry],
    scroll_y: f64,
    lower: f64,
    row_height: f64,
) -> Option<(usize, f64)> {
    if scroll_y - lower > row_height {
        return None;
    }
    ranges
        .iter()
        .enumerate()
        .find(|(_, range)| range.start < range.end)
        .and_then(|(section_index, range)| {
            geometry
                .get(section_index)
                .map(|section| (range.start, section.first_photo_y - scroll_y))
        })
}

fn viewport_intersects_row(
    row_top: f64,
    row_height: f64,
    viewport_top: f64,
    viewport_height: f64,
) -> bool {
    viewport_height > 0.0
        && row_height > 0.0
        && row_top < viewport_top + viewport_height
        && row_top + row_height > viewport_top
}

struct SectionedFolderView {
    layout_mode: Cell<PhotoLayout>,
    honeycomb_borderless: Cell<bool>,
    honeycomb_border_width: Cell<f64>,
    honeycomb_clip: RefCell<Option<honeycomb_surface::Clip>>,
    honeycomb_reparenting: Cell<bool>,
    honeycomb_old_hpolicy: Cell<Option<gtk::PolicyType>>,
    group_mode: Rc<Cell<GroupMode>>,
    wall_state: RefCell<PhotoWallState>,
    model_generation: Cell<u64>,
    model_refresh_pending: Cell<bool>,
    // While Open in Folder builds its destination model, keep the old scroll
    // position from realizing a second, immediately discarded set of tiles.
    pending_exact_photo_reveal: Cell<Option<i64>>,
    layout_switch_generation: Cell<u64>,
    root: gtk::Fixed,
    spacer: gtk::Box,
    current_photos: Rc<RefCell<Vec<PhotoObject>>>,
    favorite_indicators_visible: Rc<Cell<bool>>,
    group_ranges: Rc<RefCell<Vec<GroupRange>>>,
    selection: gtk::MultiSelection,
    current_columns: Rc<Cell<u32>>,
    tile_width: Rc<Cell<i32>>,
    tile_height: Rc<Cell<i32>>,
    fit_whole_photo: Rc<Cell<bool>>,
    show_file_names: Rc<Cell<bool>>,
    raw_jpeg_pair_folders: Rc<RefCell<HashSet<i64>>>,
    raw_jpeg_mode: Rc<Cell<crate::image_format::RawJpegPairMode>>,
    raw_jpeg_mode_changed:
        Rc<RefCell<Option<Rc<dyn Fn(crate::image_format::RawJpegPairMode)>>>>,
    zoom_animations_enabled: Rc<Cell<bool>>,
    activate: Rc<dyn Fn(Vec<PhotoObject>, usize, Option<(gtk::Widget, gtk::gdk::Paintable)>)>,
    context_menu: Rc<dyn Fn(PhotoObject, gtk::Widget, f64, f64)>,
    unavailable: Rc<dyn Fn(PhotoObject, gtk::Widget)>,
    collage_mode: Rc<Cell<bool>>,
    collage_ids: Rc<RefCell<HashSet<i64>>>,
    search_single_click: Rc<Cell<bool>>,
    rubberband: gtk::DrawingArea,
    scroll: RefCell<Option<gtk::ScrolledWindow>>,
    geometry: RefCell<Vec<SectionedFolderGeometry>>,
    // During temporary sidebar hover/autohide, Photo Wall must keep using
    // its last stable justified-row width instead of chasing every animated
    // OverlaySplitView allocation.
    wall_width_frozen: Cell<bool>,
    /// The `SlidingPanel`s the width is frozen for.
    wall_width_holds: Cell<u8>,
    honeycomb_width_anchor: Cell<Option<(i64, f64)>>,
    geometry_width: Cell<i32>,
    geometry_columns: Cell<u32>,
    geometry_row_height: Cell<i32>,
    total_height: Cell<f64>,
    live_tiles: RefCell<HashMap<u32, SectionedFolderTile>>,
    tile_pool: RefCell<VecDeque<SectionedFolderTile>>,
    live_headers: RefCell<HashMap<usize, gtk::Label>>,
    header_pool: RefCell<VecDeque<gtk::Label>>,
    live_pair_buttons: RefCell<HashMap<usize, gtk::Button>>,
    pair_button_pool: RefCell<VecDeque<gtk::Button>>,
    selection_anchor: Rc<Cell<Option<u32>>>,
    keyboard_preferred_column: Rc<Cell<Option<u32>>>,
    scroll_animation_generation: Cell<u64>,
    /// The photo of the last `capture_center_anchor`.
    center_anchor_photo: Cell<Option<i64>>,
    restores: Rc<viewport_restore::Requests>,
    reflow_animation_generation: Cell<u64>,
    // Wall/Masonry zoom changes layout once; only tile paint scale animates.
    wall_zoom_active: Cell<bool>,
    wall_zoom_scale: Cell<f32>,
    reflow_active: Cell<bool>,
    preserve_headers_during_reflow: Cell<bool>,
    /// Last Honeycomb mask generation this view published.
    mask_generation: Cell<u64>,
}

impl SectionedFolderView {
    fn new(
        current_photos: Rc<RefCell<Vec<PhotoObject>>>,
        favorite_indicators_visible: Rc<Cell<bool>>,
        group_ranges: Rc<RefCell<Vec<GroupRange>>>,
        group_mode: Rc<Cell<GroupMode>>,
        selection: gtk::MultiSelection,
        current_columns: Rc<Cell<u32>>,
        tile_width: Rc<Cell<i32>>,
        tile_height: Rc<Cell<i32>>,
        fit_whole_photo: Rc<Cell<bool>>,
        show_file_names: Rc<Cell<bool>>,
        raw_jpeg_pair_folders: Rc<RefCell<HashSet<i64>>>,
        raw_jpeg_mode: Rc<Cell<crate::image_format::RawJpegPairMode>>,
        raw_jpeg_mode_changed:
            Rc<RefCell<Option<Rc<dyn Fn(crate::image_format::RawJpegPairMode)>>>>,
        activate: Rc<dyn Fn(Vec<PhotoObject>, usize, Option<(gtk::Widget, gtk::gdk::Paintable)>)>,
        context_menu: Rc<dyn Fn(PhotoObject, gtk::Widget, f64, f64)>,
        unavailable: Rc<dyn Fn(PhotoObject, gtk::Widget)>,
        collage_mode: Rc<Cell<bool>>,
        collage_ids: Rc<RefCell<HashSet<i64>>>,
        zoom_animations_enabled: Rc<Cell<bool>>,
    ) -> Rc<Self> {
        let root = gtk::Fixed::new();
        root.set_hexpand(true);
        root.set_vexpand(false);
        root.set_focusable(true);
        root.add_css_class("sectioned-folder-view");

        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer.set_can_target(false);
        root.put(&spacer, 0.0, 0.0);

        let rubberband = gtk::DrawingArea::new();
        rubberband.set_can_target(false);
        rubberband.set_visible(false);
        rubberband.set_draw_func(|area, context, width, height| {
            paint_rubberband(
                area.upcast_ref(),
                context,
                0.0,
                0.0,
                width as f64,
                height as f64,
            );
        });
        root.put(&rubberband, 0.0, 0.0);

        let view = Rc::new(Self {
            layout_mode: Cell::new(PhotoLayout::Grid),
            honeycomb_borderless: Cell::new(false),
            honeycomb_border_width: Cell::new(5.0),
            honeycomb_clip: RefCell::new(None),
            honeycomb_reparenting: Cell::new(false),
            honeycomb_old_hpolicy: Cell::new(None),
            group_mode,
            wall_state: RefCell::new(PhotoWallState::default()),
            model_generation: Cell::new(0),
            model_refresh_pending: Cell::new(false),
            pending_exact_photo_reveal: Cell::new(None),
            layout_switch_generation: Cell::new(0),
            root,
            spacer,
            current_photos,
            favorite_indicators_visible,
            group_ranges,
            selection,
            current_columns,
            tile_width,
            tile_height,
            fit_whole_photo,
            show_file_names,
            raw_jpeg_pair_folders,
            raw_jpeg_mode,
            raw_jpeg_mode_changed,
            zoom_animations_enabled,
            activate,
            context_menu,
            unavailable,
            collage_mode,
            collage_ids,
            search_single_click: Rc::new(Cell::new(false)),
            rubberband,
            scroll: RefCell::new(None),
            geometry: RefCell::new(Vec::new()),
            wall_width_frozen: Cell::new(false),
            wall_width_holds: Cell::new(0),
            honeycomb_width_anchor: Cell::new(None),
            geometry_width: Cell::new(0),
            geometry_columns: Cell::new(0),
            geometry_row_height: Cell::new(0),
            total_height: Cell::new(1.0),
            live_tiles: RefCell::new(HashMap::new()),
            tile_pool: RefCell::new(VecDeque::new()),
            live_headers: RefCell::new(HashMap::new()),
            header_pool: RefCell::new(VecDeque::new()),
            live_pair_buttons: RefCell::new(HashMap::new()),
            pair_button_pool: RefCell::new(VecDeque::new()),
            selection_anchor: Rc::new(Cell::new(None)),
            keyboard_preferred_column: Rc::new(Cell::new(None)),
            scroll_animation_generation: Cell::new(0),
            center_anchor_photo: Cell::new(None),
            restores: Rc::default(),
            reflow_animation_generation: Cell::new(0),
            wall_zoom_active: Cell::new(false),
            wall_zoom_scale: Cell::new(1.0),
            reflow_active: Cell::new(false),
            preserve_headers_during_reflow: Cell::new(false),
            mask_generation: Cell::new(0),
        });

        let keyboard = gtk::EventControllerKey::new();
        keyboard.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&view);
        keyboard.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(view) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let control = modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK);
            if control && matches!(key, gtk::gdk::Key::a | gtk::gdk::Key::A) {
                view.selection.select_all();
                return glib::Propagation::Stop;
            }
            if control || modifiers.contains(gtk::gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }

            let selected = selected_positions(&view.selection);
            let current = selected.first().copied().unwrap_or(0);
            if matches!(key, gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter) {
                let photos = view.current_photos.borrow().clone();
                if (current as usize) < photos.len() {
                    (view.activate)(photos, current as usize, None);
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }

            let count = view.selection.n_items();
            if count == 0 {
                return glib::Propagation::Proceed;
            }
            let columns = view.current_columns.get().max(1);
            let next = match key {
                gtk::gdk::Key::Left | gtk::gdk::Key::Right => {
                    let direction = if key == gtk::gdk::Key::Left { -1 } else { 1 };
                    let next = view.horizontal_neighbor(current, direction, count);
                    if let Some(next) = next {
                        view.keyboard_preferred_column
                            .set(view.column_for_index(next));
                    }
                    next
                }
                gtk::gdk::Key::Up | gtk::gdk::Key::Down => {
                    let preferred = view
                        .keyboard_preferred_column
                        .get()
                        .or_else(|| view.column_for_index(current))
                        .unwrap_or(0);
                    view.keyboard_preferred_column.set(Some(preferred));
                    let direction = if key == gtk::gdk::Key::Up { -1 } else { 1 };
                    if view.is_wall() {
                        view.wall_vertical_neighbor(current, direction)
                    } else {
                        vertical_navigation_target(
                            &view.group_ranges.borrow(),
                            current,
                            columns,
                            preferred,
                            direction,
                        )
                    }
                }
                _ => return glib::Propagation::Proceed,
            };
            let Some(next) = next else {
                return glib::Propagation::Stop;
            };
            view.selection.select_item(next, true);
            view.selection_anchor.set(Some(next));
            view.smooth_keep_index_in_center_zone(next);
            if let Some(photo) = view.current_photos.borrow().get(next as usize) {
                view.focus_photo(photo.id());
            }
            glib::Propagation::Stop
        });
        view.root.add_controller(keyboard);

        // Before the selection box: GTK runs the gesture added last first, and
        // a held photo's claim only cancels gestures that already began.
        let weak = Rc::downgrade(&view);
        let weak_for_open = weak.clone();
        install_photo_drag(
            view.root.upcast_ref(),
            &view.selection,
            &view.collage_mode,
            Rc::new(move |position, tile| {
                if let Some(view) = weak.upgrade() {
                    view.click_photo(position);
                    if view.search_single_click.get() {
                        view.open_photo(position, tile);
                    }
                }
            }),
            Rc::new(move |position, tile| {
                if let Some(view) = weak_for_open.upgrade() {
                    view.open_photo(position, tile);
                }
            }),
        );

        let drag = gtk::GestureDrag::new();
        drag.set_button(1);
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let drag_start = Rc::new(Cell::new(None::<(f64, f64)>));
        let drag_base = Rc::new(RefCell::new(HashSet::<u32>::new()));

        {
            let weak = Rc::downgrade(&view);
            let drag_start = drag_start.clone();
            let drag_base = drag_base.clone();
            drag.connect_drag_begin(move |gesture, x, y| {
                let Some(view) = weak.upgrade() else {
                    return;
                };
                if view.collage_mode.get() {
                    gesture.set_state(gtk::EventSequenceState::Denied);
                    return;
                }
                drag_start.set(Some((x, y)));
                // Reinsert the band so it snapshots above recycled tiles/headers.
                view.root.remove(&view.rubberband);
                view.root.put(&view.rubberband, x, y);
                let control = gesture
                    .current_event_state()
                    .contains(gtk::gdk::ModifierType::CONTROL_MASK);
                let mut base = drag_base.borrow_mut();
                base.clear();
                if control {
                    base.extend(selected_positions(&view.selection));
                }
                view.rubberband.set_visible(false);
            });
        }

        {
            let weak = Rc::downgrade(&view);
            let drag_start = drag_start.clone();
            let drag_base = drag_base.clone();
            drag.connect_drag_update(move |gesture, dx, dy| {
                if dx.hypot(dy) < DRAG_CLAIM_THRESHOLD {
                    return;
                }
                let Some(view) = weak.upgrade() else {
                    return;
                };
                let Some((sx, sy)) = drag_start.get() else {
                    return;
                };
                gesture.set_state(gtk::EventSequenceState::Claimed);
                // Keep the pointer on photo clicks; show crosshair only during a real drag.
                view.root.set_cursor_from_name(Some("crosshair"));
                let ex = sx + dx;
                let ey = sy + dy;
                let left = sx.min(ex);
                let top = sy.min(ey);
                let right = sx.max(ex);
                let bottom = sy.max(ey);

                view.rubberband
                    .set_size_request((right - left).ceil() as i32, (bottom - top).ceil() as i32);
                view.root.move_(&view.rubberband, left, top);
                view.rubberband.set_visible(true);
                view.rubberband.queue_draw();

                let mut selected = drag_base.borrow().clone();
                for (index, entry) in view.live_tiles.borrow().iter() {
                    let Some(bounds) = entry.tile.compute_bounds(&view.root) else {
                        continue;
                    };
                    let tile_left = f64::from(bounds.x());
                    let tile_top = f64::from(bounds.y());
                    let tile_right = tile_left + f64::from(bounds.width());
                    let tile_bottom = tile_top + f64::from(bounds.height());
                    if tile_right >= left
                        && tile_left <= right
                        && tile_bottom >= top
                        && tile_top <= bottom
                        && (view.layout_mode.get() != PhotoLayout::Honeycomb
                            || honeycomb::intersects_rect(
                                f64::from(bounds.width()),
                                f64::from(bounds.height()),
                                left - tile_left,
                                top - tile_top,
                                right - left,
                                bottom - top,
                            ))
                    {
                        selected.insert(*index);
                    }
                }

                view.selection.unselect_all();
                let mut selected = selected.into_iter().collect::<Vec<_>>();
                selected.sort_unstable();
                for position in selected {
                    view.selection.select_item(position, false);
                }
            });
        }

        {
            let weak = Rc::downgrade(&view);
            let drag_start = drag_start.clone();
            drag.connect_drag_end(move |_, _, _| {
                drag_start.set(None);
                if let Some(view) = weak.upgrade() {
                    view.rubberband.set_visible(false);
                    view.root.set_cursor(None::<&gtk::gdk::Cursor>);
                }
            });
        }
        view.root.add_controller(drag);
        view
    }

    /// A plain click: select the photo alone.
    fn click_photo(&self, position: u32) {
        self.selection.select_item(position, true);
        self.selection_anchor.set(Some(position));
        // A direct click establishes the visual column that Up/Down should
        // keep while crossing short rows and folder headers.
        let columns = self.current_columns.get().max(1);
        let ranges = self.group_ranges.borrow();
        if let Some(range) = section_index_for_photo(&ranges, position as usize)
            .and_then(|section| ranges.get(section))
        {
            let local = position as usize - range.start;
            self.keyboard_preferred_column
                .set(Some((local as u32) % columns));
        }
    }

    /// A double click, or a click on a search result: open the photo.
    fn open_photo(&self, position: u32, tile: &SquareTile) {
        let index = position as usize;
        let photos = self.current_photos.borrow().clone();
        let source = tile.lightbox_transition_source(|| {
            let key = photo_presentation_key(photos.get(index)?)?;
            folder_thumbnail_cache_get(&key)
        });
        (self.activate)(photos, index, source);
    }

    fn root(&self) -> &gtk::Fixed {
        &self.root
    }

    fn set_raw_jpeg_pair_folders(self: &Rc<Self>, folder_ids: HashSet<i64>) {
        self.raw_jpeg_pair_folders.replace(folder_ids);
        self.refresh();
    }

    fn set_raw_jpeg_mode(
        self: &Rc<Self>,
        mode: crate::image_format::RawJpegPairMode,
    ) {
        self.raw_jpeg_mode.set(mode);
        self.refresh();
    }

    fn set_raw_jpeg_mode_changed_handler(
        &self,
        handler: Rc<dyn Fn(crate::image_format::RawJpegPairMode)>,
    ) {
        self.raw_jpeg_mode_changed.replace(Some(handler));
    }

    fn attach_scroll(self: &Rc<Self>, scrolled: &gtk::ScrolledWindow) {
        self.scroll.replace(Some(scrolled.clone()));

        let this = self.clone();
        scrolled
            .vadjustment()
            .connect_value_changed(move |adjustment| {
                if this.is_wall() && std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PIC_WALL_SCROLL_WRITE value={:.3} upper={:.3} page={:.3} geometry_width={}",
                        adjustment.value(),
                        adjustment.upper(),
                        adjustment.page_size(),
                        this.geometry_width.get(),
                    );
                    if std::env::var_os("PICASA_TRACE_SCROLL_STACKS").is_some() {
                        eprintln!("{}", std::backtrace::Backtrace::force_capture());
                    }
                }
                this.refresh();
            });

        let weak = Rc::downgrade(self);
        scrolled
            .hadjustment()
            .connect_value_changed(move |adjustment| {
                if let Some(view) = weak.upgrade() {
                    if view.layout_mode.get() == PhotoLayout::Honeycomb
                        && adjustment.value() != adjustment.lower()
                    {
                        adjustment.set_value(adjustment.lower());
                    }
                }
            });

        // The frame tick runs before GTK allocates the resized viewport.
        // Its adjustment notification arrives after the viewport allocated
        // its child. Update geometry and the mapped scroll, then apply that
        // scroll to the viewport's child allocation before painting.
        let weak = Rc::downgrade(self);
        let weak_scroll = scrolled.downgrade();
        scrolled.hadjustment().connect_changed(move |_| {
            let (Some(surface), Some(scroll)) = (weak.upgrade(), weak_scroll.upgrade()) else {
                return;
            };
            if surface.is_wall()
                && !surface.wall_width_frozen.get()
                && surface.geometry_width.get() > 1
                && surface.viewport_width(&scroll) > 1
                && surface.geometry_width.get() != surface.viewport_width(&scroll)
                && surface.geometry_row_height.get() == surface.tile_width.get()
            {
                let old_width = surface.geometry_width.get();
                let old_scroll = scroll.vadjustment().value();
                surface.refresh();
                if let Some(viewport) = surface.root.ancestor(gtk::Viewport::static_type()).and_downcast::<gtk::Viewport>() {
                    // GtkViewport freezes adjustment notifications while
                    // allocating, and thaws them after positioning its child.
                    // Setting the mapped value here only queues allocation;
                    // finish it synchronously to avoid painting the old shift.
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
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PIC_WALL_ALLOCATION old_width={old_width} allocated_width={} geometry_width={} old_scroll={old_scroll:.3} mapped_scroll={:.3}",
                        scroll.width(),
                        surface.geometry_width.get(),
                        scroll.vadjustment().value(),
                    );
                }
            }
        });

        let this = self.clone();
        let scrolled_for_tick = scrolled.clone();
        let last_width = Rc::new(Cell::new(0_i32));
        let last_width_for_tick = last_width.clone();
        scrolled.add_tick_callback(move |_, _| {
            if this.model_refresh_pending.get() && this.is_wall() {
                this.refresh_model();
            }
            let width = this.viewport_width(&scrolled_for_tick);
            if width > 0 && width != last_width_for_tick.get() {
                last_width_for_tick.set(width);
                // Aspect-based views resize existing geometry inside refresh();
                // Grid only stretches headers here.
                this.refresh();
            }
            if this.is_wall() && this.geometry_width.get() == 0 {
                this.refresh();
            }
            if honeycomb_raster::cached_mask_applies(this.tile_width.get())
                && this.layout_mode.get() == PhotoLayout::Honeycomb
            {
                let top = scrolled_for_tick.vadjustment().value();
                let bottom = top + scrolled_for_tick.vadjustment().page_size();
                let wall = this.wall_state.borrow();
                let mut submitted = 0;
                for tile in this.live_tiles.borrow().values() {
                    let visible = tile
                        .index
                        .get()
                        .and_then(|index| wall.layout.item(index as usize))
                        .is_some_and(|item| item.y < bottom && item.y + item.height > top);
                    if visible && tile.tile.queue_cached_honeycomb_mask_source() {
                        submitted += 1;
                        if submitted >= 3 {
                            break;
                        }
                    }
                }
            }
            glib::ControlFlow::Continue
        });

        self.refresh();
    }

    fn invalidate_geometry(&self) {
        let generation = self.wall_state.borrow().generation.wrapping_add(1);
        self.wall_state.borrow_mut().generation = generation;
        self.geometry_width.set(0);
        self.geometry_columns.set(0);
        self.geometry_row_height.set(0);
    }

    fn geometry_for_current_layout(&self, width: i32) {
        if self.is_wall() {
            // Keep logical geometry stable while a sidebar slides, even as
            // the viewport and its clipping receive intermediate widths.
            let width = if matches!(self.layout_mode.get(), PhotoLayout::PhotoWall | PhotoLayout::Honeycomb)
                && self.wall_width_frozen.get() && self.geometry_width.get() > 0 {
                self.geometry_width.get()
            } else {
                width
            };
            self.calculate_wall_geometry(width);
            return;
        }
        let columns = self.current_columns.get().max(1);
        let range_count = self.group_ranges.borrow().len();
        let row_height_px = self.line_height();

        // Width by itself does not affect section Y positions. Only the number
        // of columns, the photo-row height (tile size plus the filename caption
        // row), or section membership changes vertical geometry. Remember the
        // latest width for diagnostics/header sizing, but avoid rebuilding every
        // frame while the sidebar/window animates.
        if self.geometry_columns.get() == columns
            && self.geometry_row_height.get() == row_height_px
            && self.geometry.borrow().len() == range_count
        {
            self.geometry_width.set(width);
            return;
        }

        let row_height = f64::from(row_height_px);
        let ranges = self.group_ranges.borrow();
        let mut y = 0.0;
        let mut geometry = Vec::with_capacity(ranges.len());

        for range in ranges.iter() {
            let count = range.end.saturating_sub(range.start);
            let rows = count.div_ceil(columns as usize);
            let header_y = y;
            let first_photo_y = header_y + SECTIONED_HEADER_HEIGHT;
            let end_y = first_photo_y + rows as f64 * row_height;
            geometry.push(SectionedFolderGeometry {
                header_y,
                first_photo_y,
                end_y,
            });
            y = end_y;
        }

        self.geometry.replace(geometry);
        self.geometry_width.set(width);
        self.geometry_columns.set(columns);
        self.geometry_row_height.set(row_height_px);
        self.total_height.set(y.max(1.0));
    }

    fn apply_layout_class(&self, tile: &SquareTile) {
        if self.layout_mode.get() == PhotoLayout::Masonry {
            tile.add_css_class("masonry-tile");
        } else {
            tile.remove_css_class("masonry-tile");
        }
        if self.is_wall() {
            tile.add_css_class("photo-wall-tile");
            tile.set_overflow(gtk::Overflow::Hidden);
        } else {
            tile.remove_css_class("photo-wall-tile");
            tile.set_overflow(gtk::Overflow::Visible);
        }
    }

    /// Whether Grid tiles show the whole photo or fill the tile. Similar
    /// photos are always whole: versions are told apart by crop and shape.
    pub(crate) fn content_fit(&self) -> gtk::ContentFit {
        let whole = self.fit_whole_photo.get() || self.group_mode.get() == GroupMode::Similar;
        if whole && !self.is_wall() {
            gtk::ContentFit::Contain
        } else {
            gtk::ContentFit::Cover
        }
    }

    fn make_tile(self: &Rc<Self>) -> SectionedFolderTile {
        let tile = make_folder_tile(
            self.tile_width.get(),
            self.tile_height.get(),
            &self.unavailable,
        );
        tile.set_filename_visible(self.show_file_names.get() && !self.is_wall());
        tile.set_content_fit(self.content_fit());

        let index = Rc::new(Cell::new(None::<u32>));

        let click = gtk::GestureClick::new();
        click.set_button(1);
        let index_for_click = index.clone();
        let selection = self.selection.clone();
        let selection_anchor = self.selection_anchor.clone();
        let photos = self.current_photos.clone();
        let view = Rc::downgrade(self);
        let tile_for_click = tile.clone();
        let self_for_click_collage_mode = self.collage_mode.clone();
        let self_for_click_collage_ids = self.collage_ids.clone();
        let view_search_single_click = self.search_single_click.clone();
        click.connect_pressed(move |gesture, presses, x, y| {
            if !tile_for_click.accepts_point(x, y) {
                return;
            }
            let Some(position) = index_for_click.get() else {
                return;
            };
            if self_for_click_collage_mode.get() {
                let Some(photo) = photos.borrow().get(position as usize).cloned() else {
                    return;
                };
                let mut ids = self_for_click_collage_ids.borrow_mut();
                if ids.remove(&photo.id()) {
                    selection.unselect_item(position);
                } else {
                    ids.insert(photo.id());
                    selection.select_item(position, false);
                }
                selection_anchor.set(Some(position));
                return;
            }
            let state = gesture.current_event_state();
            let control = state.contains(gtk::gdk::ModifierType::CONTROL_MASK);
            let shift = state.contains(gtk::gdk::ModifierType::SHIFT_MASK);

            if shift {
                let selected = selected_positions(&selection);
                let next = folder_selection_after_click(
                    selection.n_items(),
                    &selected,
                    selection_anchor.get(),
                    position,
                    false,
                    true,
                );
                selection.unselect_all();
                for item in next {
                    selection.select_item(item, false);
                }
            } else if control {
                if selection.is_selected(position) {
                    selection.unselect_item(position);
                } else {
                    selection.select_item(position, false);
                }
                selection_anchor.set(Some(position));
            } else if let Some(view) = view.upgrade() {
                view.click_photo(position);
            }

            if presses == 2
                || (presses == 1 && view_search_single_click.get() && !shift && !control)
            {
                if let Some(view) = view.upgrade() {
                    view.open_photo(position, &tile_for_click);
                }
            }
        });
        tile.add_controller(click);

        let right_click = gtk::GestureClick::new();
        right_click.set_button(3);
        right_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let index_for_context = index.clone();
        let selection_for_context = self.selection.clone();
        let photos_for_context = self.current_photos.clone();
        let context_menu = self.context_menu.clone();
        let tile_for_context = tile.clone();
        right_click.connect_pressed(move |gesture, _, x, y| {
            if !tile_for_context.accepts_point(x, y) {
                return;
            }
            let Some(position) = index_for_context.get() else {
                return;
            };
            let Some(photo) = photos_for_context.borrow().get(position as usize).cloned() else {
                return;
            };
            if !selection_for_context.is_selected(position) {
                selection_for_context.select_item(position, true);
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            context_menu(
                photo,
                tile_for_context.clone().upcast::<gtk::Widget>(),
                x,
                y,
            );
        });
        tile.add_controller(right_click);

        SectionedFolderTile {
            tile,
            index,
            position: Rc::new(Cell::new(None)),
        }
    }

    fn viewport_width(&self, scroll: &gtk::ScrolledWindow) -> i32 {
        if self.layout_mode.get() == PhotoLayout::Honeycomb {
            if let Some(viewport) = scroll.child().and_downcast::<gtk::Viewport>() {
                if viewport.width() > 1 {
                    return viewport.width();
                }
            }
        }
        scroll.width().max(1)
    }

    fn sync_honeycomb_viewport(&self, scroll: &gtk::ScrolledWindow) {
        let honeycomb = self.layout_mode.get() == PhotoLayout::Honeycomb;
        if honeycomb == self.honeycomb_clip.borrow().is_some() {
            return;
        }
        self.honeycomb_reparenting.set(true);
        let old_y = scroll.vadjustment().value();
        if honeycomb {
            self.honeycomb_old_hpolicy
                .set(Some(scroll.hscrollbar_policy()));
            scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
            if let Some(viewport) = scroll.child().and_downcast::<gtk::Viewport>() {
                viewport.set_child(None::<&gtk::Widget>);
            }
            scroll.set_child(None::<&gtk::Widget>);
            let clip = honeycomb_surface::Clip::new(&self.root);
            self.honeycomb_clip.replace(Some(clip.clone()));
            scroll.set_child(Some(&clip));
        } else {
            if let Some(clip) = self.honeycomb_clip.take() {
                clip.release();
            }
            scroll.set_child(None::<&gtk::Widget>);
            scroll.set_child(Some(&self.root));
            if let Some(policy) = self.honeycomb_old_hpolicy.take() {
                scroll.set_hscrollbar_policy(policy);
            }
        }
        scroll.vadjustment().set_value(old_y);
        self.honeycomb_reparenting.set(false);
    }

    fn refresh(self: &Rc<Self>) {
        let Some(scrolled) = self.scroll.borrow().as_ref().cloned() else {
            return;
        };
        if self.honeycomb_reparenting.get() {
            return;
        }
        self.sync_honeycomb_viewport(&scrolled);
        let width = self.viewport_width(&scrolled);
        if honeycomb_raster::cached_render_enabled() {
            let generation = honeycomb_raster::update_view_geometry(
                self.layout_mode.get() == PhotoLayout::Honeycomb,
                self.tile_width.get(),
                self.tile_height.get(),
                self.root.scale_factor(),
                if self.honeycomb_borderless.get() {
                    0
                } else {
                    (self.honeycomb_border_width.get() - 2.0).max(0.0).round() as u32
                },
            );
            if generation != self.mask_generation.get() {
                self.mask_generation.set(generation);
                // Queued rasterisations from the previous generation are
                // discarded, so let every tile ask for its mask again instead
                // of waiting forever for a result that will never arrive.
                for entry in self.live_tiles.borrow().values() {
                    entry.tile.release_honeycomb_mask_lookup();
                }
            }
        }
        self.geometry_for_current_layout(width);
        self.spacer
            .set_size_request(width, self.total_height.get().ceil() as i32);

        // The model and scroll extent still need to update so the exact jump
        // can be clamped correctly. Bind tiles only after that jump is applied.
        if self.pending_exact_photo_reveal.get().is_some() && !self.is_wall() {
            return;
        }

        let adjustment = scrolled.vadjustment();
        let top = (adjustment.value() - SECTIONED_OVERSCAN_PX).max(0.0);
        let bottom = adjustment.value() + adjustment.page_size() + SECTIONED_OVERSCAN_PX;
        let columns = self.current_columns.get().max(1);
        let row_height = f64::from(self.line_height());
        let ranges = self.group_ranges.borrow();
        let geometry = self.geometry.borrow();

        let mut wanted_headers = Vec::<usize>::new();
        let mut wanted_tiles = Vec::<(u32, usize, u32, u32)>::new();
        if self.is_wall() {
            let wall = self.wall_state.borrow();
            for row in wall.layout.visible_row_indices(top, bottom) {
                for item in &wall.layout.items[wall.layout.rows[row].item_range.clone()] {
                    wanted_tiles.push((item.photo_index as u32, item.section, row as u32, 0));
                }
            }
            if self.group_mode.get().in_flow_sections() {
                wanted_headers.extend(visible_section_span(&geometry, top, bottom));
            }
        }

        // Section geometry is ordered by Y. Jump to the first section that
        // overlaps the overscan band and stop after its final section instead
        // of copying and scanning the complete folder catalog on every scroll.
        let section_span = visible_section_span(&geometry, top, bottom);
        for section_index in section_span {
            if self.is_wall() {
                break;
            }
            let range = &ranges[section_index];
            let geom = &geometry[section_index];
            wanted_headers.push(section_index);
            let count = range.end.saturating_sub(range.start) as u32;
            if count == 0 {
                continue;
            }
            let start_row = if top <= geom.first_photo_y {
                0
            } else {
                ((top - geom.first_photo_y) / row_height).floor().max(0.0) as u32
            };
            let end_row = (((bottom - geom.first_photo_y) / row_height).ceil().max(0.0) as u32)
                .min(count.div_ceil(columns));

            for row in start_row..end_row {
                let row_start = range.start as u32 + row * columns;
                for col in 0..columns {
                    let index = row_start + col;
                    if index >= range.end as u32 {
                        break;
                    }
                    wanted_tiles.push((index, section_index, row, col));
                }
            }
        }

        let wanted_ids = wanted_tiles
            .iter()
            .map(|item| item.0)
            .collect::<HashSet<_>>();
        let stale = self
            .live_tiles
            .borrow()
            .keys()
            .copied()
            .filter(|index| !wanted_ids.contains(index))
            .collect::<Vec<_>>();
        if !self.reflow_active.get() {
            for index in stale {
                // Unparenting can emit GTK callbacks that refresh the viewport.
                let tile = self.live_tiles.borrow_mut().remove(&index);
                if let Some(tile) = tile {
                    self.root.remove(&tile.tile);
                    tile.tile.set_opacity(1.0);
                    tile.tile.set_presentation_scale(1.0);
                    tile.tile.release_presentation_resources();
                    tile.index.set(None);
                    let mut pool = self.tile_pool.borrow_mut();
                    if pool.len() < SECTIONED_TILE_POOL_CAP {
                        pool.push_back(tile);
                    }
                }
            }
        }

        let photos = self.current_photos.borrow();
        for (index, section_index, row, col) in wanted_tiles {
            let existing = {
                let live = self.live_tiles.borrow();
                live.get(&index).cloned()
            };
            let was_existing = existing.is_some();
            let tile = if let Some(tile) = existing {
                tile
            } else {
                let pooled_tile = self.tile_pool.borrow_mut().pop_front();
                let tile = pooled_tile.unwrap_or_else(|| self.make_tile());
                let Some(photo) = photos.get(index as usize) else {
                    continue;
                };
                tile.tile.set_presentation_scale(1.0);
                tile.index.set(Some(index));
                tile.tile.set_opacity(1.0);
                tile.tile
                    .set_tile_size(self.tile_width.get(), self.tile_height.get());
                tile.tile
                    .set_filename_visible(self.show_file_names.get() && !self.is_wall());
                tile.tile.set_content_fit(self.content_fit());
                tile.tile.set_favorite_indicator_visible(self.favorite_indicators_visible.get());
                // Before the photo: a tile last used in a wall layout would
                // otherwise still hide the caption it gets here.
                self.apply_layout_class(&tile.tile);
                tile.tile.bind_photo_folder_fast(photo, index as usize);
                tile.tile
                    .set_manual_selected(self.selection.is_selected(index));
                self.root.put(&tile.tile, 0.0, 0.0);
                tile.position.set(None);
                self.live_tiles.borrow_mut().insert(index, tile.clone());
                tile
            };

            tile.tile
                .set_honeycomb(self.layout_mode.get() == PhotoLayout::Honeycomb);
            self.apply_layout_class(&tile.tile);
            tile.tile
                .set_filename_visible(self.show_file_names.get() && !self.is_wall());
            tile.tile
                .set_manual_selected(self.selection.is_selected(index));

            // While a reflow is active, the frame-clock callback owns position
            // and size for already-realized tiles. A normal allocation/scroll
            // refresh must not teleport those widgets to their destination.
            // Newly realized overscan tiles still start at their correct target.
            if !self.reflow_active.get() || !was_existing {
                if self.is_wall() {
                    if let Some(item) = self.wall_state.borrow().layout.item(index as usize) {
                        for side in [
                            gtk::PositionType::Left,
                            gtk::PositionType::Right,
                            gtk::PositionType::Top,
                            gtk::PositionType::Bottom,
                        ] {
                            match side {
                                gtk::PositionType::Left => tile.tile.set_margin_start(0),
                                gtk::PositionType::Right => tile.tile.set_margin_end(0),
                                gtk::PositionType::Top => tile.tile.set_margin_top(0),
                                _ => tile.tile.set_margin_bottom(0),
                            }
                        }
                        if self.layout_mode.get() == PhotoLayout::Honeycomb {
                            tile.tile.set_hex_dimensions(
                                item.width,
                                item.height,
                                if self.honeycomb_borderless.get() {
                                    0.0
                                } else {
                                    self.honeycomb_border_width.get()
                                },
                            );
                            tile.tile
                                .set_tile_size(item.width.ceil() as i32, item.height.ceil() as i32);
                        } else {
                            tile.tile
                                .set_tile_size(item.width as i32, item.height as i32);
                        }
                        tile.tile.set_content_fit(gtk::ContentFit::Cover);
                        // Refresh can run again during a scroll or allocation.
                        // Do not erase an ongoing wall zoom's presentation;
                        // geometry always remains the final fixed position.
                        if self.wall_zoom_active.get() {
                            tile.tile.set_presentation_scale(self.wall_zoom_scale.get());
                        } else {
                            tile.tile.set_presentation_scale(1.0);
                        }
                        tile.tile.set_presentation_offset(0.0, 0.0);
                        if honeycomb_raster::cached_mask_applies(self.tile_width.get()) {
                            tile.tile.try_apply_cached_honeycomb_mask();
                        }
                        tile.move_to(&self.root, item.x, item.y);
                    }
                    continue;
                }
                tile.tile.set_margin_start(FOLDER_ITEM_MARGIN);
                tile.tile.set_margin_end(FOLDER_ITEM_MARGIN);
                tile.tile.set_margin_top(FOLDER_ITEM_MARGIN);
                tile.tile.set_margin_bottom(FOLDER_ITEM_MARGIN);
                tile.tile
                    .set_tile_size(self.tile_width.get(), self.tile_height.get());
                let (start_x, gap) = self.horizontal_grid_metrics(self.geometry_width.get());
                let x = start_x + f64::from(col) * (f64::from(self.tile_width.get()) + gap);
                let y = geometry[section_index].first_photo_y + f64::from(row) * row_height;
                tile.move_to(&self.root, x, y);
            }
        }
        drop(photos);

        let wanted_header_ids = wanted_headers.iter().copied().collect::<HashSet<_>>();
        if !self.preserve_headers_during_reflow.get() {
            let stale_headers = self
                .live_headers
                .borrow()
                .keys()
                .copied()
                .filter(|index| !wanted_header_ids.contains(index))
                .collect::<Vec<_>>();
            for index in stale_headers {
                if let Some(label) = self.live_headers.borrow_mut().remove(&index) {
                    self.root.remove(&label);
                    let mut pool = self.header_pool.borrow_mut();
                    if pool.len() < SECTIONED_HEADER_POOL_CAP {
                        pool.push_back(label);
                    }
                }
                if let Some(button) = self.live_pair_buttons.borrow_mut().remove(&index) {
                    self.root.remove(&button);
                    let mut pool = self.pair_button_pool.borrow_mut();
                    if pool.len() < SECTIONED_HEADER_POOL_CAP {
                        pool.push_back(button);
                    }
                }
            }
        }

        // Headings belong to the first tile column, not to the fixed side
        // margin. The tile grid centers itself whenever spare width remains
        // (the smallest zoom levels clamp the column count, so a lot of width
        // is left over in fullscreen), and a margin-pinned title slid away
        // from its own row as the window or zoom level changed (issue #104).
        let (heading_x, _) = if self.is_wall() {
            (SECTIONED_SIDE_MARGIN, 4.0)
        } else {
            self.horizontal_grid_metrics(width)
        };
        let heading_width =
            (width - heading_x.ceil() as i32 - FOLDER_ITEM_MARGIN - SECTIONED_SIDE_MARGIN as i32)
                .max(1);
        for section_index in wanted_headers {
            let existing = {
                let live = self.live_headers.borrow();
                live.get(&section_index).cloned()
            };
            let header_was_existing = existing.is_some();
            let label = if let Some(label) = existing {
                label
            } else {
                let label = self
                    .header_pool
                    .borrow_mut()
                    .pop_front()
                    .unwrap_or_else(|| {
                        let label = gtk::Label::new(None);
                        label.set_xalign(0.0);
                        label.set_yalign(0.5);
                        // Same margin as the tiles: the heading is placed at the
                        // column position, and GTK offsets a child by its margin.
                        label.set_margin_start(FOLDER_ITEM_MARGIN);
                        label.add_css_class("section-heading");
                        label.add_css_class("folder-section-heading");
                        label
                    });
                let range = &ranges[section_index];
                label.set_text(&section_heading(&range.label, range.end.saturating_sub(range.start)));
                self.root.put(&label, heading_x, 0.0);
                self.live_headers
                    .borrow_mut()
                    .insert(section_index, label.clone());
                label
            };
            // Headers survive a photo-model refresh so a focused pair toggle
            // keeps its allocation and focus. Refresh its count in place.
            let range = &ranges[section_index];
            label.set_text(&section_heading(&range.label, range.end.saturating_sub(range.start)));
            label.set_size_request(heading_width, SECTIONED_HEADER_HEIGHT as i32);
            if !self.reflow_active.get() || !header_was_existing {
                self.root
                    .move_(&label, heading_x, geometry[section_index].header_y);
            }

            let range = &ranges[section_index];
            let show_pair_toggle = self
                .raw_jpeg_pair_folders
                .borrow()
                .contains(&range.folder_id);
            let existing_button = {
                let live = self.live_pair_buttons.borrow();
                live.get(&section_index).cloned()
            };
            let button = if let Some(button) = existing_button {
                button
            } else {
                let button = self
                    .pair_button_pool
                    .borrow_mut()
                    .pop_front()
                    .unwrap_or_else(|| {
                        let button = gtk::Button::new();
                        button.add_css_class("flat");
                        button.add_css_class("raw-jpeg-pair-toggle");
                        button.set_tooltip_text(Some(
                            "Cycle both, JPEG or RAW",
                        ));
                        let mode = self.raw_jpeg_mode.clone();
                        let changed = self.raw_jpeg_mode_changed.clone();
                        button.connect_clicked(move |button| {
                            let next = match mode.get() {
                                crate::image_format::RawJpegPairMode::Both => {
                                    crate::image_format::RawJpegPairMode::PreferJpeg
                                }
                                crate::image_format::RawJpegPairMode::PreferJpeg => {
                                    crate::image_format::RawJpegPairMode::PreferRaw
                                }
                                crate::image_format::RawJpegPairMode::PreferRaw => {
                                    crate::image_format::RawJpegPairMode::Both
                                }
                            };
                            mode.set(next);
                            button.set_label(match next {
                                crate::image_format::RawJpegPairMode::Both => "BOTH",
                                crate::image_format::RawJpegPairMode::PreferJpeg => "JPG",
                                crate::image_format::RawJpegPairMode::PreferRaw => "RAW",
                            });
                            if let Some(handler) = changed.borrow().as_ref() {
                                handler(next);
                            }
                        });
                        button
                    });
                self.root.put(&button, 0.0, 0.0);
                self.live_pair_buttons
                    .borrow_mut()
                    .insert(section_index, button.clone());
                button
            };
            button.set_label(match self.raw_jpeg_mode.get() {
                crate::image_format::RawJpegPairMode::Both => "BOTH",
                crate::image_format::RawJpegPairMode::PreferJpeg => "JPG",
                crate::image_format::RawJpegPairMode::PreferRaw => "RAW",
            });
            button.set_visible(show_pair_toggle);
            button.set_size_request(64, 30);
            if show_pair_toggle && (!self.reflow_active.get() || !header_was_existing) {
                self.root.move_(
                    &button,
                    heading_x + f64::from((heading_width - 68).max(0)),
                    geometry[section_index].header_y + 20.0,
                );
            }
        }
        if honeycomb_raster::cached_render_enabled() {
            let (visible_mask_keys, active_mask_keys) =
                if self.layout_mode.get() == PhotoLayout::Honeycomb {
                let viewport_top = scrolled.vadjustment().value();
                let viewport_bottom = viewport_top + scrolled.vadjustment().page_size();
                let wall = self.wall_state.borrow();
                let mut visible = HashSet::new();
                let mut active = HashSet::new();
                for tile in self.live_tiles.borrow().values() {
                    if !tile.tile.is_mapped() {
                        continue;
                    }
                    let Some(key) = tile.tile.current_honeycomb_mask_key() else {
                        continue;
                    };
                    active.insert(key.clone());
                    let in_view = tile
                        .index
                        .get()
                        .and_then(|index| wall.layout.item(index as usize))
                        .is_some_and(|item| {
                            item.y < viewport_bottom && item.y + item.height > viewport_top
                        });
                    if in_view {
                        visible.insert(key);
                    }
                }
                (visible, active)
            } else {
                (HashSet::new(), HashSet::new())
            };
            honeycomb_raster::update_visible_keys(visible_mask_keys, active_mask_keys);
        }
        drop(geometry);
        drop(ranges);
    }

    fn sync_selection(&self) {
        for (index, tile) in self.live_tiles.borrow().iter() {
            tile.tile.set_manual_selected(self.selection.is_selected(*index));
        }
    }

    /// One Grid row's pitch on this surface: the tile with its filename
    /// caption and, for History's rows, their edit caption, plus the row spacing. Every
    /// row position on the surface uses it, so rows and tiles never overlap.
    pub(super) fn line_height(&self) -> i32 {
        folder_line_height(self.tile_height.get(), self.show_file_names.get())
            + history_caption_height(photos_caption_lines(&self.current_photos))
    }

    fn refresh_model(self: &Rc<Self>) {
        self.model_refresh_pending.set(false);
        self.wall_zoom_active.set(false);
        self.wall_zoom_scale.set(1.0);
        self.reflow_animation_generation
            .set(self.reflow_animation_generation.get().wrapping_add(1));
        motion::set_zooming(false);
        self.reflow_active.set(false);
        self.preserve_headers_during_reflow.set(false);
        // A replacement can keep the same numeric positions while changing
        // PhotoObject metadata. Recycle the bounded realized set so every
        // visible tile is rebound exactly once to the current model.
        let live = std::mem::take(&mut *self.live_tiles.borrow_mut());
        for (_, tile) in live {
            self.root.remove(&tile.tile);
            tile.tile.set_opacity(1.0);
            tile.tile.set_presentation_scale(1.0);
            tile.tile.release_presentation_resources();
            tile.index.set(None);
            let mut pool = self.tile_pool.borrow_mut();
            if pool.len() < SECTIONED_TILE_POOL_CAP {
                pool.push_back(tile);
            }
        }
        // Keep the bounded header/button set alive. Removing the focused
        // RAW/JPEG button makes GTK move focus and scroll while the model is
        // rebuilt. refresh() updates labels and recycles only offscreen rows.
        self.invalidate_geometry();
        self.refresh();
    }

    fn capture_reflow_snapshot(&self) -> SectionedReflowSnapshot {
        let mut visual_px = HashMap::new();
        for (index, entry) in self.live_tiles.borrow().iter() {
            visual_px.insert(
                *index,
                entry.tile.presentation_scale() * self.tile_width.get().max(1) as f32,
            );
        }
        SectionedReflowSnapshot {
            old_columns: self.current_columns.get().max(1),
            old_geometry: self.geometry.borrow().clone(),
            tile_width: self.tile_width.get(),
            tile_height: self.tile_height.get(),
            old_scroll_y: self.scroll_position(),
            visual_px,
        }
    }

    fn horizontal_grid_metrics(&self, width: i32) -> (f64, f64) {
        Self::grid_metrics_for(width, self.current_columns.get(), self.tile_width.get())
    }

    fn grid_metrics_for(width: i32, columns: u32, tile_width: i32) -> (f64, f64) {
        let columns = columns.max(1);
        let tile_width = f64::from(tile_width.max(1));
        let width = f64::from(width.max(1));
        let available = (width - SECTIONED_SIDE_MARGIN * 2.0).max(tile_width);
        if columns <= 1 {
            return (((width - tile_width) * 0.5).max(SECTIONED_SIDE_MARGIN), 0.0);
        }

        // Keep the grid visually balanced as the sidebar/window changes width.
        // The old fixed 30px stride left all spare width on the right.
        let raw_gap = (available - tile_width * f64::from(columns))
            / f64::from(columns - 1);
        let gap = raw_gap.clamp(18.0, 54.0);
        let used = tile_width * f64::from(columns)
            + gap * f64::from(columns - 1);
        let start_x = ((width - used) * 0.5).max(SECTIONED_SIDE_MARGIN);
        (start_x, gap)
    }

    fn section_index_for_photo(&self, index: u32) -> Option<usize> {
        if self.is_wall() {
            return self
                .wall_state
                .borrow()
                .layout
                .item(index as usize)
                .map(|item| item.section);
        }
        let ranges = self.group_ranges.borrow();
        section_index_for_photo(&ranges, index as usize)
    }

    /// Apply a section reflow as one deterministic layout change.
    ///
    /// Folder headers are ordinary in-flow section headers, not sticky
    /// overlays. When a visible header exists, preserve its viewport-relative
    /// Y exactly while the ordered photo strip underneath it re-wraps. This is
    /// intentionally non-animated: interpolating section/header geometry made
    /// the title drift while thumbnails appeared to fly between rows.
    fn apply_reflow_without_animation(
        self: &Rc<Self>,
        snapshot: SectionedReflowSnapshot,
        anchor: Option<(i64, f64)>,
    ) {
        self.reflow_animation_generation
            .set(self.reflow_animation_generation.get().wrapping_add(1));
        motion::set_zooming(false);
        self.reflow_active.set(false);
        self.preserve_headers_during_reflow.set(false);

        let header_anchor = self
            .scroll
            .borrow()
            .as_ref()
            .and_then(|scroll| {
                let page = scroll.vadjustment().page_size();
                let top = snapshot.old_scroll_y;
                let bottom = top + page;
                snapshot
                    .old_geometry
                    .iter()
                    .enumerate()
                    // A header is visible when any part of its 70 px box
                    // overlaps the viewport. Checking only header_y missed
                    // partially clipped titles at the top edge and caused the
                    // zoom path to fall back to a photo anchor, making the
                    // visible title jump.
                    .filter(|(_, geom)| {
                        geom.header_y < bottom
                            && geom.header_y + f64::from(SECTIONED_HEADER_HEIGHT) > top
                    })
                    .min_by(|(_, a), (_, b)| {
                        (a.header_y - top)
                            .abs()
                            .partial_cmp(&(b.header_y - top).abs())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|(section, geom)| (section, geom.header_y - top))
            });

        self.invalidate_geometry();
        self.refresh();

        let mut restored_header = false;
        if let Some((section, viewport_y)) = header_anchor {
            let new_header_y = self
                .geometry
                .borrow()
                .get(section)
                .map(|geom| geom.header_y);
            if let (Some(new_header_y), Some(scroll)) =
                (new_header_y, self.scroll.borrow().as_ref().cloned())
            {
                let adjustment = scroll.vadjustment();
                let upper =
                    (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
                let target = (new_header_y - viewport_y)
                    .clamp(adjustment.lower(), upper);
                adjustment.set_value(target);
                self.refresh();
                restored_header = true;

                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PIC_SECTIONED_REFLOW header_stable section={} viewport_y={:.1} old_scroll={:.1} new_scroll={:.1} old_columns={} new_columns={} old_tile={}x{} new_tile={}x{}",
                        section,
                        viewport_y,
                        snapshot.old_scroll_y,
                        target,
                        snapshot.old_columns,
                        self.current_columns.get(),
                        snapshot.tile_width,
                        snapshot.tile_height,
                        self.tile_width.get(),
                        self.tile_height.get(),
                    );
                }
            }
        }

        if !restored_header {
            if let Some((photo_id, offset)) = anchor {
                let restored = self.restore_anchor(photo_id, offset);
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PIC_SECTIONED_REFLOW photo_anchor photo_id={} offset={:.1} restored={} old_columns={} new_columns={}",
                        photo_id,
                        offset,
                        restored,
                        snapshot.old_columns,
                        self.current_columns.get(),
                    );
                }
                if !restored {
                    self.restore_anchor_when_ready(photo_id, offset);
                }
            }
        }

        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_SECTIONED_REFLOW complete animated=false header_anchor={} old_scroll={:.1} final_scroll={:.1} old_columns={} new_columns={}",
                restored_header,
                snapshot.old_scroll_y,
                self.scroll_position(),
                snapshot.old_columns,
                self.current_columns.get(),
            );
        }
    }

    fn animate_reflow(
        self: &Rc<Self>,
        snapshot: SectionedReflowSnapshot,
        anchor: Option<(i64, f64)>,
    ) {
        self.apply_reflow_without_animation(snapshot, anchor);
    }

    fn animate_zoom_reflow(
        self: &Rc<Self>,
        snapshot: SectionedReflowSnapshot,
        anchor: Option<(i64, f64)>,
    ) {
        const ZOOM_SETTLE_US: i64 = 180_000;
        const COLUMN_SETTLE_US: i64 = 220_000;
        const COLUMN_GROW_START: f32 = 0.88;
        const COLUMN_SHRINK_START: f32 = 1.12;

        let old_columns = snapshot.old_columns;
        let old_width = snapshot.tile_width.max(1) as f32;
        let old_visual_px = snapshot.visual_px.clone();
        self.apply_reflow_without_animation(snapshot, anchor);

        self.reflow_animation_generation
            .set(self.reflow_animation_generation.get().wrapping_add(1));
        let generation = self.reflow_animation_generation.get();
        for entry in self.live_tiles.borrow().values() {
            entry.tile.set_presentation_scale(1.0);
        }
        if !self.zoom_animations_enabled.get()
            || !self.root.is_mapped()
            || !self.root.settings().is_gtk_enable_animations()
        {
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_ZOOM_ANIM status=skipped mode=folder_sectioned reason={} from={} to={}",
                    if !self.zoom_animations_enabled.get() { "user_setting_disabled" }
                    else if !self.root.is_mapped() { "unmapped_surface" }
                    else { "gtk_animations_disabled" },
                    old_width, self.tile_width.get(),
                );
            }
            return;
        }
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_ZOOM_ANIM status=started mode=folder_sectioned from={} to={} tiles={} columns={}=>{}",
                old_width, self.tile_width.get(), self.live_tiles.borrow().len(),
                old_columns, self.current_columns.get(),
            );
        }

        let new_columns = self.current_columns.get().max(1);
        let columns_changed = old_columns != new_columns;
        let new_width = self.tile_width.get().max(1) as f32;
        let normal_start = (old_width / new_width).clamp(0.25, 4.0);
        let column_start = if new_columns > old_columns {
            COLUMN_GROW_START
        } else {
            COLUMN_SHRINK_START
        };
        let known = Rc::new(RefCell::new(HashSet::<u32>::new()));
        for (index, entry) in self.live_tiles.borrow().iter() {
            known.borrow_mut().insert(*index);
            entry.tile.set_presentation_scale(if let Some(visual_px) = old_visual_px.get(index) {
                (*visual_px / new_width).clamp(0.25, 4.0)
            } else if columns_changed {
                column_start
            } else {
                normal_start
            });
        }
        motion::set_zooming(true);

        let weak = Rc::downgrade(self);
        let started_at = Cell::new(None);
        self.root.add_tick_callback(move |_, clock| {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if view.reflow_animation_generation.get() != generation
                || !view.zoom_animations_enabled.get()
            {
                return glib::ControlFlow::Break;
            }
            let start_time = started_at.get().unwrap_or_else(|| {
                let now = clock.frame_time();
                started_at.set(Some(now));
                now
            });
            let elapsed = clock.frame_time().saturating_sub(start_time);
            let normal_t = (elapsed as f64 / ZOOM_SETTLE_US as f64).clamp(0.0, 1.0);
            let normal_scale = normal_start
                + (1.0 - normal_start) * ease_in_out_cubic(normal_t) as f32;
            let column_t = (elapsed as f64 / COLUMN_SETTLE_US as f64).clamp(0.0, 1.0);
            let column_scale = column_start
                + (1.0 - column_start) * ease_in_out_cubic(column_t) as f32;

            // Folder virtualization can realize the new edge column after the
            // destination reflow. Enrol those tiles at the current animation
            // scale so they do not pop into view at full size.
            for (index, entry) in view.live_tiles.borrow().iter() {
                let is_new = known.borrow_mut().insert(*index);
                let scale = if let Some(visual_px) = old_visual_px.get(index) {
                    let start = (*visual_px / new_width).clamp(0.25, 4.0);
                    start + (1.0 - start) * ease_in_out_cubic(normal_t) as f32
                } else if columns_changed {
                    column_scale
                } else {
                    normal_scale
                };
                if is_new || (entry.tile.presentation_scale() - 1.0).abs() > 0.001 {
                    entry.tile.set_presentation_scale(scale);
                }
            }

            let duration = if columns_changed {
                ZOOM_SETTLE_US.max(COLUMN_SETTLE_US)
            } else {
                ZOOM_SETTLE_US
            };
            if elapsed >= duration {
                for entry in view.live_tiles.borrow().values() {
                    entry.tile.set_presentation_scale(1.0);
                }
                motion::set_zooming(false);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    /// Prepare a paint-only settle *before* the one-time Wall/Masonry reflow.
    /// No tile moves between its old and new coordinates: scale the image
    /// slightly down into its own clipped cell, without exposing background.
    fn prepare_wall_zoom_settle(&self) -> Option<u64> {
        let generation = self.reflow_animation_generation.get().wrapping_add(1);
        self.reflow_animation_generation.set(generation);

        let enabled = self.zoom_animations_enabled.get()
            && self.root.is_mapped()
            && self.root.settings().is_gtk_enable_animations();
        if !enabled {
            self.wall_zoom_active.set(false);
            self.wall_zoom_scale.set(1.0);
            motion::set_zooming(false);
            for entry in self.live_tiles.borrow().values() {
                entry.tile.set_presentation_scale(1.0);
                entry.tile.set_opacity(1.0);
            }
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_ZOOM_ANIM status=skipped mode=wall reason={}",
                    if !self.zoom_animations_enabled.get() { "user_setting_disabled" }
                    else if !self.root.is_mapped() { "unmapped_surface" }
                    else { "gtk_animations_disabled" },
                );
            }
            return None;
        }

        // Start 3% oversize in either zoom direction. SquareTile clips the
        // image to its destination cell, preventing exposed background/gaps.
        // Preserve the current scale when retargeted during a wheel burst.
        let scale = if self.wall_zoom_active.get() {
            self.wall_zoom_scale.get()
        } else {
            1.03
        };
        self.wall_zoom_scale.set(scale);
        self.wall_zoom_active.set(true);
        Some(generation)
    }

    /// Final geometry is already in place; only the presentation transform
    /// changes during the 180 ms ease. Repeated zooms invalidate prior ticks.
    fn start_wall_zoom_settle(self: &Rc<Self>, generation: Option<u64>) {
        let Some(generation) = generation else {
            return;
        };
        const DURATION_US: i64 = 180_000;
        let from_scale = self.wall_zoom_scale.get();
        let weak = Rc::downgrade(self);
        let started = Cell::new(None::<i64>);
        // The zoom changes the tile geometry, so every queued Honeycomb mask
        // rasterisation would be discarded. Mark the motion so the mask
        // pipeline stops asking for new rasterisations until it settles.
        motion::set_zooming(true);
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_ZOOM_ANIM status=started mode={} tiles={} duration_ms=180 scale_from={:.3} opacity=1.0",
                if self.layout_mode.get() == PhotoLayout::Masonry { "masonry" } else { "photo_wall" },
                self.live_tiles.borrow().len(), from_scale,
            );
        }
        self.root.add_tick_callback(move |_, clock| {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if view.reflow_animation_generation.get() != generation
                || !view.wall_zoom_active.get()
                || !view.is_wall()
            {
                motion::set_zooming(false);
                return glib::ControlFlow::Break;
            }
            let start = started.get().unwrap_or_else(|| {
                let now = clock.frame_time();
                started.set(Some(now));
                now
            });
            let t = (clock.frame_time().saturating_sub(start) as f64
                / DURATION_US as f64).clamp(0.0, 1.0);
            let eased = ease_in_out_cubic(t);
            let scale = from_scale + (1.0 - from_scale) * eased as f32;
            view.wall_zoom_scale.set(scale);
            for entry in view.live_tiles.borrow().values() {
                entry.tile.set_presentation_scale(scale);
            }
            if t >= 1.0 {
                view.wall_zoom_active.set(false);
                view.wall_zoom_scale.set(1.0);
                motion::set_zooming(false);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn cancel_zoom_settle(&self) {
        self.reflow_animation_generation
            .set(self.reflow_animation_generation.get().wrapping_add(1));
        self.wall_zoom_active.set(false);
        self.wall_zoom_scale.set(1.0);
        for entry in self.live_tiles.borrow().values() {
            entry.tile.set_presentation_scale(1.0);
            entry.tile.set_opacity(1.0);
        }
        motion::set_zooming(false);
    }

    fn capture_center_anchor(&self) -> Option<(i64, f64)> {
        if self.is_wall() {
            return self.wall_center_anchor();
        }
        let scrolled = self.scroll.borrow().as_ref()?.clone();
        let adjustment = scrolled.vadjustment();
        let scroll_y = adjustment.value();
        let lower = adjustment.lower();
        let row_height = f64::from(self.line_height());
        if let Some((photo_index, offset)) = upper_edge_anchor(
            &self.group_ranges.borrow(),
            &self.geometry.borrow(),
            scroll_y,
            lower,
            row_height,
        ) {
            // The first photo row stays at the same content Y as tile width
            // changes. Near the upper bound, anchoring the viewport center can
            // request a negative scroll value after zoom and get clamped. Use
            // this invariant row so the existing scroll position is preserved.
            if let Some(photo) = self.current_photos.borrow().get(photo_index) {
                return Some((photo.id(), offset));
            }
        }
        let target = adjustment.value() + adjustment.page_size() * 0.5;
        let columns = self.current_columns.get().max(1);
        let ranges = self.group_ranges.borrow();
        let geometry = self.geometry.borrow();
        let section_index = geometry.partition_point(|geom| geom.end_y <= target);
        if let (Some(range), Some(geom)) = (ranges.get(section_index), geometry.get(section_index))
        {
            if range.start == range.end {
                return None;
            }
            let row = if target <= geom.first_photo_y {
                0
            } else {
                ((target - geom.first_photo_y) / row_height)
                    .floor()
                    .max(0.0) as u32
            };
            let local = (row * columns).min(range.end.saturating_sub(range.start) as u32 - 1);
            let y = geom.first_photo_y + f64::from(row) * row_height;
            // Keep the photo of the capture before while it is still in this
            // row. Taking the row's first photo anew on every column change
            // rounds backwards each time and scrolls up the folder.
            let first = range.start + local as usize;
            let photos = self.current_photos.borrow();
            let row_photos = photos.get(first..(first + columns as usize).min(range.end))?;
            let photo = row_photos
                .iter()
                .find(|photo| Some(photo.id()) == self.center_anchor_photo.get())
                .or_else(|| row_photos.first())?;
            self.center_anchor_photo.set(Some(photo.id()));
            return Some((photo.id(), y - scroll_y));
        }
        None
    }

    fn capture_visible_anchors(&self) -> Vec<(i64, f64)> {
        let Some(scrolled) = self.scroll.borrow().as_ref().cloned() else {
            return Vec::new();
        };
        let adjustment = scrolled.vadjustment();
        let scroll_y = adjustment.value();
        let viewport_bottom = scroll_y + adjustment.page_size();
        let row_height = f64::from(self.line_height());
        let mut anchors = self
            .live_tiles
            .borrow()
            .keys()
            .filter_map(|index| {
                let row_y = self.y_for_index(*index)?;
                if row_y + row_height < scroll_y || row_y > viewport_bottom {
                    return None;
                }
                let photo_id = self.current_photos.borrow().get(*index as usize)?.id();
                Some((photo_id, row_y - scroll_y))
            })
            .collect::<Vec<_>>();
        // Keep the photo nearest the viewport center first. If filtering removes
        // every photo in the partially visible top row, restoring the first
        // survivor can otherwise move the viewport by several rows.
        let viewport_center = adjustment.page_size() * 0.5;
        anchors.sort_by(|left, right| {
            (left.1 - viewport_center)
                .abs()
                .total_cmp(&(right.1 - viewport_center).abs())
        });
        anchors
    }

    fn capture_visible_header_anchor(&self) -> Option<(i64, f64)> {
        let scrolled = self.scroll.borrow().as_ref()?.clone();
        let adjustment = scrolled.vadjustment();
        let scroll_y = adjustment.value();
        let page = adjustment.page_size();
        let ranges = self.group_ranges.borrow();
        let geometry = self.geometry.borrow();
        let focused_section = self.live_pair_buttons.borrow().iter()
            .find_map(|(section, button)| button.has_focus().then_some(*section));
        ranges.iter().zip(geometry.iter()).enumerate()
            .filter_map(|(section, (range, geom))| {
                let offset = geom.header_y - scroll_y;
                (offset + SECTIONED_HEADER_HEIGHT > 0.0 && offset < page)
                    .then_some((section, range.folder_id, offset))
            })
            .min_by(|left, right| {
                (focused_section != Some(left.0)).cmp(&(focused_section != Some(right.0)))
                    .then_with(|| (left.2 - page * 0.5).abs()
                        .total_cmp(&(right.2 - page * 0.5).abs()))
            })
            .map(|(_, folder_id, offset)| (folder_id, offset))
    }

    fn restore_header_anchor(self: &Rc<Self>, folder_id: i64, offset: f64) -> bool {
        self.refresh();
        let Some(section) = self.group_ranges.borrow().iter()
            .position(|range| range.folder_id == folder_id) else {
            return false;
        };
        let Some(header_y) = self.geometry.borrow().get(section).map(|geom| geom.header_y) else {
            return false;
        };
        let restored = self.set_scroll_y(header_y - offset);
        if restored && std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_NAV viewport_header_restored folder_id={} offset={:.1} scroll_y={:.1}",
                folder_id, offset, self.scroll_position());
        }
        restored
    }

    fn restore_anchor(self: &Rc<Self>, photo_id: i64, offset: f64) -> bool {
        let Some(index) = self
            .current_photos
            .borrow()
            .iter()
            .position(|photo| photo.id() == photo_id)
        else {
            return false;
        };
        self.refresh();
        let Some(y) = self.y_for_index(index as u32) else {
            return false;
        };
        let Some(scrolled) = self.scroll.borrow().as_ref().cloned() else {
            return false;
        };
        let adjustment = scrolled.vadjustment();
        if !sectioned_scroll_extent_is_ready(
            self.total_height.get(),
            adjustment.page_size(),
            adjustment.upper(),
        ) {
            if std::env::var_os("PIC_INSPECTOR_TRACE").is_some() {
                eprintln!(
                    "PIC_INSPECTOR_TRACE stage=anchor_deferred reason=scroll_extent photo={} desired_height={:.1} adjustment_upper={:.1} page={:.1} columns={}",
                    photo_id, self.total_height.get(), adjustment.upper(),
                    adjustment.page_size(), self.current_columns.get()
                );
            }
            return false;
        }
        let upper = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
        let previous = adjustment.value();
        let target = (y - offset).clamp(adjustment.lower(), upper);
        adjustment.set_value(target);
        self.refresh();
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_NAV viewport_anchor_restored photo_id={} index={} offset={:.1} before={:.1} target={:.1} applied={:.1}",
                photo_id,
                index,
                offset,
                previous,
                target,
                adjustment.value(),
            );
        }
        true
    }

    /// Try `attempt` each frame until it has placed the view, under the
    /// shared rules of [`viewport_restore`].
    fn restore_when_ready(
        self: &Rc<Self>,
        every: Every,
        ticket: Ticket,
        limits: Limits,
        mut attempt: impl FnMut(&Rc<Self>, u32) -> Attempt + 'static,
        finished: impl FnOnce(Stop) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        let weak_viewport = weak.clone();
        viewport_restore::run(
            self.root.upcast_ref(),
            every,
            &self.restores,
            ticket,
            limits,
            move || weak_viewport.upgrade().map(|view| view.restore_viewport()),
            move |try_number| match weak.upgrade() {
                Some(view) => attempt(&view, try_number),
                None => Attempt::Drop("gallery_gone"),
            },
            finished,
        );
    }

    fn restore_viewport(&self) -> Viewport {
        let own_moves = self.scroll_animation_generation.get();
        match self.scroll.borrow().as_ref() {
            Some(scroll) => Viewport::of(&scroll.vadjustment(), own_moves),
            None => Viewport {
                scroll: 0.0,
                upper: 0.0,
                page: 0.0,
                own_moves,
            },
        }
    }

    /// Retry [`Self::restore_anchor`] over the next frames. Zooming in makes
    /// the content taller, and GTK applies the taller scroll range only in
    /// its next layout pass; until then the anchor cannot be reached.
    fn restore_anchor_when_ready(self: &Rc<Self>, photo_id: i64, offset: f64) {
        self.restore_when_ready(
            Every::Frame,
            self.restores.begin(),
            Limits::tries(30),
            move |view, _| placed(view.restore_anchor(photo_id, offset)),
            move |stop| {
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PIC_SECTIONED_REFLOW photo_anchor_retry photo_id={photo_id} stop={stop:?}"
                    );
                }
            },
        );
    }

    fn y_for_index(&self, index: u32) -> Option<f64> {
        if self.is_wall() {
            return self
                .wall_state
                .borrow()
                .layout
                .item(index as usize)
                .map(|item| item.y);
        }
        let columns = self.current_columns.get().max(1);
        let row_height = f64::from(self.line_height());
        let section_index = self.section_index_for_photo(index)?;
        let ranges = self.group_ranges.borrow();
        let geometry = self.geometry.borrow();
        let range = ranges.get(section_index)?;
        let geom = geometry.get(section_index)?;
        let local = index as usize - range.start;
        Some(geom.first_photo_y + (local as u32 / columns) as f64 * row_height)
    }

    fn column_for_index(&self, index: u32) -> Option<u32> {
        if self.is_wall() {
            return self
                .wall_state
                .borrow()
                .layout
                .item(index as usize)
                .map(|item| item.x.round() as u32);
        }
        let columns = self.current_columns.get().max(1);
        let ranges = self.group_ranges.borrow();
        let section = section_index_for_photo(&ranges, index as usize)?;
        let range = ranges.get(section)?;
        let local = index as usize - range.start;
        Some((local as u32) % columns)
    }

    fn cancel_scroll_animation(&self) {
        let previous = self.scroll_animation_generation.get();
        self.scroll_animation_generation
            .set(previous.wrapping_add(1));
        if std::env::var_os("PIC_GALLERY_RESTORE_TRACE").is_some() {
            eprintln!(
                "PIC_GALLERY_RESTORE stage=scroll_animation_cancel previous_generation={} generation={}",
                previous,
                self.scroll_animation_generation.get(),
            );
        }
    }

    fn cancel_photo_restore(&self) {
        self.restores.cancel();
    }

    fn smooth_keep_index_in_center_zone(self: &Rc<Self>, index: u32) -> bool {
        if self.is_wall() {
            return self.wall_scroll_to(index, false, false);
        }
        self.refresh();
        let Some(row_top) = self.y_for_index(index) else {
            return false;
        };
        let Some(scrolled) = self.scroll.borrow().as_ref().cloned() else {
            return false;
        };
        let adjustment = scrolled.vadjustment();
        let page = adjustment.page_size().max(1.0);
        let row_height = f64::from(self.line_height());
        let row_center = row_top + row_height * 0.5;
        let current_top = adjustment.value();
        let comfort_top = current_top + page * 0.35;
        let comfort_bottom = current_top + page * 0.65;

        if row_center >= comfort_top && row_center <= comfort_bottom {
            return true;
        }

        let lower = adjustment.lower();
        let upper = (adjustment.upper() - page).max(lower);
        let target = (row_center - page * 0.5).clamp(lower, upper);
        self.animate_scroll_to(target, index, "keyboard");
        true
    }

    fn animate_scroll_to(self: &Rc<Self>, target: f64, index: u32, source: &'static str) {
        let Some(scrolled) = self.scroll.borrow().as_ref().cloned() else {
            return;
        };
        let adjustment = scrolled.vadjustment();
        let start = adjustment.value();
        if (target - start).abs() < 0.5 {
            return;
        }

        let generation = self.scroll_animation_generation.get().wrapping_add(1);
        self.scroll_animation_generation.set(generation);
        let weak = Rc::downgrade(self);
        let started = Instant::now();
        const DURATION_MS: f64 = 190.0;
        if std::env::var_os("PIC_GALLERY_RESTORE_TRACE").is_some() {
            eprintln!(
                "PIC_GALLERY_RESTORE stage=scroll_animation_start source={} generation={} index={} from={:.1} target={:.1} root={}x{} geometry_width={}",
                source,
                generation,
                index,
                start,
                target,
                self.root.width(),
                self.root.height(),
                self.geometry_width.get(),
            );
        }

        self.root.add_tick_callback(move |_, _| {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if view.scroll_animation_generation.get() != generation {
                if std::env::var_os("PIC_GALLERY_RESTORE_TRACE").is_some() {
                    eprintln!(
                        "PIC_GALLERY_RESTORE stage=scroll_animation_cancelled source={} generation={} current_generation={}",
                        source,
                        generation,
                        view.scroll_animation_generation.get(),
                    );
                }
                return glib::ControlFlow::Break;
            }

            let t = (started.elapsed().as_secs_f64() * 1000.0 / DURATION_MS).clamp(0.0, 1.0);
            // Cubic ease-in-out: gentle start, quick middle, soft landing.
            let eased = if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
            };
            adjustment.set_value(start + (target - start) * eased);
            view.refresh();

            if t >= 1.0 {
                adjustment.set_value(target);
                view.refresh();
                if let Some(photo_id) = view
                    .current_photos
                    .borrow()
                    .get(index as usize)
                    .map(PhotoObject::id)
                {
                    view.focus_photo(photo_id);
                }
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PIC_SECTIONED_SCROLL source={} index={} generation={} from_y={:.1} target_y={:.1} eased=true",
                        source,
                        index,
                        generation,
                        start,
                        target
                    );
                }
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn scroll_to_index_smooth(self: &Rc<Self>, index: u32, header: bool) -> bool {
        if self.is_wall() {
            return self.wall_scroll_to(index, header, false);
        }
        self.scroll_animation_generation
            .set(self.scroll_animation_generation.get().wrapping_add(1));
        self.refresh();

        let section_index = self.section_index_for_photo(index);
        let ranges = self.group_ranges.borrow();
        let geometry = self.geometry.borrow();
        let target = section_index.and_then(|section_index| {
            let range = ranges.get(section_index)?;
            let geom = geometry.get(section_index)?;
            Some(if header {
                geom.header_y
            } else {
                let local = index as usize - range.start;
                let row = local as u32 / self.current_columns.get().max(1);
                geom.first_photo_y
                    + f64::from(row) * f64::from(self.line_height())
            })
        });
        drop(geometry);
        drop(ranges);

        let Some(target) = target else {
            return false;
        };
        let Some(scrolled) = self.scroll.borrow().as_ref().cloned() else {
            return false;
        };

        let adjustment = scrolled.vadjustment();
        let page = adjustment.page_size();
        if !self.root.is_mapped()
            || !scrolled.is_mapped()
            || page <= 0.0
            || !sectioned_scroll_extent_is_ready(
                self.total_height.get(),
                page,
                adjustment.upper(),
            )
        {
            return false;
        }
        let lower = adjustment.lower();
        let upper = (adjustment.upper() - page).max(lower);
        adjustment.set_value(target.clamp(lower, upper));
        self.refresh();

        let row_height = if header {
            SECTIONED_HEADER_HEIGHT
        } else {
            f64::from(self.line_height())
        };
        if !viewport_intersects_row(target, row_height, adjustment.value(), page) {
            return false;
        }

        // Keyboard focus stays where it is: a folder chosen in the sidebar
        // keeps the arrows in the folder tree (Tab moves to the photos).

        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_SECTIONED_JUMP index={} target_y={:.1} animated=false",
                index,
                target
            );
        }
        true
    }

    fn scroll_to_index_centered_now(self: &Rc<Self>, index: u32) -> bool {
        if self.is_wall() {
            return self.wall_scroll_to(index, false, true);
        }
        self.refresh();
        let target_photo = self
            .current_photos
            .borrow()
            .get(index as usize)
            .map(|photo| (photo.id(), photo.folder_id(), photo.path()));
        let Some(row_top) = self.y_for_index(index) else {
            return false;
        };
        let Some(scrolled) = self.scroll.borrow().as_ref().cloned() else {
            return false;
        };
        if !self.root.is_mapped() || !scrolled.is_mapped() {
            return false;
        }

        let adjustment = scrolled.vadjustment();
        let page = adjustment.page_size();
        if page <= 0.0 {
            return false;
        }
        let content_height = self.total_height.get();
        // Wait for GTK to allocate the new Folder content. Otherwise its old
        // Photos-page upper bound can clamp a deep target to the top and make
        // the caller believe a centered reveal succeeded.
        if !sectioned_scroll_extent_is_ready(content_height, page, adjustment.upper()) {
            return false;
        }

        let row_height = f64::from(self.line_height());
        let row_center = row_top + row_height * 0.5;
        let lower = adjustment.lower();
        let upper = (adjustment.upper() - page).max(lower);
        let target = (row_center - page * 0.5).clamp(lower, upper);
        self.cancel_scroll_animation();
        if target_photo.as_ref().is_some_and(|photo| {
            self.pending_exact_photo_reveal.get() == Some(photo.0)
        }) {
            self.pending_exact_photo_reveal.set(None);
        }
        adjustment.set_value(target);
        self.refresh();
        let centered = (adjustment.value() - target).abs() <= 1.0;
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_SECTIONED_CENTER source=open_in_folder index={} photo={:?} target_y={:.1} applied_y={:.1} page={:.1} centered={}",
                index,
                target_photo,
                target,
                adjustment.value(),
                page,
                centered
            );
        }
        centered
            && viewport_intersects_row(row_top, row_height, adjustment.value(), page)
    }

    fn scroll_position(&self) -> f64 {
        self.scroll
            .borrow()
            .as_ref()
            .map(|scroll| scroll.vadjustment().value())
            .unwrap_or(0.0)
    }

    fn photo_for_scroll_position(&self, scroll_y: f64) -> Option<PhotoObject> {
        if self.is_wall() {
            return self.wall_photo_for_y(scroll_y);
        }
        let columns = self.current_columns.get().max(1);
        let row_height = f64::from(self.line_height());
        let ranges = self.group_ranges.borrow();
        let geometry = self.geometry.borrow();
        for (range, geom) in ranges.iter().zip(geometry.iter()) {
            if scroll_y >= geom.end_y || range.start == range.end {
                continue;
            }
            let row = if scroll_y <= geom.first_photo_y {
                0
            } else {
                ((scroll_y - geom.first_photo_y) / row_height)
                    .floor()
                    .max(0.0) as u32
            };
            let local = (row * columns).min(range.end.saturating_sub(range.start) as u32 - 1);
            return self
                .current_photos
                .borrow()
                .get(range.start + local as usize)
                .cloned();
        }
        None
    }

    /// Find the photo one Folder viewport page from the selected photo.
    /// Folder sections add their own headers and row geometry, so keyboard
    /// paging must use the same coordinates as the visible folder surface.
    pub(crate) fn page_navigation_target(&self, index: u32, direction: i32) -> Option<u32> {
        let scrolled = self.scroll.borrow().as_ref()?.clone();
        let adjustment = scrolled.vadjustment();
        let page = adjustment.page_size();
        if page <= 0.0 || direction == 0 {
            return None;
        }
        let y = self.y_for_index(index)?;
        let target_y = (y + f64::from(direction) * page).max(0.0);
        if self.layout_mode.get() == PhotoLayout::Masonry {
            let wall = self.wall_state.borrow();
            let current_y = wall.layout.item(index as usize)?.y;
            return wall
                .layout
                .items
                .iter()
                .filter(|item| {
                    if direction < 0 {
                        item.photo_index < index as usize && item.y <= current_y
                    } else {
                        item.photo_index > index as usize && item.y >= current_y
                    }
                })
                .min_by(|left, right| {
                    (left.y - target_y)
                        .abs()
                        .total_cmp(&(right.y - target_y).abs())
                })
                .map(|item| item.photo_index as u32)
                .or_else(|| {
                    if direction < 0 {
                        Some(0)
                    } else {
                        Some(self.current_photos.borrow().len().saturating_sub(1) as u32)
                    }
                });
        }
        let target = self.photo_for_scroll_position(target_y);
        let photos = self.current_photos.borrow();
        target
            .and_then(|target| {
                photos
                    .iter()
                    .position(|photo| photo.id() == target.id())
                    .map(|target| target as u32)
            })
            .or_else(|| (direction > 0).then(|| photos.len().saturating_sub(1) as u32))
    }

    fn viewport_center_photo(&self) -> Option<PhotoObject> {
        let scrolled = self.scroll.borrow().as_ref()?.clone();
        let adjustment = scrolled.vadjustment();
        self.photo_for_scroll_position(adjustment.value() + adjustment.page_size() * 0.5)
    }


    fn set_scroll_y(self: &Rc<Self>, scroll_y: f64) -> bool {
        self.scroll_animation_generation
            .set(self.scroll_animation_generation.get().wrapping_add(1));
        let Some(scrolled) = self.scroll.borrow().as_ref().cloned() else {
            return false;
        };
        self.refresh();
        let adjustment = scrolled.vadjustment();
        if !sectioned_scroll_extent_is_ready(
            self.total_height.get(),
            adjustment.page_size(),
            adjustment.upper(),
        ) {
            return false;
        }
        let upper = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
        adjustment.set_value(scroll_y.clamp(adjustment.lower(), upper));
        self.refresh();
        true
    }
    fn focus_photo(&self, photo_id: i64) {
        // Focusing can synchronously scroll GTK's viewport and refresh tiles.
        // Release the map borrow before calling into GTK.
        let tile = self
            .live_tiles
            .borrow()
            .values()
            .find(|entry| {
                entry
                    .tile
                    .photo()
                    .as_ref()
                    .is_some_and(|photo| photo.id() == photo_id)
            })
            .map(|entry| entry.tile.clone());
        if let Some(tile) = tile {
            tile.grab_focus();
        }
    }

    fn photo_visible_before_scroll(&self, index: u32, photo_id: i64) -> bool {
        let Some(scrolled) = self.scroll.borrow().as_ref().cloned() else {
            return false;
        };
        let adjustment = scrolled.vadjustment();
        let Some(row_top) = self.y_for_index(index) else {
            return false;
        };
        let row_height = if self.is_wall() {
            self.wall_state
                .borrow()
                .layout
                .item(index as usize)
                .map(|item| f64::from(item.height))
                .unwrap_or(0.0)
        } else {
            f64::from(self.line_height())
        };
        viewport_intersects_row(
            row_top,
            row_height,
            adjustment.value(),
            adjustment.page_size(),
        ) && self.live_tiles.borrow().get(&index).is_some_and(|entry| {
            entry.tile.is_mapped()
                && entry
                    .tile
                    .photo()
                    .as_ref()
                    .is_some_and(|photo| photo.id() == photo_id)
        })
    }
}


impl Gallery {
    pub fn set_pending_open_in_folder_photo(&self, photo_id: Option<i64>) {
        let previous = self.sectioned_folder.pending_exact_photo_reveal.replace(photo_id);
        if previous.is_some() && photo_id.is_none() {
            self.sectioned_folder.refresh();
        }
    }

    pub fn clear_pending_open_in_folder_photo(&self, photo_id: i64) {
        if self.sectioned_folder.pending_exact_photo_reveal.get() == Some(photo_id) {
            self.set_pending_open_in_folder_photo(None);
        }
    }

    pub fn attach_sectioned_folder_scroll(self: &Rc<Self>, scrolled: &gtk::ScrolledWindow) {
        self.sectioned_folder.attach_scroll(scrolled);
    }

    pub fn cancel_sectioned_folder_scroll_animation(&self) {
        if self.using_virtual_photo_surface() {
            self.sectioned_folder.cancel_scroll_animation();
            self.sectioned_folder.cancel_photo_restore();
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!("PIC_SECTIONED_SCROLL_CANCEL source=lightbox_open");
            }
        }
    }

    pub(crate) fn cancel_folder_keyboard_scroll_animation(&self) {
        self.sectioned_folder.cancel_scroll_animation();
    }

    pub fn refresh_sectioned_folder(self: &Rc<Self>) {
        if self.layout() != PhotoLayout::Grid {
            self.sectioned_folder.refresh();
            return;
        }
        self.sectioned_folder.refresh_model();
    }

    pub fn using_sectioned_folder_view(&self) -> bool {
        self.using_virtual_photo_surface()
    }

    pub fn capture_sectioned_folder_anchors(&self) -> Vec<(i64, f64)> {
        self.sectioned_folder.capture_visible_anchors()
    }

    pub fn capture_sectioned_folder_header_anchor(&self) -> Option<(i64, f64)> {
        self.sectioned_folder.capture_visible_header_anchor()
    }

    /// Try `attempt` every 25 ms, first waiting for the photo list to be
    /// built. `background`: the user did not ask for this, so it ends no
    /// restore they did ask for.
    pub(crate) fn restore_when_built(
        self: &Rc<Self>,
        background: bool,
        mut attempt: impl FnMut(&Rc<Self>) -> Attempt + 'static,
        finished: impl FnOnce(Stop) + 'static,
    ) {
        // 6 s once the list is built, which is generous; 30 s for a build
        // that never completes.
        const LIMITS: Limits = Limits {
            tries: 240,
            hold: 1,
            building: 1200,
        };
        let requests = &self.sectioned_folder.restores;
        let ticket = if background {
            requests.latest()
        } else {
            requests.begin()
        };
        let weak = Rc::downgrade(self);
        self.sectioned_folder.restore_when_ready(
            Every::Millis(25),
            ticket,
            LIMITS,
            move |_, _| weak.upgrade().map_or(Attempt::Drop("gallery_gone"), |gallery| attempt(&gallery)),
            finished,
        );
    }

    /// Bring a refreshed view back to a visible heading, else to a photo that
    /// is still there, else to a scroll position. `wanted` turns false when a
    /// newer refresh takes over.
    pub(crate) fn restore_refreshed_view(
        self: &Rc<Self>,
        header: Option<(i64, f64)>,
        photo: Option<(i64, f64)>,
        scroll_y: f64,
        wanted: impl Fn() -> bool + 'static,
    ) {
        self.restore_when_built(
            true,
            move |gallery| {
                if !wanted() {
                    return Attempt::Drop("newer_refresh");
                }
                if gallery.stream_building() {
                    return Attempt::Building;
                }
                let surface = &gallery.sectioned_folder;
                placed(if let Some((folder_id, offset)) = header {
                    surface.restore_header_anchor(folder_id, offset)
                } else if let Some((photo_id, offset)) = photo {
                    surface.invalidate_geometry();
                    surface.refresh();
                    surface.restore_anchor(photo_id, offset)
                } else {
                    surface.set_scroll_y(scroll_y)
                })
            },
            |stop| {
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!("PIC_NAV folder_viewport_restore_end stop={stop:?}");
                }
            },
        );
    }

    /// Put the photo captured before the Properties slide back at its place,
    /// for the final width, and keep it there until GTK has laid that out.
    pub(crate) fn restore_after_inspector_slide(
        self: &Rc<Self>,
        anchor: (i64, f64),
        wanted: impl Fn() -> bool + 'static,
    ) {
        let weak = Rc::downgrade(self);
        self.sectioned_folder.restore_when_ready(
            Every::Millis(16),
            self.sectioned_folder.restores.begin(),
            Limits::tries(20),
            move |_, _| {
                let Some(gallery) = weak.upgrade() else {
                    return Attempt::Drop("gallery_gone");
                };
                if !wanted() || gallery.layout() != PhotoLayout::Grid || !gallery.sectioned_grid() {
                    return Attempt::Drop("not_the_grid_that_slid");
                }
                let off = |gallery: &Self| {
                    gallery
                        .inspector_grid_anchor_error(anchor)
                        .is_none_or(|error| error.abs() > 2.0)
                };
                placed(
                    !off(&gallery)
                        || (gallery.restore_inspector_grid_anchor(anchor) && !off(&gallery)),
                )
            },
            move |stop| {
                if std::env::var_os("PIC_INSPECTOR_TRACE").is_some() {
                    eprintln!(
                        "PIC_INSPECTOR_TRACE stage=anchor_settled photo={} stop={stop:?}",
                        anchor.0
                    );
                }
            },
        );
    }

    pub fn sectioned_folder_scroll_position(&self) -> f64 {
        self.sectioned_folder.scroll_position()
    }

}

/// A section heading: its name and how many photos it holds.
fn section_heading(label: &str, count: usize) -> String {
    let noun = if count == 1 { "photo" } else { "photos" };
    format!("{label}   ·   {count} {noun}")
}

#[cfg(test)]
mod section_lookup_tests {
    use super::*;

    #[test]
    fn section_heading_says_photo_for_one() {
        assert_eq!(section_heading("Today", 1), "Today   ·   1 photo");
        assert_eq!(section_heading("Today", 3), "Today   ·   3 photos");
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn folder_wheel_interrupts_keyboard_centering_without_backward_motion() {
        assert!(keyboard_wheel_handoff_passes(
            GroupMode::Folder,
            PhotoLayout::Grid,
            120
        ));
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn keyboard_wheel_handoff_in_virtual_photo_and_folder_layouts() {
        let mut failures = Vec::new();
        for group in [GroupMode::None, GroupMode::Folder] {
            for layout in [
                PhotoLayout::Grid,
                PhotoLayout::PhotoWall,
                PhotoLayout::Masonry,
            ] {
                if group == GroupMode::None && layout == PhotoLayout::Grid {
                    continue;
                }
                for width in [100, 160, 300] {
                    if !keyboard_wheel_handoff_passes(group, layout, width) {
                        failures.push(format!("{group:?}/{layout:?}/{width}"));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "keyboard/wheel conflicts: {failures:?}");
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn photo_grid_keyboard_wheel_handoff() {
        let mut failures = Vec::new();
        for width in [100, 160, 300] {
            if !keyboard_wheel_handoff_passes(GroupMode::None, PhotoLayout::Grid, width) {
                failures.push(width);
            }
        }
        assert!(
            failures.is_empty(),
            "Photo Grid keyboard/wheel conflicts: {failures:?}"
        );
    }

    fn keyboard_wheel_handoff_passes(group: GroupMode, layout: PhotoLayout, width: i32) -> bool {
        fn settle(milliseconds: u64) {
            let context = glib::MainContext::default();
            let until = Instant::now() + std::time::Duration::from_millis(milliseconds);
            while Instant::now() < until {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }

        gtk::init().unwrap();
        let gallery = Rc::new(Gallery::new(
            &[],
            width,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        ));
        gallery.group_mode.set(group);
        gallery.sectioned_folder.layout_mode.set(layout);
        gallery.current_photos.replace(
            (0..400_i64)
                .map(|id| {
                    glib::Object::builder::<PhotoObject>()
                        .property("id", id + 1)
                        .property("path", format!("/wheel-interrupt/photo-{id}.jpg"))
                        .property("filename", format!("photo-{id}.jpg"))
                        .property("folder-id", 7_i64)
                        .property("folder-path", "/wheel-interrupt")
                        .property("original-available", false)
                        .build()
                })
                .collect(),
        );
        gallery.store.splice(0, 0, &gallery.current_photos.borrow());
        gallery.rebuild_group_ranges();
        gallery.update_width(900);
        let virtual_surface = gallery.using_virtual_photo_surface();
        let child: gtk::Widget = if virtual_surface {
            gallery.sectioned_folder.refresh_model();
            gallery.folder_sectioned_root.clone().upcast()
        } else {
            gallery.root.clone().upcast()
        };
        let scroll = gtk::ScrolledWindow::builder().child(&child).build();
        if virtual_surface {
            gallery.attach_sectioned_folder_scroll(&scroll);
            crate::window::install_folder_smooth_gallery_scroll(&scroll, gallery.clone());
        } else {
            crate::window::install_smooth_gallery_scroll(&scroll, gallery.clone(), true);
        }
        let window = gtk::Window::builder()
            .default_width(900)
            .default_height(650)
            .child(&scroll)
            .build();
        window.present();
        settle(250);
        let adjustment = scroll.vadjustment();
        adjustment.set_value(4000.0);
        settle(30);
        let start = adjustment.value();
        assert!(start > 1000.0);
        if virtual_surface {
            assert!(gallery.sectioned_folder.smooth_keep_index_in_center_zone(5));
        } else {
            // This is the Photo Grid reveal path used by browser keyboard navigation.
            assert!(gallery.select_photo(6));
        }
        // Interrupt before any centering frame: this also exercises immediate
        // handoff rather than depending on delivery within a wall-clock window.
        let interrupted_at = adjustment.value();
        let backwards = Rc::new(Cell::new(false));
        let previous = Rc::new(Cell::new(interrupted_at));
        let largest_backstep = Rc::new(Cell::new(0.0_f64));
        let largest_backstep_for_signal = largest_backstep.clone();
        let backwards_for_signal = backwards.clone();
        adjustment.connect_value_changed(move |adjustment| {
            let value = adjustment.value();
            let backstep = previous.replace(value) - value;
            largest_backstep_for_signal.set(largest_backstep_for_signal.get().max(backstep));
            // GridView corrects fractional requests to whole pixels. This test
            // checks competing keyboard reveals, not those known <1 px corrections.
            let tolerance = if virtual_surface { 0.01 } else { 1.0 };
            if backstep > tolerance {
                backwards_for_signal.set(true);
            }
        });
        let controllers = scroll.observe_controllers();
        let wheel = (0..controllers.n_items())
            .find_map(|i| {
                controllers
                    .item(i)
                    .and_downcast::<gtk::EventControllerScroll>()
                    .filter(|controller| {
                        controller.propagation_phase() == gtk::PropagationPhase::Capture
                    })
            })
            .unwrap();
        assert_eq!(wheel.unit(), gtk::gdk::ScrollUnit::Wheel);
        assert!(wheel.emit_by_name::<bool>("scroll", &[&0.0_f64, &1.0_f64]));
        settle(350);
        let final_y = adjustment.value();
        window.close();
        let passed = !backwards.get() && final_y > interrupted_at + 100.0;
        eprintln!(
            "keyboard/wheel handoff: {group:?}/{layout:?}/{width} backwards={} largest_backstep={:.3} wheel_delta={:.1} passed={passed}",
            backwards.get(), largest_backstep.get(), final_y - interrupted_at,
        );
        passed
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn sectioned_focus_and_removal_release_tile_map_before_gtk_callbacks() {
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
        gallery.group_mode.set(GroupMode::Folder);
        gallery.current_photos.replace(
            (0..400_i64)
                .map(|id| {
                    glib::Object::builder::<PhotoObject>()
                        .property("id", id + 1)
                        .property("path", format!("/focus-regression/photo-{id}.jpg"))
                        .property("filename", format!("photo-{id}.jpg"))
                        .property("folder-id", 7_i64)
                        .property("folder-path", "/focus-regression")
                        .property("original-available", false)
                        .build()
                })
                .collect(),
        );
        gallery.rebuild_group_ranges();
        gallery.sectioned_folder.refresh_model();
        let scroll = gtk::ScrolledWindow::builder()
            .child(&gallery.folder_sectioned_root)
            .build();
        gallery.attach_sectioned_folder_scroll(&scroll);
        let window = gtk::Window::builder()
            .default_width(900)
            .default_height(650)
            .child(&scroll)
            .build();
        window.present();
        let context = glib::MainContext::default();
        let until = Instant::now() + std::time::Duration::from_millis(250);
        while Instant::now() < until {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let view = &gallery.sectioned_folder;
        let tile = view.live_tiles.borrow().get(&1).unwrap().tile.clone();
        let focus_borrow_available = Rc::new(Cell::new(None));
        let result = focus_borrow_available.clone();
        let weak = Rc::downgrade(view);
        let adjustment = scroll.vadjustment();
        let scroll_callback_ran = Rc::new(Cell::new(false));
        let callback_ran = scroll_callback_ran.clone();
        adjustment.connect_value_changed(move |_| callback_ran.set(true));
        tile.connect_has_focus_notify(move |tile| {
            if tile.has_focus() {
                if let Some(view) = weak.upgrade() {
                    let available = view.live_tiles.try_borrow_mut().is_ok();
                    result.set(Some(available));
                    // Re-enter refresh through GTK's synchronous scroll signal.
                    // Record a failed borrow without panicking across GTK FFI.
                    if available {
                        adjustment.set_value(300.0);
                    }
                }
            }
        });
        view.focus_photo(2);
        assert_eq!(focus_borrow_available.get(), Some(true));
        assert!(scroll_callback_ran.get());

        // Removing an on-screen tile emits unmap synchronously, just as focus
        // can synchronously scroll the viewport and invoke refresh again.
        let removal_borrow_available = Rc::new(Cell::new(None));
        let result = removal_borrow_available.clone();
        let weak = Rc::downgrade(view);
        tile.connect_unmap(move |_| {
            if let Some(view) = weak.upgrade() {
                result.set(Some(view.live_tiles.try_borrow_mut().is_ok()));
            }
        });
        gtk::prelude::GtkWindowExt::set_focus(&window, gtk::Widget::NONE);
        scroll.vadjustment().set_value(10_000.0);
        view.refresh();
        assert_eq!(removal_borrow_available.get(), Some(true));
        window.close();
    }

    #[test]
    fn deep_folder_jump_waits_for_the_new_scroll_extent() {
        assert!(!sectioned_scroll_extent_is_ready(387_058.0, 700.0, 1_400.0));
        assert!(sectioned_scroll_extent_is_ready(387_058.0, 700.0, 387_058.0));
        assert!(sectioned_scroll_extent_is_ready(500.0, 700.0, 500.0));
    }

    fn range(start: usize, end: usize) -> GroupRange {
        GroupRange {
            start,
            end,
            label: format!("folder-{start}"),
            folder_id: start as i64,
        }
    }

    #[test]
    fn binary_photo_section_lookup_matches_contiguous_ranges() {
        let ranges = [range(0, 3), range(3, 8), range(8, 9)];
        assert_eq!(section_index_for_photo(&ranges, 0), Some(0));
        assert_eq!(section_index_for_photo(&ranges, 2), Some(0));
        assert_eq!(section_index_for_photo(&ranges, 3), Some(1));
        assert_eq!(section_index_for_photo(&ranges, 8), Some(2));
        assert_eq!(section_index_for_photo(&ranges, 9), None);
    }

    #[test]
    fn binary_visible_section_span_keeps_exact_boundary_semantics() {
        let geometry = [
            SectionedFolderGeometry {
                header_y: 0.0,
                first_photo_y: 70.0,
                end_y: 370.0,
            },
            SectionedFolderGeometry {
                header_y: 370.0,
                first_photo_y: 440.0,
                end_y: 740.0,
            },
            SectionedFolderGeometry {
                header_y: 740.0,
                first_photo_y: 810.0,
                end_y: 1110.0,
            },
        ];
        assert_eq!(visible_section_span(&geometry, 370.0, 740.0), 0..3);
        assert_eq!(visible_section_span(&geometry, 371.0, 739.0), 1..2);
        assert_eq!(visible_section_span(&geometry, 1200.0, 1300.0), 3..3);
    }

    #[test]
    fn sectioned_reveal_rejects_a_stale_viewport_that_cannot_reach_the_row() {
        assert!(!viewport_intersects_row(20_000.0, 100.0, 0.0, 0.0));
        assert!(!viewport_intersects_row(20_000.0, 100.0, 0.0, 700.0));
        assert!(viewport_intersects_row(20_000.0, 100.0, 19_950.0, 700.0));
        assert!(viewport_intersects_row(20_000.0, 100.0, 20_099.0, 700.0));
        assert!(!viewport_intersects_row(20_000.0, 100.0, 20_100.0, 700.0));
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn sectioned_reveal_retries_after_the_folder_scroller_is_mapped() {
        fn settle(milliseconds: u64) {
            let context = glib::MainContext::default();
            let until = Instant::now() + std::time::Duration::from_millis(milliseconds);
            while Instant::now() < until {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }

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
        gallery.group_mode.set(GroupMode::Folder);
        gallery.current_photos.replace((0..4_000_i64).map(|id| {
            glib::Object::builder::<PhotoObject>()
                .property("id", id + 1)
                .property("path", format!("/reveal-test/parent/child/photo-{id}.jpg"))
                .property("filename", format!("photo-{id:04}.jpg"))
                .property("folder-id", 7_i64)
                .property("folder-path", "/reveal-test/parent/child")
                .property("original-available", true)
                .build()
        }).collect());
        gallery.rebuild_group_ranges();
        gallery.sectioned_folder.refresh_model();

        let scroll = gtk::ScrolledWindow::builder()
            .child(&gallery.folder_sectioned_root)
            .build();
        gallery.attach_sectioned_folder_scroll(&scroll);
        let window = gtk::Window::builder()
            .title("open-in-folder-allocation-regression")
            .default_width(900)
            .default_height(650)
            .child(&scroll)
            .build();

        // A navigation attempt made before the new Stack page is mapped must
        // remain retryable instead of treating a clamped adjustment as success.
        assert!(!gallery.sectioned_folder.scroll_to_index_centered_now(3_500));
        window.present();
        settle(200);
        assert!(gallery
            .sectioned_folder
            .scroll_to_index_centered_now(3_500));

        let section = gallery.sectioned_folder.section_index_for_photo(3_500).unwrap();
        let range = gallery.sectioned_folder.group_ranges.borrow()[section].clone();
        let geom = gallery.sectioned_folder.geometry.borrow()[section].clone();
        let row_index = (3_500 - range.start) as u32 / gallery.current_columns.get().max(1);
        let row_height = f64::from(gallery.sectioned_folder.line_height());
        let row_top = geom.first_photo_y + f64::from(row_index) * row_height;
        let adjustment = scroll.vadjustment();
        assert!(viewport_intersects_row(
            row_top,
            row_height,
            adjustment.value(),
            adjustment.page_size(),
        ));
        let actual_center = adjustment.value() + adjustment.page_size() * 0.5;
        let expected_center = (row_top + row_height * 0.5)
            .clamp(adjustment.lower() + adjustment.page_size() * 0.5,
                (adjustment.upper() - adjustment.page_size()).max(adjustment.lower())
                    + adjustment.page_size() * 0.5);
        assert!((actual_center - expected_center).abs() <= 1.0);
        window.close();
    }

    /// Opening a folder scrolls the stream to it but leaves keyboard focus
    /// where it is: after a sidebar folder row is chosen, the arrows still
    /// move in the folder tree, as in every other layout.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn folder_scroll_leaves_keyboard_focus_where_it_is() {
        fn settle(milliseconds: u64) {
            let context = glib::MainContext::default();
            let until = Instant::now() + std::time::Duration::from_millis(milliseconds);
            while Instant::now() < until {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }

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
        gallery.group_mode.set(GroupMode::Folder);
        gallery.current_photos.replace(
            (0..400_i64)
                .map(|id| {
                    let (folder_id, folder_path) = if id < 200 {
                        (7_i64, "/focus/a")
                    } else {
                        (8_i64, "/focus/b")
                    };
                    glib::Object::builder::<PhotoObject>()
                        .property("id", id + 1)
                        .property("path", format!("{folder_path}/photo-{id}.jpg"))
                        .property("filename", format!("photo-{id:04}.jpg"))
                        .property("folder-id", folder_id)
                        .property("folder-path", folder_path)
                        .property("original-available", true)
                        .build()
                })
                .collect(),
        );
        let folder = |id, path: &str| crate::db::Folder {
            id,
            path: path.to_owned(),
            name: path.rsplit('/').next().unwrap().to_owned(),
            parent_id: None,
            imported_root: true,
            watched: false,
            photo_count: 200,
            subfolder_count: 0,
            available: true,
        };
        gallery.set_folder_catalog(&[folder(7, "/focus/a"), folder(8, "/focus/b")], &[7, 8]);
        gallery.rebuild_group_ranges();
        gallery.sectioned_folder.refresh_model();

        let sidebar_row = gtk::Button::with_label("sidebar folder row");
        let scroll = gtk::ScrolledWindow::builder()
            .child(&gallery.folder_sectioned_root)
            .hexpand(true)
            .build();
        gallery.attach_sectioned_folder_scroll(&scroll);
        let layout = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        layout.append(&sidebar_row);
        layout.append(&scroll);
        let window = gtk::Window::builder()
            .default_width(900)
            .default_height(650)
            .child(&layout)
            .build();
        window.present();
        settle(200);
        assert!(sidebar_row.grab_focus());

        assert!(gallery.scroll_to_folder(8, "/focus/b"));
        settle(100);
        assert!(
            scroll.vadjustment().value() > 0.0,
            "the stream scrolled to the folder"
        );
        assert!(
            sidebar_row.has_focus(),
            "the folder scroll kept keyboard focus where it was"
        );
        window.close();
    }

    #[test]
    fn upper_edge_anchor_keeps_scroll_value_when_zoom_changes_rows() {
        let ranges = [range(0, 4), range(4, 10)];
        let geometry = [
            SectionedFolderGeometry {
                header_y: 0.0,
                first_photo_y: SECTIONED_HEADER_HEIGHT,
                end_y: 300.0,
            },
            SectionedFolderGeometry {
                header_y: 300.0,
                first_photo_y: 370.0,
                end_y: 670.0,
            },
        ];
        let (photo_index, offset) = upper_edge_anchor(&ranges, &geometry, 0.0, 0.0, 280.0).unwrap();
        assert_eq!(photo_index, 0);
        let zoomed_first_row_y = geometry[0].first_photo_y;
        assert_eq!(zoomed_first_row_y - offset, 0.0);
        assert!(upper_edge_anchor(&ranges, &geometry, 281.0, 0.0, 280.0).is_none());
    }

    /// Issue #104: on a fullscreen-sized surface the tile grid centers itself
    /// (the smallest zoom levels clamp the column count and leave real spare
    /// width). Headings used to stay pinned to `SECTIONED_SIDE_MARGIN`, so they
    /// slid away from their own first row as the zoom level changed.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn section_headings_sit_above_the_first_tile_column() {
        fn settle(milliseconds: u64) {
            let context = glib::MainContext::default();
            let until = Instant::now() + std::time::Duration::from_millis(milliseconds);
            while Instant::now() < until {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }

        gtk::init().unwrap();
        let gallery = Rc::new(Gallery::new(&[], 120, |_| {}, |_, _, _| {}, |_, _, _, _| {}, |_, _| {}, |_| {}));
        gallery.group_mode.set(GroupMode::Folder);
        let sample_root = std::env::current_dir().unwrap().join("screenshots");
        gallery.current_photos.replace((1..=96_i64).map(|id| {
            let path = sample_root.join(if id % 2 == 0 { "all photos.jpg" } else { "portrait photo screen.jpg" });
            let folder_id = if id <= 48 { 1_i64 } else { 2_i64 };
            glib::Object::builder::<PhotoObject>()
                .property("id", id)
                .property("path", path.to_string_lossy().to_string())
                .property("cached-thumbnail-path", path.to_string_lossy().to_string())
                .property("thumbnail-available", true)
                .property("filename", format!("photo-{id:03}.jpg"))
                .property("folder-id", folder_id)
                .property("folder-path", format!("/zoom-align-test/folder-{folder_id}"))
                .property("original-available", true)
                .build()
        }).collect());
        gallery.rebuild_group_ranges();

        let scroll = gtk::ScrolledWindow::builder()
            .child(&gallery.folder_sectioned_root)
            .build();
        gallery.attach_sectioned_folder_scroll(&scroll);
        let window = gtk::Window::builder()
            .title("issue-104-heading-alignment-test")
            .default_width(2400)
            .default_height(900)
            .child(&scroll)
            .build();
        window.present();
        settle(200);
        scroll.vadjustment().set_value(0.0);

        let view = &gallery.sectioned_folder;
        let mut exercised_centered_grid = false;
        for (columns, tile) in [(12_u32, 100_i32), (8, 219), (6, 300)] {
            gallery.current_columns.set(columns);
            gallery.tile_width.set(tile);
            gallery.tile_height.set(tile * 2 / 3);

            // gtk::Fixed only reports a queued move once the next layout pass
            // has run, so remap the window and read until the positions stop
            // changing instead of trusting the first value.
            let mut last = (f64::NAN, f64::NAN);
            for _ in 0..8 {
                view.refresh();
                window.set_visible(false);
                window.present();
                settle(150);
                let tiles_x = view
                    .live_tiles
                    .borrow()
                    .values()
                    .map(|entry| view.root.child_position(&entry.tile).0)
                    .fold(f64::INFINITY, f64::min);
                let heading_x = view
                    .live_headers
                    .borrow()
                    .values()
                    .map(|header| view.root.child_position(header).0)
                    .fold(f64::INFINITY, f64::min);
                let current = (tiles_x, heading_x);
                if current == last {
                    break;
                }
                last = current;
            }
            let (first_column_x, heading_x) = last;

            assert!(first_column_x.is_finite(), "columns={columns}: no realized tiles");
            assert!(heading_x.is_finite(), "columns={columns}: no realized heading");
            // The grid has to be centered (off the side margin) for this case
            // to say anything about the fullscreen drift from issue #104.
            exercised_centered_grid |=
                first_column_x > SECTIONED_SIDE_MARGIN + f64::from(FOLDER_ITEM_MARGIN);
            assert_eq!(
                heading_x, first_column_x,
                "columns={columns} tile={tile}: heading x={heading_x}, first column x={first_column_x}"
            );
        }
        assert!(
            exercised_centered_grid,
            "every case landed on the side margin, so this run never exercised the centered grid"
        );
        window.close();
    }

}
