//! The GTK adapter for the section heights (#296): keeps each sidebar's saved
//! heights, moves the section dividers to show them, animates the dividers
//! and saves a height when a divider drag ends. Decisions: `section_heights`.

use super::*;

/// The saved section heights of one sidebar, and who to tell when the user
/// chooses new ones (#296). Kept on the sidebar so a library switch can hand
/// it that library's saved heights.
#[derive(Default)]
pub(super) struct SectionHeightsSlot {
    pub(super) heights: Cell<SectionHeights>,
    pub(super) on_change: RefCell<Option<Rc<dyn Fn(SectionHeights)>>>,
    pub(super) scheduled: Cell<bool>,
    /// Divider position when the current drag began, per divider.
    pub(super) drag_from: [Cell<Option<i32>>; 2],
    /// Who to tell when a section is expanded or collapsed.
    pub(super) on_open_change: RefCell<Option<Rc<dyn Fn(SectionsOpen)>>>,
    /// Set while saved expand states are being shown, so they are not
    /// reported back as new choices.
    pub(super) restoring: Cell<bool>,
    pub(super) setters: Option<SectionSetters>,
}

/// The sections' own expand/collapse steps (the ones their headings use).
pub(super) struct SectionSetters {
    pub(super) library: Rc<dyn Fn(bool)>,
    pub(super) albums: Rc<dyn Fn(bool)>,
    pub(super) folders: Rc<dyn Fn(bool)>,
    pub(super) shared: Rc<dyn Fn(bool)>,
}

fn section_heights_slot(sidebar: &gtk::ScrolledWindow) -> Option<Rc<SectionHeightsSlot>> {
    unsafe {
        sidebar
            .data::<Rc<SectionHeightsSlot>>(SECTION_HEIGHTS_KEY)
            .map(|slot| slot.as_ref().clone())
    }
}

/// Show `saved` (one library's chosen section heights). Called at startup and
/// after a library switch; it never reports a change.
pub(crate) fn set_section_heights(sidebar: &gtk::ScrolledWindow, saved: SectionHeights) {
    if let Some(slot) = section_heights_slot(sidebar) {
        slot.heights.set(saved);
    }
    schedule_section_heights(sidebar);
}

/// Call `on_change` with the new heights whenever the user chooses a section
/// height: a divider drag that moved it, or Albums Reveal All.
pub(crate) fn connect_section_heights_changed(
    sidebar: &gtk::ScrolledWindow,
    on_change: Rc<dyn Fn(SectionHeights)>,
) {
    if let Some(slot) = section_heights_slot(sidebar) {
        slot.on_change.replace(Some(on_change));
    }
}

/// Show one library's saved expand states through the sections' own
/// steps. Collapsing keeps each section's saved height for its return.
pub(crate) fn set_sections_open(sidebar: &gtk::ScrolledWindow, open: SectionsOpen) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    let Some(setters) = slot.setters.as_ref() else {
        return;
    };
    slot.restoring.set(true);
    (setters.library)(open.library);
    (setters.albums)(open.albums);
    (setters.folders)(open.folders);
    (setters.shared)(open.shared);
    slot.restoring.set(false);
}

/// Call `on_change` whenever the user expands or collapses a section.
pub(crate) fn connect_sections_open_changed(
    sidebar: &gtk::ScrolledWindow,
    on_change: Rc<dyn Fn(SectionsOpen)>,
) {
    if let Some(slot) = section_heights_slot(sidebar) {
        slot.on_open_change.replace(Some(on_change));
    }
}

pub(super) fn sections_open_changed(sidebar: &gtk::ScrolledWindow) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    if slot.restoring.get() {
        return;
    }
    let Some(state) = sidebar_state(sidebar) else {
        return;
    };
    let shared = unsafe {
        sidebar
            .data::<Rc<Cell<bool>>>(SHARES_EXPANDED_KEY)
            .is_none_or(|expanded| expanded.as_ref().get())
    };
    let open = {
        let state = state.borrow();
        SectionsOpen {
            library: state.library_expanded,
            albums: state.albums_expanded,
            folders: state.folders_expanded,
            shared,
        }
    };
    let on_change = slot.on_open_change.borrow().clone();
    if let Some(on_change) = on_change {
        on_change(open);
    }
}

fn save_section_heights(sidebar: &gtk::ScrolledWindow, next: Option<SectionHeights>) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    if let Some(next) = next {
        slot.heights.set(next);
        let on_change = slot.on_change.borrow().clone();
        if let Some(on_change) = on_change {
            on_change(next);
        }
    }
    schedule_section_heights(sidebar);
}

