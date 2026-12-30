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
    /// What is on screen instead of `heights` while Library's divider is
    /// dragged or a double-clicked divider glides to its place.
    pub(super) showing: Cell<Option<SectionHeights>>,
    /// Shared's height while it is in use or after a Reveal All, instead of
    /// the saved one. Never saved; the user's own choice of a height ends it.
    pub(super) shared_now: Cell<Option<i32>>,
    /// The divider pressed last, and when: a double click is two of those.
    pub(super) last_press: Cell<Option<(Divider, u32)>>,
    pub(super) library: Option<SectionRoom>,
    pub(super) shared_rows: Option<SlidingRows>,
    /// Who to tell when a section is expanded or collapsed.
    pub(super) on_open_change: RefCell<Option<Rc<dyn Fn(SectionsOpen)>>>,
    /// Set while saved expand states are being shown, so they are not
    /// reported back as new choices.
    pub(super) restoring: Cell<bool>,
    pub(super) setters: Option<SectionSetters>,
}

impl SectionHeightsSlot {
    fn shown(&self) -> SectionHeights {
        self.showing.get().unwrap_or(self.resting())
    }

    /// What is on screen once nothing is dragged or glides.
    fn resting(&self) -> SectionHeights {
        let heights = self.heights.get();
        match self.shared_now.get() {
            Some(height) => heights.with(Divider::Shared, height),
            None => heights,
        }
    }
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
        slot.shared_now.set(None);
    }
    schedule_section_heights(sidebar);
}

/// Call `on_change` with the new heights whenever the user chooses a section
/// height: a divider drag that moved it, or Reveal All.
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

