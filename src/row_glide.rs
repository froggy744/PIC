//! Draws the highlight that glides between rows (`row_highlight`): a box that
//! goes round a menu's items or a sidebar list and paints behind them. The
//! rows paint no hover fill of their own (`right_click_menu.css`,
//! `sidebar_action_consistency.css`).

use crate::row_highlight::{Row, RowHighlight};
use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::time::Duration;

/// How strong the highlight is, in the rows' text colour.
const FILL: f32 = 0.11;
/// How long a list must be still after scrolling before a row is lit again.
const SCROLL_SETTLE: Duration = Duration::from_millis(110);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyMove {
    Next,
    Previous,
    First,
    Last,
}

/// The row a key moves to, past those that cannot be chosen and round the
/// ends. `usable` has one entry per row.
fn key_target(usable: &[bool], current: Option<usize>, key: KeyMove) -> Option<usize> {
    let count = usable.len();
    let mut forwards = 0..count;
    let mut backwards = (0..count).rev();
    match (key, current) {
        (KeyMove::First, _) | (KeyMove::Next, None) => forwards.find(|&at| usable[at]),
        (KeyMove::Last, _) | (KeyMove::Previous, None) => backwards.find(|&at| usable[at]),
        (KeyMove::Next, Some(from)) => (1..=count)
            .map(|step| (from + step) % count)
            .find(|&at| usable[at]),
        (KeyMove::Previous, Some(from)) => (1..=count)
            .map(|step| (from + count - step) % count)
            .find(|&at| usable[at]),
    }
}

