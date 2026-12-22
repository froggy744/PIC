//! The titles under the compact rail's icons.
//!
//! They appear and leave together when a drag takes the rail past the width
//! that has room for them. A leaving title fades while its line folds away, so
//! the icons below glide up instead of jumping. It never asks for width, so
//! it cannot hold the rail open while it leaves.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene};
use gtk4 as gtk;
use libadwaita as adw;

const FOLD_MS: u32 = 200;
/// Space between an icon and its title.
const GAP: i32 = 3;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct RailLabel {
        pub(super) label: OnceCell<gtk::Label>,
        /// Share of the line's height in the layout, 0..1.
        pub(super) progress: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RailLabel {
        const NAME: &'static str = "PicRailLabel";
        type Type = super::RailLabel;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for RailLabel {
        fn dispose(&self) {
            if let Some(label) = self.label.get() {
                label.unparent();
            }
        }
    }

    impl WidgetImpl for RailLabel {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let label = self.label.get().expect("built");
            let natural = label.measure(orientation, -1).1;
            let progress = self.progress.get();
            if orientation == gtk::Orientation::Horizontal {
                (0, if progress > 0.0 { natural } else { 0 }, -1, -1)
            } else {
                let height = (f64::from(GAP + natural) * progress).round() as i32;
                (height, height, -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let label = self.label.get().expect("built");
            let progress = self.progress.get();
            label.set_child_visible(progress > 0.0);
            if progress <= 0.0 {
                return;
            }
            let (minimum, natural, _, _) = label.measure(gtk::Orientation::Horizontal, -1);
            // At rest a long title ends in "…"; on the move it keeps its
            // shape and the rail's edge cuts it.
            let label_width = if progress < 1.0 {
                natural
            } else {
                natural.min(width).max(minimum)
            };
            let height = label.measure(gtk::Orientation::Vertical, -1).1;
            let x = (width - label_width) as f32 / 2.0;
            let at = graphene::Point::new(x.round(), GAP as f32);
            let transform = gtk::gsk::Transform::new().translate(&at);
            label.allocate(label_width, height, -1, Some(transform));
        }
    }
}

glib::wrapper! {
    pub struct RailLabel(ObjectSubclass<imp::RailLabel>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl RailLabel {
    fn new(text: &str) -> Self {
        let line: Self = glib::Object::new();
        line.add_css_class("rail-label");
        line.set_overflow(gtk::Overflow::Hidden);
        let label = gtk::Label::new(Some(text));
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_parent(&line);
        let _ = line.imp().label.set(label);
        line
    }

    fn set_progress(&self, progress: f64) {
        let imp = self.imp();
        imp.progress.set(progress);
        // Gone before its line has folded, so no half-cut text is left.
        let opacity = ((progress - 0.35) / 0.65).clamp(0.0, 1.0);
        imp.label.get().expect("built").set_opacity(opacity);
        self.queue_resize();
    }
}

/// One button of the rail while its title folds. A button has a minimum
/// height, so left alone it would shrink only for the first part of the fold,
/// and its icon would go up and then down again.
struct Row {
    line: glib::WeakRef<RailLabel>,
    button: glib::WeakRef<gtk::Widget>,
    folded: f64,
    open: f64,
}

impl Row {
    fn new(line: &RailLabel, progress: f64) -> Self {
        let button = line.ancestor(gtk::Button::static_type());
        let height = |progress: f64| {
            line.set_progress(progress);
            button.as_ref().map_or(0.0, |button| {
                button.set_height_request(-1);
                f64::from(button.measure(gtk::Orientation::Vertical, -1).1)
            })
        };
        let (folded, open) = (height(0.0), height(1.0));
        line.set_progress(progress);
        Self {
            line: line.downgrade(),
            button: button.as_ref().map(|it| it.downgrade()).unwrap_or_default(),
            folded,
            open,
        }
    }

    fn set(&self, progress: f64, height: i32) {
        if let Some(line) = self.line.upgrade() {
            line.set_progress(progress);
        }
        if let Some(button) = self.button.upgrade() {
            button.set_height_request(height);
        }
    }

    fn release(&self) {
        if let Some(button) = self.button.upgrade() {
            button.set_height_request(-1);
        }
    }
}

/// All titles of the rail. They share one movement.
#[derive(Default)]
pub(super) struct RailLabels {
    lines: RefCell<Vec<RailLabel>>,
    shown: Cell<bool>,
    fold: RefCell<Option<adw::TimedAnimation>>,
}

impl RailLabels {
    /// A new title, to be placed right under its icon.
    pub(super) fn add(&self, text: &str) -> RailLabel {
        let line = RailLabel::new(text);
        line.set_progress(if self.shown.get() { 1.0 } else { 0.0 });
        self.lines.borrow_mut().push(line.clone());
        line
    }

    /// The width of the title at `index`, shown or not.
    pub(super) fn title_width(&self, index: usize) -> Option<i32> {
        let lines = self.lines.borrow();
        let label = lines.get(index)?.imp().label.get()?;
        Some(label.measure(gtk::Orientation::Horizontal, -1).1)
    }

    /// Show or hide the titles. Off screen the change is immediate; turning
    /// back half-way continues from where they are.
    pub(super) fn set_shown(&self, shown: bool) {
        if self.shown.replace(shown) == shown {
            return;
        }
        let lines = self.lines.borrow();
        let Some(first) = lines.first() else {
            return;
        };
        let from = first.imp().progress.get();
        if let Some(running) = self.fold.take() {
            running.pause();
        }
        let rows: Rc<Vec<Row>> = Rc::new(lines.iter().map(|line| Row::new(line, from)).collect());
        let target = adw::CallbackAnimationTarget::new({
            let rows = rows.clone();
            move |value| {
                // Whole pixels are shared out over the rows, so the lowest
                // one does not take a step for each of those above it.
                let mut end = 0.0_f64;
                for row in rows.iter() {
                    let start = end.round();
                    end += row.folded + (row.open - row.folded) * value;
                    row.set(value, (end.round() - start) as i32);
                }
            }
        });
        let to = if shown { 1.0 } else { 0.0 };
        let fold = adw::TimedAnimation::new(first, from, to, FOLD_MS, target);
        fold.set_easing(adw::Easing::EaseOutCubic);
        fold.connect_done(move |_| rows.iter().for_each(Row::release));
        fold.play();
        self.fold.replace(Some(fold));
    }
}