pub(super) fn choose_section_height(sidebar: &gtk::ScrolledWindow, divider: Divider, height: i32) {
    let next =
        section_heights_slot(sidebar).and_then(|slot| slot.heights.get().chosen(divider, height));
    save_section_heights(sidebar, next);
}

/// The divider positions that show the saved heights in the room GTK gives
/// the panes right now.
pub(super) fn section_positions(
    sidebar: &gtk::ScrolledWindow,
) -> Option<section_heights::PanePositions> {
    let slot = section_heights_slot(sidebar)?;
    let state = sidebar_state(sidebar)?;
    let visibility = sidebar_visibility(sidebar);
    let albums_paned = stored_widget::<gtk::Paned>(sidebar, SECTION_PANED_KEY)?;
    let folder_share = stored_widget::<gtk::Paned>(sidebar, FOLDER_SHARE_PANED_KEY)?;
    let album_list = stored_widget::<gtk::ListBox>(sidebar, ALBUM_LIST_KEY)?;
    let share_list = stored_widget::<gtk::ListBox>(sidebar, SHARE_LIST_KEY)?;
    let shares_expanded = unsafe {
        sidebar
            .data::<Rc<Cell<bool>>>(SHARES_EXPANDED_KEY)
            .is_none_or(|expanded| expanded.as_ref().get())
    };
    let state = state.borrow();
    Some(slot.heights.get().positions(PaneSpace {
        albums_open: visibility.albums
            && state.albums_expanded
            && albums_paned.start_child().is_some(),
        folders_open: visibility.folders
            && state.folders_expanded
            && folder_share.start_child().is_some(),
        shared_visible: visibility.network_shares,
        shared_expanded: shares_expanded,
        albums_default: list_natural_height_for_rows(&album_list, STARTUP_VISIBLE_ALBUM_ROWS),
        shared_default: list_natural_height_for_rows(&share_list, STARTUP_VISIBLE_SHARE_ROWS),
        folder_share_max: folder_share.max_position(),
    }))
}

/// Coalesce layout passes into one per main-loop turn: GTK reports new
/// room from inside its allocation, where moving a divider is not allowed.
pub(super) fn schedule_section_heights(sidebar: &gtk::ScrolledWindow) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    if slot.scheduled.replace(true) {
        return;
    }
    let sidebar = sidebar.downgrade();
    glib::idle_add_local_once(move || {
        if let Some(sidebar) = sidebar.upgrade() {
            if let Some(slot) = section_heights_slot(&sidebar) {
                slot.scheduled.set(false);
            }
            apply_section_heights(&sidebar);
        }
    });
}

/// Move each divider to the position that shows the saved heights, unless
/// the user is dragging it or a section animation owns it. Albums goes
/// first so GTK squeezes Folders, then Shared, then Albums.
fn apply_section_heights(sidebar: &gtk::ScrolledWindow) {
    let Some(positions) = section_positions(sidebar) else {
        return;
    };
    let animating = |key| unsafe {
        sidebar
            .data::<Rc<Cell<bool>>>(key)
            .is_some_and(|flag| flag.as_ref().get())
    };
    if let (Some(albums), Some(paned)) = (
        positions.albums,
        stored_widget::<gtk::Paned>(sidebar, SECTION_PANED_KEY),
    ) {
        let target = paned.min_position().saturating_add(albums);
        if paned.is_mapped()
            && !animating(ALBUM_PANE_ANIMATING_KEY)
            && !divider_dragging(&paned)
            && paned.position() != target
        {
            paned.set_position(target);
        }
    }
    if let (Some(target), Some(paned)) = (
        positions.folder_share,
        stored_widget::<gtk::Paned>(sidebar, FOLDER_SHARE_PANED_KEY),
    ) {
        if paned.is_mapped()
            && !animating(FOLDER_PANE_ANIMATING_KEY)
            && !divider_dragging(&paned)
            && paned.position() != target
        {
            paned.set_position(target);
        }
    }
}

/// The finish step of a section animation: show the saved heights in the
/// room the section left or took.
pub(super) fn after_section_animation(
    sidebar: &glib::WeakRef<gtk::ScrolledWindow>,
) -> Rc<dyn Fn()> {
    let sidebar = sidebar.clone();
    Rc::new(move || {
        if let Some(sidebar) = sidebar.upgrade() {
            schedule_section_heights(&sidebar);
        }
    })
}

/// GtkPaned's own drag gestures: the handle drag, plus the press tracking
/// it shares with clicks inside the panes.
pub(super) fn divider_gestures(paned: &gtk::Paned) -> Vec<gtk::GestureDrag> {
    let controllers = paned.observe_controllers();
    (0..controllers.n_items())
        .filter_map(|index| controllers.item(index))
        .filter_map(|item| item.downcast::<gtk::GestureDrag>().ok())
        .collect()
}