/// What is at a height of the box.
enum Under {
    Row(gtk::Widget),
    /// Nothing to light: a row that cannot be chosen, or already is.
    Blocked,
    /// Between rows.
    Gap,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct RowGlide {
        pub(super) highlight: RefCell<RowHighlight>,
        /// The rows are this list's; without one, the buttons in the box.
        pub(super) rows_of: RefCell<Option<gtk::ListBox>>,
        /// The lit row, which Enter chooses in a menu.
        pub(super) current: glib::WeakRef<gtk::Widget>,
        /// Left edge and width of the lit row.
        pub(super) across: Cell<(f32, f32)>,
        /// Where the pointer is, in the box.
        pub(super) pointer: Cell<Option<(f64, f64)>>,
        /// The same in the window: GTK also reports a motion when only the
        /// rows moved.
        pub(super) in_window: Cell<Option<(f64, f64)>>,
        /// The lit row was chosen by a key, and stays until the pointer moves.
        pub(super) keyed: Cell<bool>,
        /// The time of the last step, while steps are being made.
        pub(super) stepped: Cell<Option<i64>>,
        /// Counts scroll movements, to know the last one.
        pub(super) scrolls: Cell<u64>,
        pub(super) scrolling: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowGlide {
        const NAME: &'static str = "PicRowGlide";
        type Type = super::RowGlide;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for RowGlide {
        fn constructed(&self) {
            self.parent_constructed();
            let glide = self.obj();
            glide.set_orientation(gtk::Orientation::Vertical);
            glide.add_css_class("row-glide");
            let motion = gtk::EventControllerMotion::new();
            let weak = glide.downgrade();
            let follow = move |motion: &gtk::EventControllerMotion, x: f64, y: f64| {
                if let (Some(glide), Some(event)) = (weak.upgrade(), motion.current_event()) {
                    // A row's own menu is a surface over the rows.
                    let surface = glide.native().and_then(|native| native.surface());
                    if event.surface() == surface {
                        glide.pointer_moved(event.position(), x, y);
                    }
                }
            };
            motion.connect_enter({
                let follow = follow.clone();
                move |motion, x, y| follow(motion, x, y)
            });
            motion.connect_motion(follow);
            let weak = glide.downgrade();
            motion.connect_leave(move |_| {
                if let Some(glide) = weak.upgrade() {
                    glide.imp().pointer.set(None);
                    glide.imp().in_window.set(None);
                    glide.imp().keyed.set(false);
                    glide.choose(None);
                }
            });
            glide.add_controller(motion);
        }
    }

    impl WidgetImpl for RowGlide {
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            // A list's rows came, went or moved under a pointer at rest.
            if self.rows_of.borrow().is_some() && self.pointer.get().is_some() {
                self.obj().look_again();
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw_highlight(snapshot);
            self.parent_snapshot(snapshot);
        }
    }

    impl BoxImpl for RowGlide {}
}

glib::wrapper! {
    pub struct RowGlide(ObjectSubclass<imp::RowGlide>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl RowGlide {
    /// For a menu: the buttons put in it are the rows.
    pub(crate) fn for_items() -> Self {
        glib::Object::new()
    }

    /// Round `list`, whose rows are then lit by the glide.
    pub(crate) fn round(list: &gtk::ListBox) -> Self {
        let glide = Self::for_items();
        glide.append(list);
        glide.imp().rows_of.replace(Some(list.clone()));
        let weak = glide.downgrade();
        list.connect_selected_rows_changed(move |_| {
            if let Some(glide) = weak.upgrade() {
                glide.look_again();
            }
        });
        glide
    }

    /// While `adjustment` scrolls the rows, none is lit: the light would run
    /// through every row that passes under the pointer.
    pub(crate) fn wait_for_scroll(&self, adjustment: &gtk::Adjustment) {
        let weak = self.downgrade();
        let last = Cell::new(adjustment.value());
        adjustment.connect_value_changed(move |adjustment| {
            let moved = adjustment.value() - last.replace(adjustment.value());
            let Some(glide) = weak.upgrade() else {
                return;
            };
            let imp = glide.imp();
            let Some((x, y)) = imp.pointer.get() else {
                return;
            };
            // The rows moved, not the pointer.
            imp.pointer.set(Some((x, y + moved)));
            if imp.keyed.get() {
                return;
            }
            imp.scrolling.set(true);
            let ticket = imp.scrolls.get() + 1;
            imp.scrolls.set(ticket);
            glide.choose(None);
            let weak = glide.downgrade();
            glib::timeout_add_local_once(SCROLL_SETTLE, move || {
                let Some(glide) = weak.upgrade() else {
                    return;
                };
                if glide.imp().scrolls.get() == ticket {
                    glide.imp().scrolling.set(false);
                    glide.look_under_pointer();
                }
            });
        });
    }

    fn items(&self) -> Vec<gtk::Button> {
        let mut items = Vec::new();
        let mut child = self.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if let Ok(button) = widget.downcast::<gtk::Button>() {
                items.push(button);
            }
        }
        items
    }

    fn bounds(&self, row: &gtk::Widget) -> Option<graphene::Rect> {
        row.compute_bounds(self)
    }

    fn under(&self, y: f64) -> Under {
        if let Some(list) = self.imp().rows_of.borrow().as_ref() {
            let point = graphene::Point::new(0.0, y as f32);
            let row = self
                .compute_point(list, &point)
                .and_then(|at| list.row_at_y(at.y() as i32));
            return match row {
                Some(row) if row.is_selected() => Under::Blocked,
                Some(row) if row.is_sensitive() => Under::Row(row.upcast()),
                Some(_) => Under::Blocked,
                None => Under::Gap,
            };
        }
        let at = self.items().into_iter().find(|item| {
            item.is_visible()
                && self.bounds(item.upcast_ref()).is_some_and(|bounds| {
                    (bounds.y()..bounds.y() + bounds.height()).contains(&(y as f32))
                })
        });
        match at {
            Some(item) if item.is_sensitive() => Under::Row(item.upcast()),
            Some(_) => Under::Blocked,
            None => Under::Gap,
        }
    }

    fn pointer_moved(&self, in_window: Option<(f64, f64)>, x: f64, y: f64) {
        let imp = self.imp();
        let before = imp.in_window.replace(in_window);
        imp.pointer.set(Some((x, y)));
        // The first report after a key may be the rows scrolling under a
        // pointer that has rested since the menu opened.
        let first = before.is_none() && imp.keyed.get();
        if in_window.is_some() && (before == in_window || first) {
            return;
        }
        imp.keyed.set(false);
        self.look_under_pointer();
    }

    fn look_under_pointer(&self) {
        let imp = self.imp();
        if imp.scrolling.get() || imp.keyed.get() {
            return;
        }
        let Some((_, y)) = imp.pointer.get() else {
            return;
        };
        match self.under(y) {
            Under::Row(row) => self.choose(Some(&row)),
            Under::Blocked => self.choose(None),
            // It stays on the row it was on, if that is still there.
            Under::Gap => {
                let current = imp.current.upgrade().filter(|row| row.is_mapped());
                self.choose(current.as_ref());
            }
        }
    }

    /// Look once more when GTK has finished what it is doing.
    fn look_again(&self) {
        let weak = self.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(glide) = weak.upgrade() {
                glide.look_under_pointer();
            }
        });
    }

    fn choose(&self, row: Option<&gtk::Widget>) {
        let imp = self.imp();
        imp.current.set(row);
        let bounds = row.and_then(|row| self.bounds(row));
        if let Some(bounds) = &bounds {
            imp.across.set((bounds.x(), bounds.width()));
        }
        imp.highlight.borrow_mut().go(bounds.map(as_row));
        self.start_steps();
    }

    /// The menu item Enter chooses.
    pub(crate) fn current_item(&self) -> Option<gtk::Button> {
        self.imp().current.upgrade().and_downcast()
    }

    /// Move to another menu item by key, and return it.
    pub(crate) fn key_move(&self, to: KeyMove) -> Option<gtk::Button> {
        let items = self.items();
        let usable: Vec<bool> = items
            .iter()
            .map(|item| item.is_visible() && item.is_sensitive())
            .collect();
        let current = self.current_item();
        let current = current.and_then(|current| items.iter().position(|item| *item == current));
        let item = &items[key_target(&usable, current, to)?];
        self.imp().keyed.set(true);
        self.choose(Some(item.upcast_ref()));
        Some(item.clone())
    }

    fn start_steps(&self) {
        let stepped = &self.imp().stepped;
        if stepped.get().is_some() {
            return;
        }
        let Some(clock) = self.frame_clock() else {
            return;
        };
        stepped.set(Some(clock.frame_time()));
        self.add_tick_callback(|glide, clock| {
            let imp = glide.imp();
            let now = clock.frame_time();
            let since = now - imp.stepped.replace(Some(now)).unwrap_or(now);
            // After a stall it goes on from where it was, without a leap.
            let seconds = (since as f64 / 1e6).clamp(0.0, 0.05);
            let animate = glide.settings().is_gtk_enable_animations();
            let moving = imp.highlight.borrow_mut().step(seconds, animate);
            glide.queue_draw();
            if moving {
                return glib::ControlFlow::Continue;
            }
            imp.stepped.set(None);
            glib::ControlFlow::Break
        });
    }

    fn outline(&self, row: Row) -> gsk::RoundedRect {
        let (x, width) = self.imp().across.get();
        let rect = graphene::Rect::new(x, row.top as f32, width, row.height as f32);
        // Settings > Corner style marks the window.
        let square = self
            .root()
            .is_some_and(|window| window.has_css_class("corner-style-square"));
        gsk::RoundedRect::from_rect(rect, if square { 2.0 } else { 6.0 })
    }

    /// The theme's `pic_row_highlight`, or a tint of its text colour.
    fn fill(&self) -> gdk::RGBA {
        #[allow(deprecated)]
        let named = self.style_context().lookup_color("pic_row_highlight");
        named.unwrap_or_else(|| {
            let text = self.color();
            text.with_alpha(text.alpha() * FILL)
        })
    }

    fn draw_highlight(&self, snapshot: &gtk::Snapshot) {
        let Some(shown) = self.imp().highlight.borrow().shown() else {
            return;
        };
        let outline = self.outline(Row {
            top: shown.top,
            height: shown.height,
        });
        let colour = self.fill();
        let strength = colour.alpha() * shown.opacity as f32;
        snapshot.push_rounded_clip(&outline);
        snapshot.append_color(&colour.with_alpha(strength), outline.bounds());
        snapshot.pop();
    }
}

fn as_row(bounds: graphene::Rect) -> Row {
    Row {
        top: f64::from(bounds.y()),
        height: f64::from(bounds.height()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_skip_what_cannot_be_chosen_and_go_round() {
        use KeyMove::*;
        let usable = [false, true, false, true];
        for (current, key, expected) in [
            (None, Next, Some(1)),
            (None, Previous, Some(3)),
            (Some(1), Next, Some(3)),
            (Some(3), Next, Some(1)),
            (Some(1), Previous, Some(3)),
            (Some(3), First, Some(1)),
            (Some(1), Last, Some(3)),
        ] {
            assert_eq!(
                key_target(&usable, current, key),
                expected,
                "{current:?} {key:?}"
            );
        }
        assert_eq!(key_target(&[false, false], None, Next), None);
        assert_eq!(key_target(&[], None, Last), None);
    }

    /// End in a long menu scrolls it, and GTK reports the pointer, at rest
    /// since the menu opened, on the row that came under it.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_resting_pointer_does_not_take_over_from_a_key() {
        gtk::init().unwrap();
        let glide = RowGlide::for_items();
        let rows = ["First", "Last"].map(gtk::Button::with_label);
        rows.iter().for_each(|row| glide.append(row));
        let window = gtk::Window::new();
        window.set_child(Some(&glide));
        window.present();
        while glide.height() == 0 {
            glib::MainContext::default().iteration(true);
        }
        let pointer = |y: f64| glide.pointer_moved(Some((5.0, y)), 5.0, y);

        glide.key_move(KeyMove::Last);
        pointer(5.0);
        assert_eq!(glide.current_item().as_ref(), Some(&rows[1]));
        pointer(6.0);
        assert_eq!(glide.current_item().as_ref(), Some(&rows[0]), "it moved");
        window.close();
    }
}