/// The user chose a height with `divider`: Shared's own ends what it had
/// while in use.
fn shared_chosen(sidebar: &gtk::ScrolledWindow, divider: Divider) {
    if let (Divider::Shared, Some(slot)) = (divider, section_heights_slot(sidebar)) {
        slot.shared_now.set(None);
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
    shared_chosen(sidebar, divider);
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
    let shares_expanded = shares_open(sidebar);
    let state = state.borrow();
    Some(slot.shown().positions(PaneSpace {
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
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    if let Some(library) = &slot.library {
        library.show(slot.shown());
    }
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
            && !divider_dragging(&slot, 0, &paned)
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
            && !shared_sliding(&slot)
            && !divider_dragging(&slot, 1, &paned)
            && paned.position() != target
        {
            paned.set_position(target);
        }
    }
}

fn shared_sliding(slot: &SectionHeightsSlot) -> bool {
    let rows = slot.shared_rows.as_ref();
    rows.is_some_and(|rows| rows.sliding().is_some())
}

/// A drag of Library's divider: where it began.
#[derive(Clone, Copy)]
pub(super) struct LibraryDrag {
    pointer: f64,
    height: i32,
    /// It began with the second press of a double click.
    twice: bool,
}

impl LibraryDrag {
    pub(super) fn begin(sidebar: &gtk::ScrolledWindow, pointer: f64, twice: bool) -> Option<Self> {
        let height = shown_height(sidebar, Divider::Library)?;
        Some(Self {
            pointer,
            height,
            twice,
        })
    }
}

/// The pointer is at `y`: Library's divider follows it, as far as the
/// sections below can give way.
pub(super) fn library_dragged(sidebar: &gtk::ScrolledWindow, began: LibraryDrag, y: f64) {
    let (Some(slot), Some(most)) = (section_heights_slot(sidebar), library_most(sidebar)) else {
        return;
    };
    let to = began.height + (y - began.pointer).round() as i32;
    let to = to.clamp(0, most.max(0));
    slot.showing
        .set(Some(slot.resting().with(Divider::Library, to)));
    apply_section_heights(sidebar);
}

pub(super) fn end_library_drag(sidebar: &gtk::ScrolledWindow, began: LibraryDrag) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    let to = slot.showing.take().and_then(|shown| shown.library);
    let moved = to.map_or(0, |to| (to - began.height).abs());
    if began.twice && moved <= CLICK_WOBBLE {
        return fit_section(sidebar, Divider::Library);
    }
    let next = to
        .filter(|_| moved > 0)
        .and_then(|to| slot.heights.get().chosen(Divider::Library, to));
    save_section_heights(sidebar, next);
}

/// On every section divider.
pub(super) const DIVIDER_TOOLTIP: &str = "Drag to resize. Double-click to fit.";

/// How far a click may move a divider and still be a click, in pixels.
const CLICK_WOBBLE: i32 = 3;

/// Whether this press of `divider` makes a double click with the one before.
pub(super) fn pressed_twice(
    sidebar: &gtk::ScrolledWindow,
    divider: Divider,
    gesture: &gtk::GestureDrag,
) -> bool {
    let Some(slot) = section_heights_slot(sidebar) else {
        return false;
    };
    let now = gesture.current_event_time();
    let limit = sidebar.settings().gtk_double_click_time().max(0) as u32;
    let twice = slot
        .last_press
        .get()
        .is_some_and(|(last, then)| last == divider && now.wrapping_sub(then) <= limit);
    // A third press starts a new pair.
    slot.last_press.set((!twice).then_some((divider, now)));
    twice
}

/// The height the section sized by `divider` has on screen.
fn shown_height(sidebar: &gtk::ScrolledWindow, divider: Divider) -> Option<i32> {
    let paned = |key| stored_widget::<gtk::Paned>(sidebar, key);
    Some(match divider {
        Divider::Library => {
            stored_widget::<gtk::ScrolledWindow>(sidebar, LIBRARY_SCROLL_KEY)?.height()
        }
        Divider::Albums => {
            let paned = paned(SECTION_PANED_KEY)?;
            paned.position() - paned.min_position()
        }
        Divider::Shared => {
            let paned = paned(FOLDER_SHARE_PANED_KEY)?;
            paned.max_position() - paned.position()
        }
    })
}

/// A double click on `divider`: it glides to just below the last row of the
/// section above it, or as near as the room allows, and stays there.
pub(super) fn fit_section(sidebar: &gtk::ScrolledWindow, divider: Divider) {
    let list = match divider {
        Divider::Library => LIBRARY_LIST_KEY,
        Divider::Albums => ALBUM_LIST_KEY,
        Divider::Shared => FOLDER_LIST_KEY,
    };
    let (Some(slot), Some(list), Some(from)) = (
        section_heights_slot(sidebar),
        stored_widget::<gtk::ListBox>(sidebar, list),
        shown_height(sidebar, divider),
    ) else {
        return;
    };
    let rows = all_rows_height(sidebar, divider, &list);
    // The room a divider has, and what its section may become in it.
    let (room, most) = match divider {
        Divider::Library => (rows, rows),
        Divider::Albums | Divider::Shared => {
            let key = if divider == Divider::Albums {
                SECTION_PANED_KEY
            } else {
                FOLDER_SHARE_PANED_KEY
            };
            let Some(paned) = stored_widget::<gtk::Paned>(sidebar, key) else {
                return;
            };
            let most = paned.max_position() - paned.min_position();
            (paned.max_position(), most)
        }
    };
    let next = slot.heights.get().fitted(divider, rows, room);
    let to = match divider {
        Divider::Library => rows,
        Divider::Albums => next.albums.unwrap_or(rows).min(most),
        Divider::Shared => next.shared.unwrap_or(0).min(most),
    };
    shared_chosen(sidebar, divider);
    save_and_glide(sidebar, divider, next, from, to);
}

/// Reveal All in Library or Albums: the section above `divider` grows until
/// all its rows show, or as far as the room allows.
pub(super) fn reveal_rows(sidebar: &gtk::ScrolledWindow, divider: Divider) {
    let (list, most) = match divider {
        Divider::Library => (LIBRARY_LIST_KEY, None),
        Divider::Albums => (ALBUM_LIST_KEY, pane_room(sidebar, SECTION_PANED_KEY)),
        Divider::Shared => return,
    };
    let (Some(slot), Some(list), Some(from)) = (
        section_heights_slot(sidebar),
        stored_widget::<gtk::ListBox>(sidebar, list),
        shown_height(sidebar, divider),
    ) else {
        return;
    };
    let heights = slot.heights.get();
    let rows = all_rows_height(sidebar, divider, &list);
    let next = heights.revealed(divider, rows);
    let collapsed = divider == Divider::Albums
        && sidebar_state(sidebar).is_some_and(|state| !state.borrow().albums_expanded);
    if collapsed {
        // The section opens to the height saved here.
        save_section_heights(sidebar, (next != heights).then_some(next));
    } else if from < rows {
        let to = rows.min(most.unwrap_or(rows));
        save_and_glide(sidebar, divider, next, from, to);
    }
}

/// Why Shared gets another height than the one it rests at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SharedUse {
    BranchOpened,
    /// A branch closed, or other rows are listed.
    FewerRows,
    RevealAll,
    /// Reveal All in Folders.
    RevealFolders,
}

/// Shared grows for its rows and goes back when they are gone; Folders gives
/// way, or takes the room back.
pub(super) fn size_shared(sidebar: &gtk::ScrolledWindow, why: SharedUse) {
    let (Some(slot), Some(folders), Some(shares), Some(room), Some(from)) = (
        section_heights_slot(sidebar),
        stored_widget::<gtk::ListBox>(sidebar, FOLDER_LIST_KEY),
        stored_widget::<gtk::ListBox>(sidebar, SHARE_LIST_KEY),
        pane_room(sidebar, FOLDER_SHARE_PANED_KEY),
        shown_height(sidebar, Divider::Shared),
    ) else {
        return;
    };
    if why == SharedUse::FewerRows && slot.shared_now.get().is_none() {
        return;
    }
    // Heights are counted from the least GtkPaned leaves each section.
    let rows = |list: &gtk::ListBox| {
        (list_natural_height_for_rows(list, usize::MAX) - least_height(list)).max(0)
    };
    // Collapsed, Shared does not take that least from the room.
    let open = shares_open(sidebar);
    let room = if open {
        room
    } else {
        (room - least_height(&shares)).max(0)
    };
    let default = list_natural_height_for_rows(&shares, STARTUP_VISIBLE_SHARE_ROWS);
    let rest = slot.heights.get().shared.unwrap_or(default);
    let now = SharedNow {
        rest,
        shared_rows: rows(&shares),
        folder_rows: rows(&folders),
        room,
    };
    let branch_open = folder_rows(&shares).iter().any(|row| unsafe {
        row.data::<Folder>("picasa-folder-record")
            .is_some_and(|folder| !folder.as_ref().imported_root)
    });
    slot.shared_now.set(match why {
        SharedUse::FewerRows if !branch_open => None,
        SharedUse::BranchOpened | SharedUse::FewerRows => now.in_use(),
        SharedUse::RevealAll => now.revealed(),
        SharedUse::RevealFolders => Some(now.gives_way(from, default)),
    });
    if !open || shared_sliding(&slot) {
        // It opens to this height.
        return schedule_section_heights(sidebar);
    }
    let to = slot.shared_now.get().unwrap_or(rest).min(room);
    glide_to(sidebar, Divider::Shared, from, to);
}

/// The least height the scrolling rows of `list` ask for.
fn least_height(list: &gtk::ListBox) -> i32 {
    let scroll = list.ancestor(gtk::ScrolledWindow::static_type());
    scroll.map_or(0, |scroll| scroll.measure(gtk::Orientation::Vertical, -1).0)
}

fn shares_open(sidebar: &gtk::ScrolledWindow) -> bool {
    unsafe {
        sidebar
            .data::<Rc<Cell<bool>>>(SHARES_EXPANDED_KEY)
            .is_none_or(|expanded| expanded.as_ref().get())
    }
}

/// Hidden rows must not keep room for themselves: a closed revealer without a
/// transition still asks for its child's least height.
fn show_rows(revealer: &gtk::Revealer, shown: bool) {
    revealer.set_reveal_child(shown);
    if let Some(rows) = revealer.child() {
        rows.set_visible(shown);
    }
}

/// Open or close Shared: its rows slide, and the divider above it, when
/// Folders is open, comes along.
pub(super) fn slide_shared(
    sidebar: &gtk::ScrolledWindow,
    revealer: &gtk::Revealer,
    rows: &SlidingRows,
    open: bool,
) {
    let slide = rows.begin();
    let settle = {
        let (sidebar, revealer, rows) = (sidebar.clone(), revealer.clone(), rows.clone());
        move || {
            rows.rest();
            show_rows(&revealer, open);
            schedule_section_heights(&sidebar);
        }
    };
    let (Some(slot), Some(list), Some(paned)) = (
        section_heights_slot(sidebar),
        stored_widget::<gtk::ListBox>(sidebar, SHARE_LIST_KEY),
        stored_widget::<gtk::Paned>(sidebar, FOLDER_SHARE_PANED_KEY),
    ) else {
        return settle();
    };
    if !paned.settings().is_gtk_enable_animations() || !revealer.is_mapped() {
        return settle();
    }
    let split = paned
        .start_child()
        .is_some_and(|folders| folders.is_visible());
    let least = least_height(&list);
    let all_rows = list.measure(gtk::Orientation::Vertical, -1).1;
    let before = rows.sliding();
    let height = list
        .ancestor(gtk::ScrolledWindow::static_type())
        .map_or(0, |scroll| scroll.height());
    // The divider's position once Shared shows its heading only.
    let lowest = if open || before.is_some() {
        paned.max_position()
    } else {
        paned.max_position() + least
    };
    let full = match (before, open, split) {
        (Some((full, _)), false, _) => full,
        (None, false, true) => height,
        (None, false, false) => height.min(all_rows),
        (_, true, true) => {
            let default = list_natural_height_for_rows(&list, STARTUP_VISIBLE_SHARE_ROWS);
            let chosen = slot.resting().shared.unwrap_or(default);
            (chosen + least).min(lowest - paned.min_position())
        }
        (_, true, false) => {
            let heading = revealer
                .prev_sibling()
                .map_or(0, |heading| heading.height());
            all_rows.min(paned.height() - heading)
        }
    };
    let from = match before {
        Some((_, shown)) => shown,
        None if open => 0,
        None => full,
    };
    let to = if open { full } else { 0 };
    show_rows(revealer, true);
    rows.slide(full, from);
    slot.showing.set(None);

    let rows = rows.clone();
    let started = std::time::Instant::now();
    sidebar.add_tick_callback(move |sidebar, _| {
        if !rows.is_current(slide) {
            return glib::ControlFlow::Break;
        }
        let (shown, done) = pane_step(started, from, to);
        rows.slide(full, shown);
        let folders_move = unsafe {
            sidebar
                .data::<Rc<Cell<bool>>>(FOLDER_PANE_ANIMATING_KEY)
                .is_some_and(|flag| flag.as_ref().get())
        };
        if split && !folders_move {
            paned.set_position(lowest - shown);
        }
        if done {
            settle();
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

/// The height that shows all rows of `list`, the section above `divider`.
/// Library rests at what its scroller asks for, padding included; a glide to
/// anything else would jump at its end.
fn all_rows_height(sidebar: &gtk::ScrolledWindow, divider: Divider, list: &gtk::ListBox) -> i32 {
    let library = (divider == Divider::Library)
        .then(|| stored_widget::<gtk::ScrolledWindow>(sidebar, LIBRARY_SCROLL_KEY))
        .flatten();
    match library {
        Some(scroll) => scroll.measure(gtk::Orientation::Vertical, -1).1,
        None => list_natural_height_for_rows(list, usize::MAX),
    }
}

/// How far the divider of the pane at `key` can move.
fn pane_room(sidebar: &gtk::ScrolledWindow, key: &str) -> Option<i32> {
    let paned = stored_widget::<gtk::Paned>(sidebar, key)?;
    Some(paned.max_position() - paned.min_position())
}

/// Save `next`, and let `divider` glide to it from the height on screen.
fn save_and_glide(
    sidebar: &gtk::ScrolledWindow,
    divider: Divider,
    next: SectionHeights,
    from: i32,
    to: i32,
) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    save_section_heights(sidebar, (next != slot.heights.get()).then_some(next));
    glide_to(sidebar, divider, from, to);
}

/// Let `divider` glide between two heights; then the resting ones show.
fn glide_to(sidebar: &gtk::ScrolledWindow, divider: Divider, from: i32, to: i32) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    slot.showing.set(None);
    let animate = sidebar.settings().is_gtk_enable_animations() && sidebar.is_mapped();
    if from != to && animate {
        let heights = slot.resting();
        slot.showing.set(Some(heights.with(divider, from)));
        glide_section(sidebar, divider, heights, from, to);
    }
    schedule_section_heights(sidebar);
}

/// Whether a divider still glides to its place.
pub(super) fn section_gliding(sidebar: &gtk::ScrolledWindow) -> bool {
    section_heights_slot(sidebar).is_some_and(|slot| slot.showing.get().is_some())
}

/// Move `divider` from one height to another, as smoothly as a section
/// opens. A drag, or another glide, takes over.
fn glide_section(
    sidebar: &gtk::ScrolledWindow,
    divider: Divider,
    heights: SectionHeights,
    from: i32,
    to: i32,
) {
    let started = std::time::Instant::now();
    let last = Cell::new(heights.with(divider, from));
    sidebar.add_tick_callback(move |sidebar, _| {
        let Some(slot) = section_heights_slot(sidebar) else {
            return glib::ControlFlow::Break;
        };
        if slot.showing.get() != Some(last.get()) {
            return glib::ControlFlow::Break;
        }
        let (height, done) = pane_step(started, from, to);
        let step = heights.with(divider, height);
        last.set(step);
        slot.showing.set((!done).then_some(step));
        apply_section_heights(sidebar);
        if done {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

/// The line GtkPaned draws between its panes.
pub(super) fn divider_line(paned: &gtk::Paned) -> Option<gtk::Widget> {
    std::iter::successors(paned.first_child(), |child| child.next_sibling())
        .find(|child| child.css_name() == "separator")
}

/// The dividers on screen, from the top, each with the widget that shows it.
pub(super) fn dividers(sidebar: &gtk::ScrolledWindow) -> Vec<(Divider, gtk::Widget)> {
    let pane = |key| stored_widget::<gtk::Paned>(sidebar, key).and_then(|pane| divider_line(&pane));
    let library = stored_widget::<gtk::Box>(sidebar, LIBRARY_LINE_KEY).map(|line| line.upcast());
    [
        (Divider::Library, library),
        (Divider::Albums, pane(SECTION_PANED_KEY)),
        (Divider::Shared, pane(FOLDER_SHARE_PANED_KEY)),
    ]
    .into_iter()
    .filter_map(|(divider, line)| Some((divider, line.filter(|line| line.is_mapped())?)))
    .collect()
}

/// Move `divider` by `down` pixels (up when negative), as far as there is
/// room, and save it.
pub(super) fn move_divider(sidebar: &gtk::ScrolledWindow, divider: Divider, down: i32) {
    let most = match divider {
        Divider::Library => library_most(sidebar),
        Divider::Albums => pane_room(sidebar, SECTION_PANED_KEY),
        Divider::Shared => pane_room(sidebar, FOLDER_SHARE_PANED_KEY),
    };
    let (Some(height), Some(most)) = (shown_height(sidebar, divider), most) else {
        return;
    };
    // Shared is below its divider: down makes it smaller.
    let grow = if divider == Divider::Shared {
        -down
    } else {
        down
    };
    choose_section_height(sidebar, divider, (height + grow).clamp(0, most.max(0)));
}

/// The most Library's rows can have: the sections below keep their least.
fn library_most(sidebar: &gtk::ScrolledWindow) -> Option<i32> {
    let below = stored_widget::<gtk::Paned>(sidebar, SECTION_PANED_KEY)?;
    let spare = below.height() - below.measure(gtk::Orientation::Vertical, -1).0;
    Some(shown_height(sidebar, Divider::Library)? + spare)
}

/// Whether a press at `y` is on `paned`'s divider, not inside a pane.
fn on_divider(paned: &gtk::Paned, y: f64) -> bool {
    divider_line(paned)
        .filter(|line| line.is_visible())
        .and_then(|line| line.compute_bounds(paned))
        .is_some_and(|line| {
            let reach = 4.0;
            let (top, bottom) = (f64::from(line.y()), f64::from(line.y() + line.height()));
            y >= top - reach && y <= bottom + reach
        })
}

/// The finish step of a section animation:/// The finish step of a section animation: show the saved heights in the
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

/// Whether the user is dragging the divider of `paned`, `index` in `drag_from`.
fn divider_dragging(slot: &SectionHeightsSlot, index: usize, paned: &gtk::Paned) -> bool {
    slot.drag_from[index].get().is_some()
        && divider_gestures(paned)
            .iter()
            .any(|gesture| gesture.is_active())
}

/// The user took hold of the divider of `paned`, `index` in `drag_from`.
pub(super) fn divider_drag_began(sidebar: &gtk::ScrolledWindow, paned: &gtk::Paned, index: usize) {
    if let Some(slot) = section_heights_slot(sidebar) {
        slot.showing.set(None);
        slot.drag_from[index].set(Some(paned.position()));
    }
}

/// The user let go of the divider; `twice` when it was a double click.
pub(super) fn divider_drag_ended(
    sidebar: &gtk::ScrolledWindow,
    paned: &gtk::Paned,
    divider: Divider,
    index: usize,
    twice: bool,
) {
    let Some(slot) = section_heights_slot(sidebar) else {
        return;
    };
    let Some(from) = slot.drag_from[index].take() else {
        return;
    };
    let to = paned.position();
    if twice && (to - from).abs() <= CLICK_WOBBLE {
        // After GtkPaned has finished with the press.
        let sidebar = sidebar.clone();
        glib::idle_add_local_once(move || fit_section(&sidebar, divider));
        return;
    }
    let next = match divider {
        Divider::Library | Divider::Albums => {
            let min = paned.min_position();
            slot.heights
                .get()
                .dragged(divider, from - min, to - min, paned.max_position() - min)
        }
        Divider::Shared => slot
            .heights
            .get()
            .dragged(divider, from, to, paned.max_position()),
    };
    if std::env::var_os("PIC_SIDEBAR_TRACE").is_some() {
        eprintln!(
            "[sidebar] divider {divider:?} drag {from} -> {to}; saved {:?}",
            next
        );
    }
    if to != from {
        shared_chosen(sidebar, divider);
    }
    save_section_heights(sidebar, next);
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
        Divider::Library => return, // Not a pane: `library_divider`.
        Divider::Albums => 0,
        Divider::Shared => 1,
    };
    if let Some(line) = divider_line(paned) {
        line.set_tooltip_text(Some(DIVIDER_TOOLTIP));
    }
    let twice = Rc::new(Cell::new(false));
    for gesture in divider_gestures(paned) {
        let weak_sidebar = sidebar.downgrade();
        let weak_paned = paned.downgrade();
        let twice_from = twice.clone();
        gesture.connect_drag_begin(move |gesture, _, y| {
            // GtkPaned has turned down a press beside the divider by now. That
            // press also ends its gesture, before this runs: a position kept
            // from it would make the next click look like a drag.
            if !gesture.is_active() {
                return;
            }
            if let (Some(sidebar), Some(paned)) = (weak_sidebar.upgrade(), weak_paned.upgrade()) {
                twice_from.set(on_divider(&paned, y) && pressed_twice(&sidebar, divider, gesture));
                divider_drag_began(&sidebar, &paned, index);
            }
        });
        let twice = twice.clone();
        let weak_sidebar = sidebar.downgrade();
        let weak_paned = paned.downgrade();
        gesture.connect_drag_end(move |_, _, _| {
            if let (Some(sidebar), Some(paned)) = (weak_sidebar.upgrade(), weak_paned.upgrade()) {
                divider_drag_ended(&sidebar, &paned, divider, index, twice.take());
            }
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
            // An arrow key pressed in a pane arrives here too, and moves nothing.
            let sidebar = weak_sidebar.upgrade().filter(|_| paned.is_focus());
            if let Some(sidebar) = sidebar {
                let height = match divider {
                    Divider::Library | Divider::Albums => paned.position() - paned.min_position(),
                    Divider::Shared => paned.max_position() - paned.position(),
                };
                choose_section_height(&sidebar, divider, height);
            }
            Some(paned.is_focus().to_value())
        });
    }
}

fn sidebar_pane_ease(t: f64) -> f64 {
    // The curve and time GtkRevealer gives Library, so all sections feel alike.
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Where something that left `from` at `started` is on its way to `to`, and
/// whether it is there.
fn pane_step(started: std::time::Instant, from: i32, to: i32) -> (i32, bool) {
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let progress = (elapsed_ms / f64::from(ALBUM_PANE_ANIMATION_MS)).clamp(0.0, 1.0);
    let at = f64::from(from) + f64::from(to - from) * sidebar_pane_ease(progress);
    (at.round() as i32, progress >= 1.0)
}

pub(super) fn animate_sidebar_pane_position(
    paned: &gtk::Paned,
    rows: &SlidingRows,
    from: i32,
    to: i32,
    generation: Rc<Cell<u64>>,
    expected_generation: u64,
    animating: Rc<Cell<bool>>,
    on_complete: Option<Rc<dyn Fn()>>,
) {
    let finish = {
        let rows = rows.clone();
        move |paned: &gtk::Paned| {
            rows.rest();
            paned.set_position(to);
            animating.set(false);
            if let Some(callback) = on_complete.as_ref() {
                callback();
            }
        }
    };
    // A pane that is not on screen (a collapsed section restored at
    // startup) has nothing to animate: go straight to the end.
    let animate = paned.settings().is_gtk_enable_animations() && paned.is_mapped();
    if from == to || !animate {
        if generation.get() == expected_generation {
            finish(paned);
        }
        return;
    }

    // Closing again halfway: the rows are as high as they were going to be.
    let full = match rows.sliding() {
        Some((full, _)) if to < from => full,
        _ => from.max(to),
    };
    rows.slide(full, from);
    let rows = rows.clone();
    let started = std::time::Instant::now();
    paned.add_tick_callback(move |paned, _| {
        if generation.get() != expected_generation {
            return glib::ControlFlow::Break;
        }
        let (position, done) = pane_step(started, from, to);
        if done {
            finish(paned);
            return glib::ControlFlow::Break;
        }
        rows.slide(full, position);
        paned.set_position(position);
        glib::ControlFlow::Continue
    });
}