fn divider_dragging(paned: &gtk::Paned) -> bool {
    divider_gestures(paned)
        .iter()
        .any(|gesture| gesture.is_active())
}

/// Save a section height when a drag of `paned`'s divider ends somewhere
/// else than it began. A click inside a pane runs the same gesture but
/// leaves the divider where it was, so it saves nothing.
pub(super) fn install_divider_recorder(
    sidebar: &gtk::ScrolledWindow,
    paned: &gtk::Paned,
    divider: Divider,
) {
    let index = match divider {
        Divider::Albums => 0,
        Divider::Shared => 1,
    };
    for gesture in divider_gestures(paned) {
        let weak_sidebar = sidebar.downgrade();
        let weak_paned = paned.downgrade();
        gesture.connect_drag_begin(move |_, _, _| {
            if let (Some(sidebar), Some(paned)) = (weak_sidebar.upgrade(), weak_paned.upgrade()) {
                if let Some(slot) = section_heights_slot(&sidebar) {
                    slot.drag_from[index].set(Some(paned.position()));
                }
            }
        });
        let weak_sidebar = sidebar.downgrade();
        let weak_paned = paned.downgrade();
        gesture.connect_drag_end(move |_, _, _| {
            let (Some(sidebar), Some(paned)) = (weak_sidebar.upgrade(), weak_paned.upgrade())
            else {
                return;
            };
            let Some(slot) = section_heights_slot(&sidebar) else {
                return;
            };
            let Some(from) = slot.drag_from[index].take() else {
                return;
            };
            let to = paned.position();
            let next = match divider {
                Divider::Albums => {
                    let min = paned.min_position();
                    slot.heights.get().dragged(
                        divider,
                        from - min,
                        to - min,
                        paned.max_position() - min,
                    )
                }
                Divider::Shared => {
                    slot.heights
                        .get()
                        .dragged(divider, from, to, paned.max_position())
                }
            };
            if std::env::var_os("PIC_SIDEBAR_TRACE").is_some() {
                eprintln!(
                    "[sidebar] divider {divider:?} drag {from} -> {to}; saved {:?}",
                    next
                );
            }
            save_section_heights(&sidebar, next);
        });
    }
    // The keyboard moves the divider too (F8 focuses it, the arrow keys move
    // it, Enter accepts, Escape cancels). Each step is a choice, saved after
    // GtkPaned's own handler; returning whether the divider has focus keeps
    // GTK's answer for the key.
    for signal in ["move-handle", "accept-position", "cancel-position"] {
        let weak_sidebar = sidebar.downgrade();
        paned.connect_local(signal, true, move |values| {
            let paned = values[0].get::<gtk::Paned>().ok()?;
            if let Some(sidebar) = weak_sidebar.upgrade() {
                let height = match divider {
                    Divider::Albums => paned.position() - paned.min_position(),
                    Divider::Shared => paned.max_position() - paned.position(),
                };
                choose_section_height(&sidebar, divider, height);
            }
            Some(paned.is_focus().to_value())
        });
    }
}

fn sidebar_pane_ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    // Smoothstep: zero velocity at both ends, so the pane does not visibly
    // snap when the Revealer starts or when the native handle disappears.
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn animate_sidebar_pane_position(
    paned: &gtk::Paned,
    from: i32,
    to: i32,
    generation: Rc<Cell<u64>>,
    expected_generation: u64,
    animating: Rc<Cell<bool>>,
    on_complete: Option<Rc<dyn Fn()>>,
) {
    // A pane that is not on screen (a collapsed section restored at
    // startup) has nothing to animate: go straight to the end.
    if from == to || !paned.is_mapped() {
        if generation.get() == expected_generation {
            paned.set_position(to);
            animating.set(false);
            if let Some(callback) = on_complete.as_ref() {
                callback();
            }
        }
        return;
    }

    let started = std::time::Instant::now();
    paned.add_tick_callback(move |paned, _| {
        if generation.get() != expected_generation {
            return glib::ControlFlow::Break;
        }

        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let progress = (elapsed_ms / f64::from(ALBUM_PANE_ANIMATION_MS)).clamp(0.0, 1.0);
        let eased = sidebar_pane_ease(progress);
        let position = f64::from(from) + f64::from(to - from) * eased;
        paned.set_position(position.round() as i32);

        if progress >= 1.0 {
            paned.set_position(to);
            animating.set(false);
            if let Some(callback) = on_complete.as_ref() {
                callback();
            }
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}
