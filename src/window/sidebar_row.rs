//! The windowed navigation row: the compact rail beside the split view.
//!
//! The rail and the full sidebar are two widgets, but the user sees one panel
//! with one edge. AdwOverlaySplitView animates the full sidebar's width; this
//! row gives the rail its width with the same spring, started in the same
//! call, so the two widths always add up to one edge that moves straight from
//! one panel's width to the other's. Between the two, the pages stay in place
//! and cross-fade instead of sliding over each other.

use std::cell::{Cell, OnceCell, RefCell};

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene};
use gtk4 as gtk;
use libadwaita as adw;

/// How the rail arrives or leaves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum RailMotion {
    /// The rail and the full sidebar trade places: cross-fade in place.
    #[default]
    Swap,
    /// No full sidebar beside the photos: the rail slides at the edge.
    Slide,
}

/// Opacity of the full sidebar and of the rail when the rail has `progress`
/// (0..1) of its width. Each leaves before the other is fully in, so their
/// labels are never both strong at once.
fn page_opacities(progress: f64) -> (f64, f64) {
    let arrive = |share: f64| {
        let t = ((share - 0.35) / 0.65).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    (arrive(1.0 - progress), arrive(progress))
}

/// The window's top-left corner while its buttons sit on the left.
struct HeldCorner {
    buttons: gtk::Widget,
    /// The same buttons, painted at full strength.
    still: gtk::WidgetPaintable,
    /// The same group in the content header while that spans the rail.
    spanning_buttons: gtk::Widget,
    /// Fills the content header beside its own start buttons.
    header_fill: gtk::Widget,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SidebarRow {
        pub(super) backdrop: OnceCell<gtk::Widget>,
        pub(super) band: OnceCell<adw::HeaderBar>,
        pub(super) split: OnceCell<gtk::Widget>,
        pub(super) rail: OnceCell<gtk::Widget>,
        /// Paints the full sidebar in place while the split slides it.
        pub(super) full_page: OnceCell<gtk::WidgetPaintable>,
        pub(super) animation: OnceCell<adw::SpringAnimation>,
        pub(super) settled: RefCell<Option<Box<dyn Fn()>>>,
        /// See [`super::SidebarRow::hold_corner`].
        pub(super) corner: RefCell<Option<HeldCorner>>,
        /// The corner as last on screen, and for how many more frames to
        /// paint it: a page that was hidden has no picture of itself yet.
        pub(super) corner_before: RefCell<Option<(gdk::Paintable, u8)>>,
        /// Share of the rail's width in the layout, 0..1.
        pub(super) progress: Cell<f64>,
        pub(super) shown: Cell<bool>,
        pub(super) moving: Cell<bool>,
        pub(super) motion: Cell<RailMotion>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SidebarRow {
        const NAME: &'static str = "PicSidebarRow";
        type Type = super::SidebarRow;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for SidebarRow {
        fn dispose(&self) {
            for child in [&self.backdrop, &self.split, &self.rail] {
                if let Some(child) = child.get() {
                    child.unparent();
                }
            }
        }
    }

    impl SidebarRow {
        pub(super) fn rail_width(&self) -> i32 {
            let rail = self.rail.get().expect("built");
            if rail.get_visible() {
                rail.measure(gtk::Orientation::Horizontal, -1).0
            } else {
                0
            }
        }

        fn reserved_width(&self) -> i32 {
            (f64::from(self.rail_width()) * self.progress.get()).round() as i32
        }

        fn swapping(&self) -> bool {
            self.moving.get() && self.motion.get() == RailMotion::Swap
        }
    }

    impl WidgetImpl for SidebarRow {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let split = self.split.get().expect("built");
            let rail = self.rail.get().expect("built");
            if orientation == gtk::Orientation::Horizontal {
                let (minimum, natural, _, _) = split.measure(orientation, for_size);
                let reserved = self.reserved_width();
                (minimum + reserved, natural + reserved, -1, -1)
            } else {
                let (split_min, split_nat, _, _) = split.measure(orientation, -1);
                let (rail_min, rail_nat, _, _) = rail.measure(orientation, -1);
                (split_min.max(rail_min), split_nat.max(rail_nat), -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let place = |child: &gtk::Widget, x: i32, width: i32| {
                let at = graphene::Point::new(x as f32, 0.0);
                let transform = gtk::gsk::Transform::new().translate(&at);
                child.allocate(width, height, -1, Some(transform));
            };
            let reserved = self.reserved_width();
            place(self.split.get().expect("built"), reserved, width - reserved);
            let rail = self.rail.get().expect("built");
            if rail.get_visible() {
                let rail_width = self.rail_width();
                let x = match self.motion.get() {
                    RailMotion::Swap => 0,
                    RailMotion::Slide => reserved - rail_width,
                };
                place(rail, x, rail_width);
            }
            let backdrop = self.backdrop.get().expect("built");
            backdrop.set_child_visible(self.swapping());
            if self.swapping() {
                let minimum = backdrop.measure(gtk::Orientation::Horizontal, -1).0;
                place(backdrop, 0, self.obj().panel_edge().max(minimum));
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let row = self.obj();
            let split = self.split.get().expect("built");
            let rail = self.rail.get().expect("built");
            if !self.swapping() {
                row.snapshot_child(split, snapshot);
                row.snapshot_child(rail, snapshot);
                return;
            }
            let (width, height) = (row.width() as f32, row.height() as f32);
            let edge = row.panel_edge() as f32;
            snapshot.push_clip(&graphene::Rect::new(edge, 0.0, width - edge, height));
            row.snapshot_child(split, snapshot);
            snapshot.pop();

            let (full, compact) = page_opacities(self.progress.get());
            snapshot.push_clip(&graphene::Rect::new(0.0, 0.0, edge, height));
            row.snapshot_child(self.backdrop.get().expect("built"), snapshot);
            snapshot.pop();
            // The pages stop short of the backdrop's divider line.
            snapshot.push_clip(&graphene::Rect::new(
                0.0,
                0.0,
                (edge - 1.0).max(0.0),
                height,
            ));
            let page = self.full_page.get().expect("built");
            // Where the page rests in the panel: a theme may give it a margin.
            let rest = page
                .widget()
                .and_then(|page| page.compute_bounds(&page.parent()?))
                .unwrap_or_else(|| graphene::Rect::new(0.0, 0.0, width, height));
            let corner = self.corner.borrow();
            let corner = corner.as_ref().and_then(|corner| {
                let bounds = corner.buttons.compute_bounds(&page.widget()?)?;
                Some((corner, bounds.offset_r(rest.x(), rest.y())))
            });
            let paint_page = |area: graphene::Rect| {
                snapshot.push_clip(&area);
                snapshot.save();
                snapshot.translate(&rest.top_left());
                page.snapshot(
                    snapshot,
                    f64::from(page.intrinsic_width()),
                    f64::from(rest.height()),
                );
                snapshot.restore();
                snapshot.pop();
            };
            if full > 0.0 {
                snapshot.push_opacity(full);
                if let Some((_, held)) = &corner {
                    // Around the held buttons, which are painted below.
                    let (right, bottom) = (held.x() + held.width(), held.y() + held.height());
                    paint_page(graphene::Rect::new(right, 0.0, width, bottom));
                    paint_page(graphene::Rect::new(0.0, bottom, width, height));
                } else {
                    paint_page(graphene::Rect::new(0.0, 0.0, width, height));
                }
                snapshot.pop();
            }
            if compact > 0.0 {
                snapshot.push_opacity(compact);
                row.snapshot_child(rail, snapshot);
                snapshot.pop();
            }
            snapshot.pop();
            // Above everything: the rail is narrower than the buttons.
            if let Some((corner, held)) = &corner {
                snapshot.save();
                snapshot.translate(&held.top_left());
                let (width, height) = (f64::from(held.width()), f64::from(held.height()));
                match self.corner_before.take() {
                    Some((before, frames)) => {
                        before.snapshot(snapshot, width, height);
                        if frames > 1 {
                            self.corner_before.replace(Some((before, frames - 1)));
                        }
                    }
                    None => corner.still.snapshot(snapshot, width, height),
                }
                snapshot.restore();
            }
        }
    }
}

glib::wrapper! {
    pub struct SidebarRow(ObjectSubclass<imp::SidebarRow>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl SidebarRow {
    /// `full_page` is the full sidebar's column inside `split`.
    pub(super) fn new(
        rail: &impl IsA<gtk::Widget>,
        split: &adw::OverlaySplitView,
        full_page: &impl IsA<gtk::Widget>,
    ) -> Self {
        let row: Self = glib::Object::new();
        row.set_overflow(gtk::Overflow::Hidden);
        let imp = row.imp();
        // The panel's own background, as wide as the moving edge: a header
        // band like the pages', and the divider line on the edge itself.
        let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let band = adw::HeaderBar::new();
        band.set_show_start_title_buttons(false);
        band.set_show_end_title_buttons(false);
        band.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
        band.add_css_class("layout-left-header");
        backdrop.append(&band);
        let _ = imp.band.set(band);
        backdrop.add_css_class("navigation-sidebar");
        backdrop.add_css_class("sidebar-row-backdrop");
        backdrop.set_can_target(false);
        backdrop.set_child_visible(false);
        let backdrop = backdrop.upcast::<gtk::Widget>();
        let split_widget = split.clone().upcast::<gtk::Widget>();
        let rail = rail.clone().upcast::<gtk::Widget>();
        for child in [&backdrop, &split_widget, &rail] {
            child.set_parent(&row);
        }
        imp.shown.set(rail.get_visible());
        imp.progress.set(if rail.get_visible() { 1.0 } else { 0.0 });
        let _ = imp.backdrop.set(backdrop);
        let _ = imp.split.set(split_widget);
        let _ = imp.rail.set(rail);
        let _ = imp
            .full_page
            .set(gtk::WidgetPaintable::new(Some(full_page)));

        let weak = row.downgrade();
        let target = adw::CallbackAnimationTarget::new(move |value| {
            if let Some(row) = weak.upgrade() {
                row.imp().progress.set(value.clamp(0.0, 1.0));
                row.glide_header_fill();
                row.queue_resize();
            }
        });
        // AdwOverlaySplitView's own spring (adw-overlay-split-view.c).
        let animation = adw::SpringAnimation::new(
            split,
            0.0,
            1.0,
            adw::SpringParams::new(1.0, 0.5, 500.0),
            target,
        );
        let weak = row.downgrade();
        animation.connect_done(move |_| {
            if let Some(row) = weak.upgrade() {
                row.settle();
            }
        });
        let _ = imp.animation.set(animation);
        row
    }

    /// The moving panel's header band. The caller keeps its height and
    /// visibility like the rail's own header.
    pub(super) fn header_band(&self) -> adw::HeaderBar {
        self.imp().band.get().expect("built").clone()
    }

    /// Keep the window's top-left corner still while the pages trade places.
    /// With the window buttons on the left, the content header spans the
    /// window once the rail has arrived, with the same buttons in the same
    /// spot. `buttons` is that group in the full sidebar's header and
    /// `spanning_buttons` the one in the content header; `header_fill` is the content header's title, which glides to where the
    /// spanning header will have it. `None`: the pages own the corner.
    pub(super) fn hold_corner(&self, corner: Option<(&gtk::Widget, &gtk::Widget, &gtk::Widget)>) {
        let imp = self.imp();
        if let Some(old) = imp.corner.take() {
            old.header_fill.set_margin_end(0);
        }
        imp.corner.replace(
            corner.map(|(buttons, spanning_buttons, header_fill)| HeldCorner {
                buttons: buttons.clone(),
                still: gtk::WidgetPaintable::new(Some(buttons)),
                spanning_buttons: spanning_buttons.clone(),
                header_fill: header_fill.clone(),
            }),
        );
        self.glide_header_fill();
    }

    /// The content header starts at the rail's edge now and at the window's
    /// edge once it spans: it gains the rail's width at its start.
    fn glide_header_fill(&self) {
        let imp = self.imp();
        let corner = imp.corner.borrow();
        let Some(corner) = corner.as_ref() else {
            return;
        };
        let gained = if imp.moving.get() && imp.motion.get() == RailMotion::Swap {
            f64::from(imp.rail_width()) * imp.progress.get()
        } else {
            0.0
        };
        // Its content is centred in the header, so room kept free at its end
        // moves it like the same room gained at the header's start.
        corner.header_fill.set_margin_end(gained.round() as i32);
    }

    /// Called after every rail change has arrived, animated or not.
    pub(super) fn set_settled_handler(&self, handler: impl Fn() + 'static) {
        self.imp().settled.replace(Some(Box::new(handler)));
    }

    /// Show or hide the rail. Call it together with the split's own change so
    /// both move in step.
    pub(super) fn show_rail(&self, shown: bool, motion: RailMotion) {
        let imp = self.imp();
        if imp.shown.replace(shown) == shown {
            return;
        }
        imp.motion.set(motion);
        let was_moving = imp.moving.replace(true);
        if !shown && !was_moving && motion == RailMotion::Swap {
            let before = imp.corner.borrow().as_ref().map(|corner| {
                let buttons = gtk::WidgetPaintable::new(Some(&corner.spanning_buttons));
                (buttons.current_image(), 2)
            });
            imp.corner_before.replace(before);
        }
        if motion == RailMotion::Swap {
            // The divider belongs to the moving edge until it arrives.
            self.add_css_class("sidebar-row-swapping");
        }
        if shown {
            imp.rail.get().expect("built").set_visible(true);
        }
        let animation = imp.animation.get().expect("built");
        animation.set_value_from(imp.progress.get());
        animation.set_value_to(if shown { 1.0 } else { 0.0 });
        animation.play();
    }

    /// Show or hide the rail at once (Immersive Mode owns the sidebar).
    pub(super) fn set_rail_shown(&self, shown: bool) {
        let imp = self.imp();
        imp.animation.get().expect("built").pause();
        imp.shown.set(shown);
        imp.progress.set(if shown { 1.0 } else { 0.0 });
        self.settle();
    }

    pub(super) fn is_moving(&self) -> bool {
        self.imp().moving.get()
    }

    /// Where the navigation panel ends and the photos begin.
    fn panel_edge(&self) -> i32 {
        let split = self.imp().split.get().expect("built");
        split
            .downcast_ref::<adw::OverlaySplitView>()
            .and_then(|split| split.content())
            .and_then(|content| content.compute_point(self, &graphene::Point::zero()))
            .map_or(0, |point| point.x().round() as i32)
    }

    fn settle(&self) {
        let imp = self.imp();
        imp.moving.set(false);
        imp.corner_before.take();
        self.remove_css_class("sidebar-row-swapping");
        self.glide_header_fill();
        imp.rail.get().expect("built").set_visible(imp.shown.get());
        self.queue_resize();
        if let Some(handler) = imp.settled.borrow().as_ref() {
            handler();
        }
    }
}

/// Fade a header button in when it appears, unless `at_once` says it takes
/// over in the very same spot. A button that takes over from one inside the
/// leaving sidebar is then never seen beside it.
pub(super) fn fade_in_when_shown(button: &gtk::Button, at_once: impl Fn() -> bool + 'static) {
    let weak = button.downgrade();
    let target = adw::CallbackAnimationTarget::new(move |value| {
        if let Some(button) = weak.upgrade() {
            button.set_opacity(value);
        }
    });
    let fade = adw::TimedAnimation::new(button, 0.0, 1.0, 250, target);
    fade.set_easing(adw::Easing::EaseInCubic);
    button.connect_visible_notify(move |button| {
        if button.get_visible() && at_once() {
            fade.skip();
        } else if button.get_visible() {
            fade.play();
        } else {
            fade.reset();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::page_opacities;

    #[test]
    fn the_two_pages_trade_places_without_both_being_strong() {
        assert_eq!(page_opacities(0.0), (1.0, 0.0));
        assert_eq!(page_opacities(1.0), (0.0, 1.0));
        for step in 0..=20 {
            let (full, rail) = page_opacities(f64::from(step) / 20.0);
            assert!(full + rail <= 1.0 + 1e-9, "step {step}: {full} + {rail}");
        }
    }
}
