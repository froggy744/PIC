//! **Compare Mode's GTK adapter** (candidate 38, Stage 4): the one owner of
//! the [`CompareSession`] and the only writer of Compare's widgets.
//!
//! Compare is a cover over the Photos gallery, like the viewer: the gallery
//! stays underneath with its selection and scroll, and the front surface
//! reads the cover's visibility (`FrontSurface::attach_compare`). Each pane
//! is an embedded [`Lightbox`], so decoding, edit recipes, RAW policy, zoom,
//! 1:1 and pan are the viewer's own paths; there is no second render path.
//! A pane always holds exactly one photo; the session decides which.
//!
//! The interface is small: [`CompareWidgets::open`] on a gallery selection,
//! [`CompareWidgets::run_key`] for Compare's key commands, the zoom entry
//! points the InfoBar's slider and 1:1 button use while Compare is in front,
//! and the photo change entry points (`photo_objects`, `pixels_changed`,
//! `marks_changed`, `photos_removed`). Everything else (sync, the active
//! pane, stale results, the return to the gallery) happens inside.
//!
//! Sync: only the active pane's zoom and pan are propagated. A pane becomes
//! active when it is clicked or zoomed. While the adapter itself moves a
//! pane, `syncing` is set so the pane's own reports are not echoed back.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gtk::glib;
use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use libadwaita::prelude::BreakpointBinExt as _;

use super::compare_session::{
    Back, CompareLayout, CompareSession, GalleryReturn, OpenRefused, Pane, PaneTicket, PaneView,
    PhotoId, Reload, Removal, Side, Version, ViewCommand, ViewReport, Zoom,
};
use super::key_dispatch::KeyCommand;
use super::photo_marks::MarkIntent;
use crate::lightbox::Lightbox;
use crate::photo_object::PhotoObject;
use crate::photostrip::Photostrip;
use crate::toolbar_action::{self, icons};

const PANES: [Pane; 2] = [Pane::Reference, Pane::Candidate];

/// The space around each photo, in the viewer's backdrop colour.
const PHOTO_MARGIN: i32 = 12;

/// Put `viewer` at `zoom` (callers guard against its own reports). A
/// manual zoom is a multiple of this viewer's own Fit, so a synced photo of
/// another size shows the same magnification.
fn apply_zoom(viewer: &Lightbox, zoom: Zoom) {
    match zoom.native(viewer.current_fit_scale()) {
        None => viewer.set_one_to_one(true),
        Some(native) => {
            viewer.set_one_to_one(false);
            viewer.set_manual_zoom_scale(native);
        }
    }
}

/// Below this width the stars and hearts leave the bar, which would keep the
/// window from getting narrower; the InfoBar has them for the active photo.
const MARKS_MIN_WIDTH: f64 = 900.0;

/// Wheel steps closer together than this are one flick: the later ones are
/// swallowed.
const WHEEL_PAUSE_MS: u32 = 120;

fn other(pane: Pane) -> Pane {
    match pane {
        Pane::Reference => Pane::Candidate,
        Pane::Candidate => Pane::Reference,
    }
}

/// What Compare tells the rest of the window. All of them describe the
/// active pane only.
pub(super) struct CompareHooks {
    /// The active pane shows `photo`: it is the one photo in front (the
    /// InfoBar and the viewer's Properties panel).
    pub(super) show_photo: Box<dyn Fn(&PhotoObject)>,
    /// The active pane's zoom: native scale (0 is Fit) and its fit scale.
    pub(super) zoom_changed: Box<dyn Fn(f64, f64)>,
    /// The active pane entered or left 1:1.
    pub(super) one_to_one_changed: Box<dyn Fn(bool)>,
    /// A star or the heart beside `photo`'s name was clicked.
    pub(super) mark: Box<dyn Fn(&PhotoObject, MarkIntent)>,
    /// Compare closed: put the gallery back as it was.
    pub(super) restore: Box<dyn Fn(&GalleryReturn)>,
}

/// The stars and heart beside one photo's name. They only show marks and report
/// clicks; the mark command decides and writes.
struct PaneMarks {
    root: gtk::Box,
    stars: [gtk::Button; 5],
    favorite: gtk::Button,
}

impl PaneMarks {
    fn new() -> Self {
        let root = toolbar_action::row();
        root.set_spacing(0);
        root.add_css_class("compare-marks");
        let button = |icon: &str, name: &str| {
            let button = toolbar_action::icon(icon, name, name);
            button.add_css_class("compare-mark");
            // Keys stay with Compare after a click.
            button.set_focus_on_click(false);
            root.append(&button);
            button
        };
        let stars = [1, 2, 3, 4, 5].map(|stars| {
            let name = if stars == 1 {
                "1 star".to_string()
            } else {
                format!("{stars} stars")
            };
            button(icons::UNRATED, &name)
        });
        let favorite = button(icons::FAVOURITE, "Favourite");
        favorite.add_css_class("compare-favourite");
        Self {
            root,
            stars,
            favorite,
        }
    }

    fn show(&self, rating: i32, favorite: bool) {
        let mark = |button: &gtk::Button, on: bool| {
            if on {
                button.add_css_class("marked");
            } else {
                button.remove_css_class("marked");
            }
        };
        for (star, value) in self.stars.iter().zip(1..) {
            let on = rating >= value;
            star.set_icon_name(if on { icons::RATED } else { icons::UNRATED });
            mark(star, on);
        }
        mark(&self.favorite, favorite);
        self.favorite.set_tooltip_text(Some(if favorite {
            "Remove from Favourites"
        } else {
            "Add to Favourites"
        }));
    }
}

/// One side of Compare. The left side is index 0. Which pane (reference or
/// candidate) a side shows depends on which side is pinned.
struct PaneWidgets {
    column: gtk::Box,
    /// This side's name, role, pin, stars and heart, in the bar.
    header: gtk::Box,
    role: gtk::Label,
    title: gtk::Label,
    /// Pinned: this side keeps its photo while the other side is browsed.
    pin: gtk::ToggleButton,
    /// The surface around the photo, styled as the viewer's backdrop.
    mat: gtk::Box,
    viewer: Rc<Lightbox>,
    marks: PaneMarks,
}

pub(super) struct CompareWidgets {
    root: gtk::Box,
    position: gtk::Label,
    /// Means something only while a reference is locked.
    promote: gtk::Button,
    /// Sync while browsing pairs; greyed out while pinned (a pin syncs).
    sync_button: gtk::ToggleButton,
    /// Shows the active photo on both sides, original beside edited.
    original_button: gtk::ToggleButton,
    panes: [PaneWidgets; 2],
    main_viewer: Weak<Lightbox>,
    /// The photos Compare browses, along the bottom.
    strip: RefCell<Option<Rc<Photostrip>>>,
    session: RefCell<CompareSession>,
    photos: RefCell<HashMap<PhotoId, PhotoObject>>,
    /// Set while the adapter writes the pin buttons.
    pin_syncing: Cell<bool>,
    /// Each side's wheel and touchpad scroll not yet turned into a step.
    wheel: [Cell<f64>; 2],
    /// This Compare, for handlers that outlive a call.
    me: RefCell<Weak<CompareWidgets>>,
    /// When (event time, ms) the wheel last stepped.
    last_wheel_step: Cell<Option<u32>>,
    syncing: Rc<Cell<bool>>,
    hooks: RefCell<Option<Rc<CompareHooks>>>,
}

impl CompareWidgets {
    /// Build Compare's cover, hidden. `main_viewer` lends its backdrop style.
    pub(super) fn new(main_viewer: &Rc<Lightbox>) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("compare-view");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_focusable(true);
        root.set_visible(false);

        let bar = gtk::CenterBox::new();
        bar.add_css_class("compare-bar");
        bar.add_css_class("toolbar");
        let position = gtk::Label::new(None);
        position.add_css_class("compare-position");
        let actions = toolbar_action::row();
        let content = |icon: &str, label: &str| {
            let row = toolbar_action::row();
            row.append(&gtk::Image::from_icon_name(icon));
            row.append(&gtk::Label::new(Some(label)));
            row
        };
        let promote = gtk::Button::builder()
            .child(&content(icons::PROMOTE, "Swap"))
            .tooltip_text(
                "Swap reference photo (Shift+W)",
            )
            .build();
        let sync_button = gtk::ToggleButton::builder()
            .child(&content(icons::COMPARE_SYNC, "Sync"))
            .tooltip_text(
                "Sync zoom and pan (Shift+L)",
            )
            .build();
        let original_button = gtk::ToggleButton::builder()
            .child(&content(icons::ORIGINAL, "Original"))
            .tooltip_text("Show original beside edit")
            .build();
        let done = gtk::Button::builder()
            .label("Done")
            .tooltip_text("Back to gallery (Esc)")
            .build();
        for (button, label) in [
            (promote.upcast_ref::<gtk::Widget>(), "Swap"),
            (sync_button.upcast_ref(), "Sync"),
            (original_button.upcast_ref(), "Original"),
            (done.upcast_ref(), "Done"),
        ] {
            toolbar_action::adopt(button, label);
            button.add_css_class("compare-action");
        }
        actions.append(&promote);
        actions.append(&sync_button);
        actions.append(&original_button);
        bar.set_center_widget(Some(&actions));
        // Everything but the photostrip: the bar's contents follow its width.
        let fitted = adw::BreakpointBin::new();
        fitted.set_size_request(360, 200);
        fitted.set_vexpand(true);
        let content_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content_box.append(&bar);
        fitted.set_child(Some(&content_box));
        root.append(&fitted);

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        row.set_homogeneous(true);
        row.set_vexpand(true);
        row.add_css_class("compare-panes");
        content_box.append(&row);

        let make_pane = |role_text: &str| {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            column.add_css_class("compare-pane");
            column.set_hexpand(true);
            column.set_vexpand(true);
            // The side's place in the one bar.
            let header = toolbar_action::row();
            header.add_css_class("compare-pane-header");
            header.set_hexpand(true);
            header.set_halign(gtk::Align::Center);
            let caption = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            caption.add_css_class("compare-pane-caption");
            let role = gtk::Label::new(Some(role_text));
            role.add_css_class("compare-pane-role");
            role.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let title = gtk::Label::new(None);
            title.add_css_class("compare-pane-title");
            title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            let pin = toolbar_action::toggle(
                icons::PIN,
                "Pin",
                "Pin this photo",
            );
            pin.add_css_class("compare-pin");
            caption.append(&title);
            caption.append(&role);
            header.append(&caption);
            header.append(&pin);
            let mat = gtk::Box::new(gtk::Orientation::Vertical, 0);
            mat.set_vexpand(true);
            let viewer = Rc::new(Lightbox::new());
            viewer.root.set_vexpand(true);
            viewer.root.set_margin_top(PHOTO_MARGIN);
            viewer.root.set_margin_bottom(PHOTO_MARGIN);
            viewer.root.set_margin_start(PHOTO_MARGIN);
            viewer.root.set_margin_end(PHOTO_MARGIN);
            mat.append(&viewer.root);
            column.append(&mat);
            let marks = PaneMarks::new();
            header.append(&marks.root);
            row.append(&column);
            PaneWidgets {
                column,
                header,
                role,
                title,
                pin,
                mat,
                viewer,
                marks,
            }
        };
        let panes = [make_pane("Reference"), make_pane("Candidate")];
        // One row: position, left name, actions, right name, Done.
        let start = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        start.set_hexpand(true);
        start.append(&position);
        start.append(&panes[0].header);
        bar.set_start_widget(Some(&start));
        let end = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        end.set_hexpand(true);
        end.append(&panes[1].header);
        end.append(&done);
        bar.set_end_widget(Some(&end));
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            MARKS_MIN_WIDTH,
            adw::LengthUnit::Px,
        ));
        for pane in &panes {
            narrow.add_setter(&pane.marks.root, "visible", Some(&false.to_value()));
        }
        fitted.add_breakpoint(narrow);

        let compare = Rc::new(Self {
            root,
            position,
            promote: promote.clone(),
            sync_button,
            original_button,
            panes,
            main_viewer: Rc::downgrade(main_viewer),
            strip: RefCell::new(None),
            session: RefCell::new(CompareSession::default()),
            photos: RefCell::new(HashMap::new()),
            pin_syncing: Cell::new(false),
            wheel: [Cell::new(0.0), Cell::new(0.0)],
            last_wheel_step: Cell::new(None),
            me: RefCell::new(Weak::new()),
            syncing: Rc::new(Cell::new(false)),
            hooks: RefCell::new(None),
        });
        compare.install(&promote, &done);
        compare
    }

    fn install(self: &Rc<Self>, promote: &gtk::Button, done: &gtk::Button) {
        let weak = Rc::downgrade(self);
        self.me.replace(weak.clone());
        promote.connect_clicked({
            let weak = weak.clone();
            move |_| {
                if let Some(compare) = weak.upgrade() {
                    compare.promote();
                }
            }
        });
        done.connect_clicked({
            let weak = weak.clone();
            move |_| {
                if let Some(compare) = weak.upgrade() {
                    compare.close();
                }
            }
        });
        self.sync_button.connect_toggled({
            let weak = weak.clone();
            move |button| {
                if let Some(compare) = weak.upgrade() {
                    compare
                        .session
                        .borrow_mut()
                        .set_sync_unpinned(button.is_active());
                    compare.show_session_views();
                }
            }
        });
        self.original_button.connect_toggled({
            let weak = weak.clone();
            move |_| {
                if let Some(compare) = weak.upgrade() {
                    compare.original_toggled();
                }
            }
        });
        for (index, widgets) in self.panes.iter().enumerate() {
            let viewer = &widgets.viewer;
            viewer.set_embedded_close_handler({
                let weak = weak.clone();
                move || {
                    // The pane's own close request (its Escape). A
                    // double-click never gets here: Compare zooms instead.
                    if let Some(compare) = weak.upgrade() {
                        glib::idle_add_local_once(move || compare.back());
                    }
                }
            });
            viewer.set_photo_ready_handler({
                let weak = weak.clone();
                move || {
                    if let Some(compare) = weak.upgrade() {
                        compare.pane_ready(compare.pane_at(index));
                    }
                }
            });
            viewer.set_zoom_sync_handler({
                let weak = weak.clone();
                move |_| {
                    if let Some(compare) = weak.upgrade() {
                        compare.pane_zoomed(compare.pane_at(index));
                    }
                }
            });
            viewer.set_one_to_one_sync_handler({
                let weak = weak.clone();
                move |_| {
                    if let Some(compare) = weak.upgrade() {
                        compare.pane_zoomed(compare.pane_at(index));
                    }
                }
            });
            viewer.set_pan_handler({
                let weak = weak.clone();
                move || {
                    if let Some(compare) = weak.upgrade() {
                        compare.pane_panned(compare.pane_at(index));
                    }
                }
            });
            // A press anywhere in a pane makes it active, before the pane's
            // own gestures (pan, double-click) see it. A primary double-click
            // on the photo is Compare's: it zooms instead of the viewer's
            // close.
            let press = gtk::GestureClick::new();
            press.set_button(0);
            press.set_propagation_phase(gtk::PropagationPhase::Capture);
            press.connect_pressed({
                let weak = weak.clone();
                let column = widgets.column.clone();
                let viewer_root = viewer.root.clone();
                move |gesture, n_press, x, y| {
                    let Some(compare) = weak.upgrade() else {
                        return;
                    };
                    compare.set_active(compare.pane_at(index));
                    let on_photo =
                        column
                            .pick(x, y, gtk::PickFlags::DEFAULT)
                            .is_some_and(|picked| {
                                picked == viewer_root || picked.is_ancestor(&viewer_root)
                            });
                    if std::env::var_os("PIC_SCROLL_TRACE").is_some() {
                        let picked = column
                            .pick(x, y, gtk::PickFlags::DEFAULT)
                            .map(|widget| widget.type_().name().to_string());
                        eprintln!(
                            "PIC_COMPARE_TRACE press side={index} n_press={n_press} button={} at=({x:.0},{y:.0}) on_photo={on_photo} picked={picked:?} double_click_zooms={}",
                            gesture.current_button(),
                            compare.session.borrow().double_click_zooms(),
                        );
                    }
                    if n_press == 2 && gesture.current_button() == 1 && on_photo {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        compare.double_clicked(index);
                    }
                }
            });
            widgets.column.add_controller(press);
            // So does a press on its name or pin, before the pin toggles.
            let press = gtk::GestureClick::new();
            press.set_button(0);
            press.set_propagation_phase(gtk::PropagationPhase::Capture);
            press.connect_pressed({
                let weak = weak.clone();
                move |_, _, _, _| {
                    if let Some(compare) = weak.upgrade() {
                        compare.set_active(compare.pane_at(index));
                    }
                }
            });
            widgets.header.add_controller(press);
            for (star, value) in widgets.marks.stars.iter().zip(1..) {
                let weak = weak.clone();
                star.connect_clicked(move |_| {
                    if let Some(compare) = weak.upgrade() {
                        compare.mark(index, MarkIntent::ToggleRating(value));
                    }
                });
            }
            widgets.marks.favorite.connect_clicked({
                let weak = weak.clone();
                move |_| {
                    if let Some(compare) = weak.upgrade() {
                        compare.mark(index, MarkIntent::ToggleFavorite);
                    }
                }
            });
            // Pinning the other side swaps the roles; a pinned side stays
            // pinned (one side is always pinned).
            widgets.pin.connect_toggled({
                let weak = weak.clone();
                move |pin| {
                    if let Some(compare) = weak.upgrade() {
                        compare.pin_toggled(index, pin.is_active());
                    }
                }
            });
            // Plain wheel and touchpad scroll over the browsed side step
            // through the selection; Ctrl+wheel still zooms (the pane's own).
            let scroll =
                gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
            scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
            scroll.connect_scroll({
                let weak = weak.clone();
                move |controller, dx, dy| {
                    crate::scroll_trace::log_scroll_input(
                        if index == 0 {
                            "compare_left"
                        } else {
                            "compare_right"
                        },
                        controller,
                        dx,
                        dy,
                    );
                    let Some(compare) = weak.upgrade() else {
                        return glib::Propagation::Proceed;
                    };
                    let modifiers = controller.current_event_state();
                    if modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK) {
                        return glib::Propagation::Proceed;
                    }
                    let pixels = controller.unit() == gtk::gdk::ScrollUnit::Surface;
                    compare.wheel_scrolled(index, dx + dy, pixels, controller.current_event_time())
                }
            });
            scroll.connect_scroll_end({
                let weak = weak.clone();
                move |_| {
                    if let Some(compare) = weak.upgrade() {
                        compare.wheel[index].set(0.0);
                    }
                }
            });
            widgets.column.add_controller(scroll);
        }
    }

    /// The side (0 left, 1 right) showing `pane`; the session decides.
    fn index(&self, pane: Pane) -> usize {
        self.session.borrow().side_of(pane).index()
    }

    /// The pane side `index` shows; the session decides.
    fn pane_at(&self, index: usize) -> Pane {
        let side = if index == 0 { Side::Left } else { Side::Right };
        self.session.borrow().pane_at(side)
    }

    fn widgets(&self, pane: Pane) -> &PaneWidgets {
        &self.panes[self.index(pane)]
    }

    /// A pin button changed. Pinning keeps that side's photo while the other
    /// side browses; pinning the browsed side makes its photo the reference
    /// where it stands (no reload). Unpinning browses both sides in pairs.
    fn pin_toggled(&self, index: usize, pinned: bool) {
        if self.pin_syncing.get() {
            return;
        }
        if !pinned {
            self.session.borrow_mut().unpin();
        } else {
            let pane = self.pane_at(index);
            let swapped = self.session.borrow_mut().pin(pane);
            if swapped {
                // The swap made both panes' loads stale (the session's
                // generations moved), so no waiting view lands on them.
                self.show_active();
            }
            // Pinned means synced: both panes take the active pane's view.
            self.show_session_views();
        }
        self.write_headers();
    }

    /// Put `strip` along the bottom. Its clicks come to
    /// [`CompareWidgets::show_photo_at`].
    pub(super) fn attach_strip(&self, strip: &Rc<Photostrip>) {
        self.root.append(&strip.root);
        self.strip.replace(Some(strip.clone()));
    }

    /// Show the photo at `position` in the strip.
    pub(super) fn show_photo_at(&self, position: usize) {
        let photo = self.session.borrow().photos().get(position).copied();
        let Some(photo) = photo else {
            return;
        };
        let reload = self.session.borrow_mut().show_photo(photo);
        self.reload(reload);
        // Synced, the side that kept its photo goes to Fit too.
        self.show_session_views();
        self.show_active();
        self.root.grab_focus();
    }

    /// Give the strip the browsed photos: they, their marks or their edits
    /// changed.
    fn fill_strip(&self) {
        let Some(strip) = self.strip.borrow().clone() else {
            return;
        };
        let photos: Vec<PhotoObject> = {
            let objects = self.photos.borrow();
            let session = self.session.borrow();
            let ids = session.photos().iter();
            ids.filter_map(|id| objects.get(id).cloned()).collect()
        };
        let (active, beside) = self.strip_marks();
        strip.show(photos, active);
        strip.show_position(active, beside);
    }

    /// The strip positions of the active photo and of the one beside it.
    fn strip_marks(&self) -> (usize, Option<usize>) {
        let session = self.session.borrow();
        let Some(layout) = session.layout() else {
            return (0, None);
        };
        let position = |photo| session.photos().iter().position(|&id| id == photo);
        let active = &layout.sides[layout.active.index()];
        let beside = &layout.sides[1 - layout.active.index()];
        (
            position(active.photo).unwrap_or(0),
            position(beside.photo).filter(|_| beside.visible && beside.photo != active.photo),
        )
    }

    /// A star or the heart beside the name of side `index`: that side becomes active and
    /// its photo alone is marked.
    fn mark(&self, index: usize, intent: MarkIntent) {
        let pane = self.pane_at(index);
        self.set_active(pane);
        if let (Some(hooks), Some(photo)) = (self.hooks(), self.photo(pane)) {
            (hooks.mark)(&photo, intent);
        }
    }

    /// The Original button: the active photo original beside edited, or back
    /// to the pair.
    fn original_toggled(&self) {
        if self.pin_syncing.get() || !self.is_open() {
            return;
        }
        let reload = self.session.borrow_mut().toggle_original();
        self.reload(reload);
        self.write_headers();
        self.show_active();
    }

    /// Move each pane that is not loading to the view the session holds
    /// for it (a loading pane takes it when it is ready).
    fn show_session_views(&self) {
        for pane in PANES {
            if self.session.borrow().is_loading(pane) {
                continue;
            }
            let view = self.session.borrow().view(pane);
            if let Some(view) = view.filter(|view| *view != self.current_view(pane)) {
                self.apply_view(pane, view);
            }
        }
    }

    /// Step the browsed side, or both sides to the next pair while nothing
    /// is pinned. A pair always starts on the left.
    fn step(&self, direction: i32) {
        let paired = self.session.borrow().is_paired() == Some(true);
        let reload = self.session.borrow_mut().step_candidate(direction);
        self.reload(reload);
        // A new pair opens at Fit; a side that kept its photo goes back too.
        if paired {
            self.show_session_views();
        }
    }

    /// Scroll over side `index` at event time `time` (ms): one step per wheel
    /// notch (or about 60 px of touchpad travel), down or right for the next
    /// photo. Unpinned, either side steps both; pinned, only the browsed side
    /// steps and scroll over the pinned side passes on. A step within
    /// `WHEEL_PAUSE_MS` of the last one is swallowed: one flick of the wheel
    /// sends notches milliseconds apart, which passed photos unseen.
    fn wheel_scrolled(
        &self,
        index: usize,
        delta: f64,
        pixels: bool,
        time: u32,
    ) -> glib::Propagation {
        let trace = std::env::var_os("PIC_SCROLL_TRACE").is_some();
        let paired = self.session.borrow().is_paired() == Some(true);
        // One pane alone steps itself; else pairs step from either side,
        // and pinned only the browsed side steps.
        let steps = match self.session.borrow().solo() {
            Some(solo) => solo == self.pane_at(index),
            None => {
                paired
                    || self.session.borrow().shows_original()
                    || self.pane_at(index) == Pane::Candidate
            }
        };
        if !self.is_open() || !steps {
            if trace {
                eprintln!(
                    "PIC_COMPARE_TRACE wheel side={index} ignored open={} pane={:?}",
                    self.is_open(),
                    self.pane_at(index),
                );
            }
            return glib::Propagation::Proceed;
        }
        let step = if pixels { 60.0 } else { 1.0 };
        let wheel = &self.wheel[index];
        let previous = wheel.get();
        // A change of direction starts over.
        let total = if previous * delta < 0.0 {
            delta
        } else {
            previous + delta
        };
        if total.abs() >= step {
            wheel.set(0.0);
            let recent = self
                .last_wheel_step
                .get()
                .is_some_and(|last| time.wrapping_sub(last) < WHEEL_PAUSE_MS);
            if recent {
                if trace {
                    eprintln!("PIC_COMPARE_TRACE wheel side={index} swallowed (within {WHEEL_PAUSE_MS} ms)");
                }
                return glib::Propagation::Stop;
            }
            self.last_wheel_step.set(Some(time));
            let direction = if total > 0.0 { 1 } else { -1 };
            self.step(direction);
            // The side scrolled is the photo being looked at: it becomes
            // the current (active) photo.
            self.set_active(self.pane_at(index));
            if trace {
                eprintln!(
                    "PIC_COMPARE_TRACE wheel side={index} step={direction} paired={paired} shown={:?}",
                    self.session.borrow().pair_position(),
                );
            }
        } else {
            if trace {
                eprintln!(
                    "PIC_COMPARE_TRACE wheel side={index} pending={total:.3} pixels={pixels}"
                );
            }
            wheel.set(total);
        }
        glib::Propagation::Stop
    }

    /// Tell Compare what to update outside itself.
    pub(super) fn connect(&self, hooks: CompareHooks) {
        self.hooks.replace(Some(Rc::new(hooks)));
    }

    fn hooks(&self) -> Option<Rc<CompareHooks>> {
        self.hooks.borrow().clone()
    }

    pub(super) fn root(&self) -> &gtk::Box {
        &self.root
    }

    pub(super) fn is_open(&self) -> bool {
        self.session.borrow().is_open()
    }

    /// Open Compare on `selection` (the gallery's selected photos in gallery
    /// order). `anchor` is the photo the gallery shows (it becomes the
    /// reference when selected) and `scroll` the gallery's scroll value,
    /// both restored on Escape.
    pub(super) fn open(
        &self,
        selection: &[PhotoObject],
        anchor: Option<PhotoId>,
        scroll: f64,
    ) -> Result<(), OpenRefused> {
        let ids: Vec<PhotoId> = selection.iter().map(PhotoObject::id).collect();
        self.session.borrow_mut().open(&ids, anchor, scroll)?;
        self.show(selection);
        Ok(())
    }

    /// Open Compare on one photo, `anchor`, pinned; the other side browses
    /// the whole gallery `view`.
    pub(super) fn open_on_view(
        &self,
        view: &[PhotoObject],
        anchor: PhotoId,
        scroll: f64,
    ) -> Result<(), OpenRefused> {
        let ids: Vec<PhotoId> = view.iter().map(PhotoObject::id).collect();
        self.session
            .borrow_mut()
            .open_on_view(&ids, anchor, scroll)?;
        self.show(view);
        Ok(())
    }

    /// Open Compare from the viewer on its photo, `anchor`, browsing the
    /// viewer's `photos`; Escape ends in the grid on the current photo.
    pub(super) fn open_from_viewer(
        &self,
        photos: &[PhotoObject],
        anchor: PhotoId,
        scroll: f64,
    ) -> Result<(), OpenRefused> {
        let ids: Vec<PhotoId> = photos.iter().map(PhotoObject::id).collect();
        let mut session = self.session.borrow_mut();
        session.open_on_view(&ids, anchor, scroll)?;
        session.opened_from_viewer();
        drop(session);
        self.show(photos);
        Ok(())
    }

    /// Show the session just opened on `photos`.
    fn show(&self, photos: &[PhotoObject]) {
        let selection = photos;
        self.photos.replace(
            selection
                .iter()
                .map(|photo| (photo.id(), photo.clone()))
                .collect(),
        );
        if let Some(main) = self.main_viewer.upgrade() {
            for pane in &self.panes {
                pane.viewer.use_backdrop_of(&main);
                main.style_as_backdrop(&pane.mat);
            }
        }
        self.fill_strip();
        // Each open starts with Sync off.
        self.sync_button.set_active(false);
        self.root.set_visible(true);
        self.reload(Reload {
            reference: true,
            candidate: true,
        });
        self.show_active();
        self.root.grab_focus();
    }

    /// Escape: leave Compare and put the gallery back.
    pub(super) fn close(&self) {
        let Some(gallery) = self.session.borrow_mut().close() else {
            return;
        };
        self.leave(&gallery);
    }

    /// Compare has closed: put the gallery back (`gallery`).
    fn leave(&self, gallery: &GalleryReturn) {
        self.teardown();
        if let Some(hooks) = self.hooks() {
            (hooks.restore)(gallery);
        }
    }

    /// Escape or mouse Back: step back one layer (a zoom to Fit, one photo
    /// alone to the pair); with nothing left, close.
    pub(super) fn back(&self) {
        let back = self.session.borrow_mut().back();
        if std::env::var_os("PIC_SCROLL_TRACE").is_some() {
            eprintln!("PIC_COMPARE_TRACE back {back:?}");
        }
        match back {
            Back::Fit(panes) => {
                for pane in panes {
                    let viewer = self.widgets(pane).viewer.clone();
                    // The session already holds Fit: no report back.
                    self.syncing.set(true);
                    apply_zoom(&viewer, Zoom::Fit);
                    self.syncing.set(false);
                }
                // Read first: the report flips the InfoBar's 1:1 button,
                // whose handler borrows the session again.
                let active = self.session.borrow().active();
                if let Some(active) = active {
                    self.report_zoom(active);
                }
            }
            Back::Pair(reload) => {
                self.reload(reload);
                self.write_headers();
                self.show_active();
            }
            Back::Close => self.close(),
        }
    }

    /// Another library opened: leave without restoring anything.
    pub(super) fn end(&self) {
        if self.session.borrow_mut().library_switched() {
            self.teardown();
        }
    }

    fn teardown(&self) {
        for pane in &self.panes {
            pane.viewer.close();
        }
        self.root.set_visible(false);
        self.photos.borrow_mut().clear();
        self.fill_strip();
    }

    /// Carry out one of Compare's key commands (and `OpenCompare`, which the
    /// window handles before calling here). True when it was handled.
    pub(super) fn run_key(&self, command: KeyCommand) -> bool {
        if !self.is_open() {
            return false;
        }
        match command {
            KeyCommand::CloseCompare => self.close(),
            KeyCommand::CompareBack => self.back(),
            KeyCommand::CompareCandidate(direction) => self.step(direction),
            KeyCommand::ComparePromote => self.promote(),
            KeyCommand::CompareToggleSync => {
                // The button's toggled handler does the rest. Original
                // beside edited is always synced.
                if self.sync_button.is_sensitive() {
                    self.sync_button.set_active(!self.sync_button.is_active());
                }
            }
            KeyCommand::CompareSwitchPane => {
                let active = self.session.borrow().active();
                let solo = self.session.borrow().solo().is_some();
                if let Some(active) = active.filter(|_| !solo) {
                    self.set_active(other(active));
                }
            }
            _ => return false,
        }
        true
    }

    fn promote(&self) {
        let reload = self.session.borrow_mut().promote();
        self.reload(reload);
    }

    fn set_active(&self, pane: Pane) {
        let changed = self.session.borrow_mut().set_active(pane);
        if changed {
            self.write_headers();
            self.show_active();
        }
    }

    /// Style the active pane and report its photo and zoom.
    fn show_active(&self) {
        let Some(active) = self.session.borrow().active() else {
            return;
        };
        for pane in PANES {
            let widgets = self.widgets(pane);
            for side in [&widgets.column, &widgets.header] {
                if pane == active {
                    side.add_css_class("compare-pane-active");
                } else {
                    side.remove_css_class("compare-pane-active");
                }
            }
        }
        let Some(hooks) = self.hooks() else {
            return;
        };
        if let Some(photo) = self.photo(active) {
            (hooks.show_photo)(&photo);
        }
        self.report_zoom(active);
    }

    fn report_zoom(&self, pane: Pane) {
        let Some(hooks) = self.hooks() else {
            return;
        };
        let viewer = &self.widgets(pane).viewer;
        (hooks.one_to_one_changed)(viewer.is_one_to_one());
        (hooks.zoom_changed)(
            viewer.current_manual_zoom_scale(),
            viewer.current_fit_scale(),
        );
    }

    fn photo(&self, pane: Pane) -> Option<PhotoObject> {
        let id = self.session.borrow().photo(pane)?;
        self.photos.borrow().get(&id).cloned()
    }

    /// Load the panes `reload` names; the others keep their pixels.
    fn reload(&self, reload: Reload) {
        for (pane, wanted) in [
            (Pane::Reference, reload.reference),
            (Pane::Candidate, reload.candidate),
        ] {
            if wanted {
                self.load(pane);
            }
        }
        self.write_headers();
        let active = self.session.borrow().active();
        if let Some(active) = active {
            let active_reloaded = match active {
                Pane::Reference => reload.reference,
                Pane::Candidate => reload.candidate,
            };
            if active_reloaded {
                self.show_active();
            }
        }
    }

    fn load(&self, pane: Pane) {
        let Some(photo) = self.photo(pane) else {
            return;
        };
        let photo = self.version_of(photo, pane);
        // A new photo opens at Fit; its view is applied once it is ready.
        self.session.borrow_mut().load_started(pane);
        self.syncing.set(true);
        self.widgets(pane).viewer.open(vec![photo], 0);
        self.syncing.set(false);
    }

    /// `photo` as `pane` shows it. Original beside edited, both sides get a
    /// detached copy, so the photo itself never carries a view-only recipe.
    fn version_of(&self, photo: PhotoObject, pane: Pane) -> PhotoObject {
        let version = self.session.borrow().version(pane);
        if version == Version::Saved {
            return photo;
        }
        let is_raw = crate::image_format::uses(photo.path(), crate::image_format::DecoderKind::Raw);
        let (original, edited) =
            crate::edit::original_view::viewer_recipes(&photo.edit_recipe(), is_raw);
        photo.view_copy(if version == Version::Original {
            original
        } else {
            edited
        })
    }

    /// The pane's first decode is on screen: give it the session's view
    /// (a candidate change keeps the place being inspected).
    fn pane_ready(&self, pane: Pane) {
        if !self.session.borrow().is_loading(pane) {
            return;
        }
        let view = self.session.borrow_mut().pane_ready(pane);
        if let Some(view) = view {
            self.apply_view(pane, view);
        }
        if self.session.borrow().active() == Some(pane) {
            self.report_zoom(pane);
        }
    }

    /// Draw the session's layout: the position, the toggles and each side's
    /// header and visibility.
    fn write_headers(&self) {
        let Some(layout) = self.session.borrow().layout() else {
            return;
        };
        self.render(&layout);
        let (active, beside) = self.strip_marks();
        if let Some(strip) = self.strip.borrow().as_ref() {
            strip.show_position(active, beside);
        }
    }

    fn render(&self, layout: &CompareLayout) {
        // Insensitive, not hidden, so the bar never shifts.
        self.promote.set_sensitive(layout.pinned);
        self.position.set_text(&layout.position);
        self.pin_syncing.set(true);
        self.sync_button.set_sensitive(!layout.original);
        self.original_button.set_active(layout.original);
        // The original of an offline photo cannot be drawn.
        let active = &layout.sides[layout.active.index()];
        let readable = self
            .photos
            .borrow()
            .get(&active.photo)
            .is_some_and(PhotoObject::original_readable);
        self.original_button
            .set_sensitive(layout.original || readable);
        for (widgets, side) in self.panes.iter().zip(&layout.sides) {
            widgets.column.set_visible(side.visible);
            widgets.header.set_visible(side.visible);
            widgets.pin.set_active(side.pinned);
            widgets.pin.set_sensitive(!layout.original);
            let photo = self.photos.borrow().get(&side.photo).cloned();
            if let Some(photo) = &photo {
                widgets.marks.show(photo.rating(), photo.favorite());
            }
            let name = photo.map(|photo| photo.filename());
            widgets.title.set_text(name.as_deref().unwrap_or_default());
            // The full name, for when the header ellipsises it.
            widgets.title.set_tooltip_text(name.as_deref());
            widgets.role.set_text(side.role);
            // An empty role would push the name off centre.
            widgets.role.set_visible(!side.role.is_empty());
        }
        self.pin_syncing.set(false);
    }

    /// What `pane` shows now.
    fn current_view(&self, pane: Pane) -> PaneView {
        let viewer = &self.widgets(pane).viewer;
        let zoom = if viewer.is_one_to_one() {
            Zoom::OneToOne
        } else {
            Zoom::from_native(
                viewer.current_manual_zoom_scale(),
                viewer.current_fit_scale(),
            )
        };
        PaneView {
            zoom,
            center: viewer.viewport_center(),
        }
    }

    /// The user zoomed `pane` (Ctrl+wheel, keys, 1:1): it becomes active,
    /// and with sync on the other pane follows.
    fn pane_zoomed(&self, pane: Pane) {
        if self.syncing.get() || !self.is_open() {
            return;
        }
        let view = self.current_view(pane);
        if std::env::var_os("PIC_SCROLL_TRACE").is_some() {
            eprintln!(
                "PIC_COMPARE_TRACE zoom pane={pane:?} view={:?} loading={} sync={:?}",
                view.zoom,
                self.session.borrow().is_loading(pane),
                self.session.borrow().sync(),
            );
        }
        // The session decides whether the report is the user's (not a
        // load's own Fit layout) and which panes follow.
        let report = self
            .session
            .borrow_mut()
            .view_reported(pane, view, ViewReport::Zoomed);
        let Some(commands) = report else {
            return;
        };
        self.set_active(pane);
        self.follow(pane, commands);
        self.report_zoom(pane);
    }

    /// `pane` panned: with sync on the other pane follows.
    fn pane_panned(&self, pane: Pane) {
        if self.syncing.get() {
            return;
        }
        let view = self.current_view(pane);
        let report = self
            .session
            .borrow_mut()
            .view_reported(pane, view, ViewReport::Panned);
        if let Some(commands) = report {
            self.follow(pane, commands);
        }
    }

    /// Carry out the session's commands for the panes following `source`.
    fn follow(&self, source: Pane, commands: Vec<ViewCommand>) {
        let pointer = self.widgets(source).viewer.zoom_pointer();
        for command in commands {
            match command {
                ViewCommand::ZoomAtPointer { pane, zoom } => {
                    // The zoomed pane anchors at the pointer once its picture
                    // is laid out, after this report, so its centre here is
                    // still the old one. The other pane zooms around the same
                    // place on screen instead, and the panes show the same
                    // spot.
                    let viewer = self.widgets(pane).viewer.clone();
                    viewer.set_zoom_pointer(pointer);
                    self.syncing.set(true);
                    apply_zoom(&viewer, zoom);
                    self.syncing.set(false);
                }
                ViewCommand::Apply { pane, view, ticket } => {
                    self.apply_view_for(pane, view, ticket)
                }
            }
        }
    }

    /// Move `pane` to `view` without reporting it back.
    fn apply_view(&self, pane: Pane, view: PaneView) {
        let ticket = self.session.borrow().ticket(pane);
        if let Some(ticket) = ticket {
            self.apply_view_for(pane, view, ticket);
        }
    }

    /// Move `pane` to `view`; a re-centre queued after a zoom applies only
    /// while `ticket` is current (the pane still shows that photo's pixels).
    fn apply_view_for(&self, pane: Pane, view: PaneView, ticket: PaneTicket) {
        let viewer = self.widgets(pane).viewer.clone();
        let current = self.current_view(pane);
        self.syncing.set(true);
        if current.zoom != view.zoom {
            apply_zoom(&viewer, view.zoom);
        }
        viewer.set_viewport_center(view.center);
        self.syncing.set(false);
        // A zoom lays out the picture first; centre again once it has, unless
        // the pane has moved on meanwhile (the session says).
        if current.zoom != view.zoom {
            let weak_viewer = Rc::downgrade(&viewer);
            let syncing = self.syncing.clone();
            let compare = self.me.borrow().clone();
            viewer.root.add_tick_callback(move |_, _| {
                let current = compare
                    .upgrade()
                    .is_some_and(|compare| compare.session.borrow().is_current(ticket));
                if let Some(viewer) = weak_viewer.upgrade().filter(|_| current) {
                    syncing.set(true);
                    viewer.set_viewport_center(view.center);
                    syncing.set(false);
                }
                glib::ControlFlow::Break
            });
        }
    }

    // ---- The InfoBar's controls while Compare is in front ----

    /// The 1:1 button: the active pane (and with sync, the other).
    pub(super) fn set_one_to_one(&self, enabled: bool) {
        let Some(active) = self.session.borrow().active() else {
            return;
        };
        // The user's command wins over a view still waiting for the load.
        self.session.borrow_mut().take_over(active);
        let viewer = self.widgets(active).viewer.clone();
        viewer.set_one_to_one(enabled);
        // The pane reports through its 1:1 handler when it changed; a photo
        // that already fits stays at Fit and the button follows it.
        self.report_zoom(active);
    }

    /// A double-click on the photo shown at `index` (0 left, 1 right). With
    /// the Sync toggle on it zooms both photos (Fit and 100%). Otherwise that
    /// photo alone fills Compare (steps then move it one photo at a time),
    /// or, shown alone, side by side comes back on the pair with the photo
    /// browsed to. Compare stays open.
    fn double_clicked(&self, index: usize) {
        let pane = self.pane_at(index);
        // Sync on: the photo zooms between Fit and 100% at the pointer, and
        // its own zoom report brings the other photo along.
        if self.session.borrow().double_click_zooms() {
            self.set_active(pane);
            let viewer = self.widgets(pane).viewer.clone();
            let at_fit = !viewer.is_one_to_one() && viewer.current_manual_zoom_scale() <= 0.0;
            // The user's command wins over a view still waiting for a load.
            self.session.borrow_mut().take_over(pane);
            apply_zoom(&viewer, if at_fit { Zoom::OneToOne } else { Zoom::Fit });
            if std::env::var_os("PIC_SCROLL_TRACE").is_some() {
                eprintln!(
                    "PIC_COMPARE_TRACE double_click side={index} zoom={} sync=on",
                    if at_fit { "1:1" } else { "fit" }
                );
            }
            return;
        }
        if std::env::var_os("PIC_SCROLL_TRACE").is_some() {
            eprintln!("PIC_COMPARE_TRACE double_click side={index} one_photo_alone (Sync off)");
        }
        let reload = self.session.borrow_mut().toggle_solo(pane);
        self.reload(reload);
        self.write_headers();
        self.show_active();
        // Shown alone the pane is about twice as wide: decode its photo
        // again at that size, or the half-width picture is stretched.
        if let Some(solo) = self.session.borrow().solo() {
            self.refresh_once_resized(solo);
        }
    }

    /// Once `pane` has its new width (after a layout change), decode its
    /// photo again for that size; at 1:1 or a manual zoom the native path
    /// already renders at full quality.
    fn refresh_once_resized(&self, pane: Pane) {
        let viewer = Rc::downgrade(&self.widgets(pane).viewer);
        let start = self.widgets(pane).viewer.root.width();
        let frames = Cell::new(0_u8);
        self.widgets(pane)
            .viewer
            .root
            .add_tick_callback(move |root, _| {
                frames.set(frames.get().saturating_add(1));
                if root.width() == start {
                    return if frames.get() < 30 {
                        glib::ControlFlow::Continue
                    } else {
                        glib::ControlFlow::Break
                    };
                }
                if let Some(viewer) = viewer.upgrade() {
                    if !viewer.is_one_to_one() && viewer.current_manual_zoom_scale() <= 0.0 {
                        viewer.refresh_current();
                    }
                }
                glib::ControlFlow::Break
            });
    }

    /// The zoom slider, as a native scale.
    pub(super) fn request_slider_zoom(&self, native_scale: f64) {
        let Some(active) = self.session.borrow().active() else {
            return;
        };
        self.session.borrow_mut().take_over(active);
        self.widgets(active)
            .viewer
            .request_slider_zoom(native_scale);
        // The slider path does not report back (it already shows the value).
        if !self.syncing.get() {
            let view = self.current_view(active);
            let commands = self.session.borrow_mut().view_changed(active, view);
            self.follow(active, commands);
        }
    }

    /// The active pane's native zoom and fit scale, for the slider.
    pub(super) fn current_zoom(&self) -> (f64, f64) {
        let Some(active) = self.session.borrow().active() else {
            return (0.0, 1.0);
        };
        let viewer = &self.widgets(active).viewer;
        (
            viewer.current_manual_zoom_scale(),
            viewer.current_fit_scale(),
        )
    }

    /// The active pane's fit scale (the slider converts with it).
    pub(super) fn current_fit_scale(&self) -> f64 {
        self.current_zoom().1
    }

    // ---- Photo changes ----

    /// The photo objects Compare browses, shown or not, so a photo change
    /// gives them its new values (they may no longer be the gallery's after
    /// a rebuild, and a photo stepped to later must not show stale marks).
    pub(super) fn photo_objects(&self) -> Vec<PhotoObject> {
        if !self.is_open() {
            return Vec::new();
        }
        self.photos.borrow().values().cloned().collect()
    }

    /// These photos' pixels changed (recipe, rotation, rescan): the panes
    /// showing them load again; the other pane keeps its pixels.
    pub(super) fn pixels_changed(&self, ids: &[PhotoId]) {
        let mut reload = Reload::default();
        for id in ids {
            let changed = self.session.borrow_mut().photo_changed(*id);
            reload.reference |= changed.reference;
            reload.candidate |= changed.candidate;
        }
        if reload != Reload::default() {
            self.reload(reload);
        }
        if self.is_open() {
            self.fill_strip();
        }
    }

    /// Marks or a name changed: rewrite the pane headers.
    pub(super) fn marks_changed(&self) {
        if self.is_open() {
            self.write_headers();
            self.fill_strip();
        }
    }

    /// These photos left the library or went to the Trash. Compare goes on
    /// with the rest, or closes back to the gallery with fewer than two.
    pub(super) fn photos_removed(&self, ids: &[PhotoId]) {
        for (index, id) in ids.iter().enumerate() {
            let removal = self.session.borrow_mut().photo_removed(*id);
            match removal {
                Removal::Unchanged => {}
                Removal::Reload(reload) => {
                    self.photos.borrow_mut().remove(id);
                    self.reload(reload);
                }
                Removal::Closed(mut gallery) => {
                    // The photos removed with this one leave the gallery too:
                    // the return must not select or anchor on them.
                    let rest = &ids[index + 1..];
                    gallery.selection.retain(|id| !rest.contains(id));
                    if gallery.anchor.is_some_and(|anchor| rest.contains(&anchor)) {
                        gallery.anchor = None;
                    }
                    self.leave(&gallery);
                    return;
                }
            }
        }
        // A trashed photo clears the InfoBar and Properties: show the active
        // pane's photo there again, whichever pane changed.
        if self.is_open() {
            self.show_active();
            self.fill_strip();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::window::front_surface::{Front, FrontSurface};

    fn settle(until: impl Fn() -> bool) {
        let main = glib::MainContext::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !until() && std::time::Instant::now() < deadline {
            main.iteration(false);
        }
    }

    /// The real adapter in a window: Compare is a cover the front surface
    /// sees, its keys step, promote and switch panes, the active pane is
    /// reported out, removals keep Compare going until fewer than two photos
    /// are left, and Escape hands back where the gallery was.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn compare_opens_steps_promotes_and_returns_to_the_gallery() {
        gtk::init().unwrap();
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO folders(id,path,name) VALUES (1,'/compare','compare');
                 INSERT INTO photos(id,path,folder_id,width,height) VALUES
                    (1,'/compare/a.jpg',1,6000,4000),(2,'/compare/b.jpg',1,6000,4000),
                    (3,'/compare/c.jpg',1,6000,4000),(4,'/compare/d.jpg',1,6000,4000);",
            )
            .unwrap();
        let photo = |id| PhotoObject::from_photo(&db::photo(&connection, id).unwrap().unwrap());
        let photos: Vec<PhotoObject> = (1..=4).map(photo).collect();

        let stack = gtk::Stack::new();
        let gallery = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stack.add_named(&gallery, Some("photos"));
        stack.set_visible_child_name("photos");
        let surface = gtk::Overlay::new();
        surface.set_child(Some(&stack));
        let lightbox = Rc::new(Lightbox::new());
        surface.add_overlay(&lightbox.root);
        let front = FrontSurface::new(
            &stack,
            &lightbox,
            Rc::new(Cell::new(false)),
            Rc::new(RefCell::new(None)),
        );
        let compare = CompareWidgets::new(&lightbox);
        let settings = rusqlite::Connection::open_in_memory().unwrap();
        settings.execute_batch(db::SCHEMA).unwrap();
        let strip = crate::window::viewer_photostrip::build_for_compare(
            &compare,
            &Rc::new(RefCell::new(settings)),
        );
        strip.root.set_visible(true);
        surface.add_overlay(compare.root());
        front.attach_compare(compare.root());
        let window = gtk::Window::new();
        window.set_default_size(1200, 700);
        window.set_child(Some(&surface));
        window.present();

        let marked: Rc<RefCell<Vec<(i64, MarkIntent)>>> = Rc::default();
        let shown: Rc<RefCell<Vec<i64>>> = Rc::default();
        let restored: Rc<RefCell<Vec<GalleryReturn>>> = Rc::default();
        compare.connect(CompareHooks {
            show_photo: Box::new({
                let shown = shown.clone();
                move |photo| shown.borrow_mut().push(photo.id())
            }),
            zoom_changed: Box::new(|_, _| {}),
            one_to_one_changed: Box::new(|_| {}),
            mark: Box::new({
                let marked = marked.clone();
                move |photo, intent| marked.borrow_mut().push((photo.id(), intent))
            }),
            restore: Box::new({
                let restored = restored.clone();
                move |gallery| restored.borrow_mut().push(gallery.clone())
            }),
        });
        let last_shown = || *shown.borrow().last().unwrap();
        let titles = || [0, 1].map(|index| compare.panes[index].title.text().to_string());

        assert_eq!(
            compare.open(&photos[..1], Some(1), 0.0),
            Err(OpenRefused::TooFewPhotos)
        );
        assert_eq!(
            front.current(),
            Front::Gallery,
            "a refused open shows nothing"
        );

        // Compare opens unpinned on the anchor (2) and the photo after it.
        compare.open(&photos, Some(2), 120.0).unwrap();
        assert_eq!(front.current(), Front::Compare);
        assert!(front.gallery_covered());
        assert_eq!(last_shown(), 2, "the left photo is active and in front");
        assert_eq!(titles(), ["b.jpg".to_string(), "c.jpg".to_string()]);
        assert_eq!(compare.position.text(), "2 and 3 of 4");
        let roles = || [0, 1].map(|index| compare.panes[index].role.text().to_string());
        let pins = || [0, 1].map(|index| compare.panes[index].pin.is_active());
        assert_eq!(pins(), [false, false], "nothing starts pinned");
        // Both panes report ready (here: offline photos, no file to decode),
        // which is when a pane takes the session's view.
        let loading = |pane| compare.session.borrow().is_loading(pane);
        settle(|| PANES.iter().all(|pane| !loading(*pane)));
        assert!(!loading(Pane::Reference) && !loading(Pane::Candidate));
        assert_eq!(
            compare
                .panes
                .iter()
                .map(|pane| pane.viewer.current_photo().map(|photo| photo.id()))
                .collect::<Vec<_>>(),
            vec![Some(2), Some(3)],
            "each pane holds its one photo",
        );

        // A star or the heart acts on the photo above it, which becomes the
        // active one; the row then shows the photo's own marks.
        compare.panes[1].marks.stars[3].emit_clicked();
        assert_eq!(last_shown(), 3);
        compare.panes[0].marks.favorite.emit_clicked();
        assert_eq!(last_shown(), 2);
        assert_eq!(
            *marked.borrow(),
            [
                (3, MarkIntent::ToggleRating(4)),
                (2, MarkIntent::ToggleFavorite)
            ]
        );
        let lit = |index: usize| {
            let marks = &compare.panes[index].marks;
            let stars = marks.stars.iter().filter(|star| star.has_css_class("marked"));
            (stars.count(), marks.favorite.has_css_class("marked"))
        };
        photos[1].set_rating(3);
        photos[1].set_favorite(true);
        compare.marks_changed();
        assert_eq!((lit(0), lit(1)), ((3, true), (0, false)));

        // A narrow window drops the stars from the bar, not its own width.
        let starred = || compare.panes[0].marks.root.is_visible();
        assert!(starred());
        window.set_default_size(640, 700);
        settle(|| !starred() && window.width() <= 640);
        assert!(!starred());
        assert!(window.width() <= 640, "{} px", window.width());
        window.set_default_size(1200, 700);
        settle(|| starred() && window.width() > 1000);
        assert!(starred());

        // The photostrip marks both photos; a click in it replaces the
        // active one, and one on a photo already shown makes it active.
        assert_eq!(strip.track().photo_count(), 4);
        assert_eq!(strip.track().shown(), (1, Some(2)));
        compare.show_photo_at(3);
        assert_eq!(titles(), ["d.jpg".to_string(), "c.jpg".to_string()]);
        assert_eq!(strip.track().shown(), (3, Some(2)));
        assert_eq!(last_shown(), 4);
        compare.show_photo_at(2);
        assert_eq!(titles(), ["d.jpg".to_string(), "c.jpg".to_string()]);
        assert_eq!(strip.track().shown(), (2, Some(3)));
        assert_eq!(last_shown(), 3);
        compare.set_active(Pane::Reference);
        compare.show_photo_at(1);
        assert_eq!(titles(), ["b.jpg".to_string(), "c.jpg".to_string()]);

        // Unpinned, Right and the wheel over either side move both photos
        // to the next pair; an odd end shows the last two.
        assert!(compare.run_key(KeyCommand::CompareCandidate(1)));
        assert_eq!(titles(), ["c.jpg".to_string(), "d.jpg".to_string()]);
        assert_eq!(compare.position.text(), "3 and 4 of 4");
        assert_eq!(
            compare.wheel_scrolled(1, -1.0, false, 1000),
            glib::Propagation::Stop
        );
        assert_eq!(titles(), ["a.jpg".to_string(), "b.jpg".to_string()]);
        // A second notch 8 ms later (one flick) is swallowed, so no pair
        // is passed unseen; a later notch steps again.
        assert_eq!(
            compare.wheel_scrolled(1, 1.0, false, 1008),
            glib::Propagation::Stop
        );
        assert_eq!(titles(), ["a.jpg".to_string(), "b.jpg".to_string()]);
        compare.wheel_scrolled(1, 1.0, false, 1200);
        assert_eq!(titles(), ["c.jpg".to_string(), "d.jpg".to_string()]);
        compare.wheel_scrolled(1, -1.0, false, 1400);
        assert_eq!(titles(), ["a.jpg".to_string(), "b.jpg".to_string()]);

        // Pin the left photo: only the right side steps now.
        compare.panes[0].pin.set_active(true);
        assert_eq!(pins(), [true, false]);
        assert_eq!(roles(), ["Reference".to_string(), "Candidate".to_string()]);
        assert_eq!(compare.position.text(), "1 of 3");
        assert!(compare.run_key(KeyCommand::CompareCandidate(1)));
        assert_eq!(titles(), ["a.jpg".to_string(), "c.jpg".to_string()]);
        assert!(compare.run_key(KeyCommand::CompareCandidate(1)));
        assert_eq!(titles()[1], "d.jpg");
        assert_eq!(compare.position.text(), "3 of 3");
        assert!(
            compare.run_key(KeyCommand::CompareCandidate(1)),
            "the end is still handled"
        );
        assert_eq!(titles()[1], "d.jpg", "navigation stops at the end");

        // The wheel over the right side made it active; back to the left.
        assert!(compare.panes[1].column.has_css_class("compare-pane-active"));
        compare.set_active(Pane::Reference);
        // Switching panes reports the candidate; promoting swaps the photos.
        assert!(compare.run_key(KeyCommand::CompareSwitchPane));
        assert_eq!(last_shown(), 4);
        assert!(compare.panes[1].column.has_css_class("compare-pane-active"));
        assert!(!compare.panes[0].column.has_css_class("compare-pane-active"));
        assert!(compare.run_key(KeyCommand::ComparePromote));
        assert_eq!(titles(), ["d.jpg".to_string(), "a.jpg".to_string()]);
        assert_eq!(
            last_shown(),
            1,
            "the active (candidate) pane now shows the old reference"
        );

        // A pinned side means synced zoom and pan.
        assert_eq!(compare.session.borrow().sync(), Some(true));

        // Pin the right side: its photo (1) becomes the reference where it
        // stands, nothing moves, and the left side is now the browsed one.
        compare.panes[1].pin.set_active(true);
        assert_eq!(
            titles(),
            ["d.jpg".to_string(), "a.jpg".to_string()],
            "no photo moved"
        );
        assert_eq!(roles(), ["Candidate".to_string(), "Reference".to_string()]);
        assert_eq!(pins(), [false, true]);
        assert_eq!(last_shown(), 1, "the active photo is still 1");
        // The wheel over the pinned side does nothing; over the other it
        // browses, one notch or about 60 px of touchpad travel per step.
        assert_eq!(
            compare.wheel_scrolled(1, 1.0, false, 2000),
            glib::Propagation::Proceed
        );
        assert_eq!(titles()[1], "a.jpg");
        assert_eq!(
            compare.wheel_scrolled(0, -1.0, false, 3000),
            glib::Propagation::Stop
        );
        assert_eq!(titles(), ["c.jpg".to_string(), "a.jpg".to_string()]);
        compare.wheel_scrolled(0, 30.0, true, 4000);
        assert_eq!(titles()[0], "c.jpg", "half a step is not a step");
        compare.wheel_scrolled(0, 30.0, true, 4200);
        assert_eq!(titles()[0], "d.jpg");
        // Unpinning browses in pairs again; pinning the left swaps back.
        compare.panes[1].pin.set_active(false);
        assert_eq!(pins(), [false, false]);
        assert_eq!(roles(), [String::new(), String::new()]);
        compare.panes[0].pin.set_active(true);
        assert_eq!(pins(), [true, false]);
        assert_eq!(titles(), ["d.jpg".to_string(), "a.jpg".to_string()]);
        assert_eq!(roles(), ["Reference".to_string(), "Candidate".to_string()]);

        // Zoom (1:1 on the active pane): pinned, the other pane follows.
        let zoom = |index: usize, on: bool| {
            compare.set_active(compare.pane_at(index));
            compare.set_one_to_one(on);
        };
        let one_to_one = || [0, 1].map(|index| compare.panes[index].viewer.is_one_to_one());
        zoom(1, true);
        assert_eq!(one_to_one(), [true, true], "pinned panes zoom together");
        zoom(1, false);
        assert_eq!(one_to_one(), [false, false], "both back to Fit");
        // Unpinned, each pane zooms alone.
        compare.panes[0].pin.set_active(false);
        zoom(1, true);
        assert_eq!(one_to_one(), [false, true], "unpinned panes zoom alone");
        zoom(1, false);
        // Unpinned with Sync on (L), both zoom together again.
        assert!(compare.run_key(KeyCommand::CompareToggleSync));
        assert!(compare.sync_button.is_active());
        zoom(1, true);
        assert_eq!(one_to_one(), [true, true], "Sync on: both zoom");
        zoom(1, false);
        // A zoom made in the pane itself (Ctrl+wheel, keys) syncs too, also
        // while its photo is still loading: the user's zoom wins.
        let left = compare.pane_at(0);
        compare.session.borrow_mut().load_started(left);
        assert!(
            compare.session.borrow().is_loading(left),
            "left still loading"
        );
        compare.panes[0].viewer.set_one_to_one(true);
        assert_eq!(one_to_one(), [true, true], "the pane's own zoom syncs");
        compare.panes[0].viewer.set_one_to_one(false);
        assert_eq!(one_to_one(), [false, false]);
        // The owner's gesture: Sync on, a double-click on a photo zooms it to
        // 100% and the other photo follows; the next one goes back to Fit.
        // Both photos stay side by side.
        let visible = || [0, 1].map(|index| compare.panes[index].column.is_visible());
        compare.double_clicked(0);
        assert!(compare.is_open(), "a double-click keeps Compare open");
        assert_eq!(visible(), [true, true], "both photos stay shown");
        assert_eq!(
            one_to_one(),
            [true, true],
            "Sync on: a double-click zooms both"
        );
        compare.double_clicked(0);
        assert_eq!(
            one_to_one(),
            [false, false],
            "the next one: both back to Fit"
        );
        assert!(compare.run_key(KeyCommand::CompareToggleSync));
        // Sync off: a double-click shows that photo alone, as before; the
        // next one brings side by side back.
        compare.double_clicked(1);
        assert_eq!(visible(), [false, true], "Sync off: that photo alone");
        assert_eq!(one_to_one(), [false, false], "Sync off: no zoom");
        compare.double_clicked(1);
        assert_eq!(visible(), [true, true]);
        // Pin the left side again.
        compare.set_active(compare.pane_at(0));
        compare.panes[0].pin.set_active(true);
        assert_eq!(pins(), [true, false]);
        assert!(
            compare.sync_button.is_sensitive(),
            "Sync stays usable while pinned (it decides the double-click)"
        );
        // Pinned (the Sync toggle is not on): a double-click shows that
        // photo alone, as before.
        compare.double_clicked(1);
        assert!(compare.is_open());
        assert_eq!(visible(), [false, true]);
        compare.double_clicked(1);
        assert_eq!(visible(), [true, true]);
        // Pinned with Sync on: a double-click zooms both.
        assert!(compare.run_key(KeyCommand::CompareToggleSync));
        compare.double_clicked(1);
        assert_eq!(one_to_one(), [true, true], "pinned, Sync on: both zoom");
        compare.double_clicked(1);
        assert_eq!(one_to_one(), [false, false]);
        assert!(compare.run_key(KeyCommand::CompareToggleSync));

        // A removed candidate gives way; the selection to return loses it.
        compare.photos_removed(&[2]);
        assert!(compare.is_open());
        assert_eq!(
            titles(),
            ["d.jpg".to_string(), "a.jpg".to_string()],
            "neither shown photo was removed"
        );
        // Every photo still browsed gets photo changes, shown or not (one
        // stepped to later must not show stale marks).
        let mut objects: Vec<i64> = compare
            .photo_objects()
            .iter()
            .map(PhotoObject::id)
            .collect();
        objects.sort();
        assert_eq!(objects, vec![1, 3, 4]);

        // Escape steps back a layer at a time: a zoom goes back to Fit (both
        // synced panes) and Compare stays; one photo alone goes back to the
        // pair; then Escape closes.
        assert!(compare.run_key(KeyCommand::CompareToggleSync));
        compare.double_clicked(0);
        assert_eq!(one_to_one(), [true, true]);
        assert!(compare.run_key(KeyCommand::CompareBack));
        assert!(compare.is_open(), "Escape at 1:1 stays in Compare");
        assert_eq!(one_to_one(), [false, false], "both back to Fit");
        assert!(compare.run_key(KeyCommand::CompareToggleSync));
        compare.double_clicked(1);
        assert_eq!(visible(), [false, true]);
        assert!(compare.run_key(KeyCommand::CompareBack));
        assert!(compare.is_open(), "Escape from one photo alone stays");
        assert_eq!(visible(), [true, true], "the pair comes back");

        // Escape: the cover goes and the gallery gets its place back, on the
        // current photo; a gallery Compare opens no viewer.
        let current = last_shown();
        assert!(compare.run_key(KeyCommand::CompareBack));
        assert_eq!(front.current(), Front::Gallery);
        assert!(!compare.is_open());
        assert_eq!(
            restored.borrow().as_slice(),
            &[GalleryReturn {
                selection: vec![1, 3, 4],
                anchor: Some(current),
                scroll: 120.0,
            }],
        );
        assert!(
            !compare.run_key(KeyCommand::CloseCompare),
            "nothing open, nothing handled"
        );

        // Removing down to one photo closes Compare by itself.
        compare.open(&photos[..2], None, 0.0).unwrap();
        compare.photos_removed(&[1]);
        assert!(!compare.is_open());
        assert_eq!(front.current(), Front::Gallery);
        assert_eq!(restored.borrow().len(), 2);

        // Opened from the viewer: the side scrolled last is the current
        // photo, and one Esc ends in the grid on it; no viewer reopens.
        compare.open_from_viewer(&photos, 1, 0.0).unwrap();
        compare.wheel_scrolled(1, 1.0, false, 9000);
        assert_eq!(titles(), ["c.jpg".to_string(), "d.jpg".to_string()]);
        assert_eq!(last_shown(), 4, "the scrolled side is active");
        assert!(compare.run_key(KeyCommand::CloseCompare));
        assert!(!compare.is_open());
        assert_eq!(front.current(), Front::Gallery);
        let back = restored.borrow().last().unwrap().clone();
        assert_eq!(back.anchor, Some(4));
        assert_eq!(back.selection, vec![4]);

        // Reopened on that photo (4, last on the right), Compare shows the
        // same pair on the same sides.
        compare.open_from_viewer(&photos, 4, 0.0).unwrap();
        assert_eq!(titles(), ["c.jpg".to_string(), "d.jpg".to_string()]);
        assert_eq!(last_shown(), 4, "the photo it opened on is current");
        assert!(compare.run_key(KeyCommand::CloseCompare));
        assert_eq!(restored.borrow().last().unwrap().anchor, Some(4));

        // A library switch forgets that pair, even while Compare is closed:
        // the same ids name other photos in the next library.
        compare.end();
        compare.open_from_viewer(&photos, 4, 0.0).unwrap();
        assert_ne!(titles(), ["c.jpg".to_string(), "d.jpg".to_string()]);
        assert!(compare.run_key(KeyCommand::CloseCompare));
        let restores = restored.borrow().len();

        // A library switch ends Compare without a return.
        compare.open(&photos, None, 0.0).unwrap();
        compare.end();
        assert!(!compare.is_open());
        assert_eq!(restored.borrow().len(), restores);
        window.close();
    }

    /// The Original button on real files: an edited JPEG differs left and
    /// right, and an unedited RAW shows the develop on both sides, not its
    /// camera JPEG. The photos keep their own recipes.
    #[test]
    #[ignore = "requires a GTK display and PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md)"]
    fn original_beside_edited_draws_the_look_and_develops_a_raw() {
        gtk::init().unwrap();
        let raw = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap())
            .join("Nikon_D850.NEF");
        let file = std::env::temp_dir().join(format!("pic-original-{}.png", std::process::id()));
        image::RgbImage::from_fn(600, 400, |x, _| image::Rgb([200, (x / 4) as u8, 40]))
            .save(&file)
            .unwrap();
        let photo = |id, path: &std::path::Path, recipe: &str| {
            PhotoObject::from_photo(&db::Photo {
                id,
                path: path.to_string_lossy().into_owned(),
                edit_recipe: recipe.to_string(),
                ..db::Photo::default()
            })
        };
        let grey = crate::edit::EditRecipe {
            black_white: true,
            ..Default::default()
        }
        .encode();
        let photos = [photo(1, &file, &grey), photo(2, &raw, "")];
        let compare = CompareWidgets::new(&Rc::new(Lightbox::new()));
        let window = gtk::Window::new();
        window.set_default_size(1200, 700);
        window.set_child(Some(compare.root()));
        window.present();
        compare.open(&photos, Some(1), 0.0).unwrap();
        let ready = || {
            let main = glib::MainContext::default();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while PANES
                .iter()
                .any(|&pane| compare.session.borrow().is_loading(pane))
            {
                assert!(std::time::Instant::now() < deadline, "the panes load");
                main.iteration(false);
            }
        };
        let pixels = |index: usize| {
            let shown = compare.session.borrow().photo(compare.pane_at(index));
            let viewer = &compare.panes[index].viewer;
            let texture = viewer.displayed_paintable(shown.unwrap()).unwrap();
            let texture = texture.downcast::<gtk::gdk::Texture>().unwrap();
            let stride = texture.width() as usize * 4;
            let mut pixels = vec![0; stride * texture.height() as usize];
            texture.download(&mut pixels, stride);
            pixels
        };
        ready();
        let (edited, camera_jpeg) = (pixels(0), pixels(1));

        compare.original_button.set_active(true);
        ready();
        assert_eq!(compare.panes[0].role.text(), "Original");
        assert_eq!(pixels(1), edited);
        assert_ne!(pixels(0), edited);

        compare.step(1);
        ready();
        let developed = pixels(0);
        assert!(developed == pixels(1), "an unedited RAW is its original");
        assert!(developed != camera_jpeg, "the develop, not the camera JPEG");

        compare.original_button.set_active(false);
        ready();
        assert!(pixels(0) == edited && pixels(1) == camera_jpeg);
        assert_eq!(photos[0].edit_recipe(), grey);
        assert_eq!(photos[1].edit_recipe(), "");
        window.close();
        let _ = std::fs::remove_file(file);
    }

    /// Real Ctrl+wheel steps away from the middle: the photo keeps its place
    /// under the pointer and the other side shows the same place, also once
    /// the sharper pictures have arrived. Only on a private display.
    #[test]
    #[ignore = "requires a private GTK display and xdotool (PIC_PRIVATE_DISPLAY=1)"]
    fn ctrl_wheel_keeps_both_sides_on_the_same_place() {
        assert_eq!(std::env::var("PIC_PRIVATE_DISPLAY").as_deref(), Ok("1"));
        gtk::init().unwrap();
        let file = std::env::temp_dir().join(format!("pic-wheel-{}.jpg", std::process::id()));
        image::RgbImage::from_fn(3000, 4000, |x, y| {
            image::Rgb([(x / 12) as u8, (y / 16) as u8, 40])
        })
        .save(&file)
        .unwrap();
        let photo = |id| {
            PhotoObject::from_photo(&db::Photo {
                id,
                path: file.to_string_lossy().into_owned(),
                width: Some(3000),
                height: Some(4000),
                edit_recipe: crate::edit::EditRecipe {
                    black_white: true,
                    ..Default::default()
                }
                .encode(),
                ..db::Photo::default()
            })
        };
        let compare = CompareWidgets::new(&Rc::new(Lightbox::new()));
        let window = gtk::Window::new();
        window.set_decorated(false);
        window.set_default_size(1200, 700);
        window.set_child(Some(compare.root()));
        window.present();
        let pump = |milliseconds: u64| {
            let until = std::time::Instant::now() + std::time::Duration::from_millis(milliseconds);
            while std::time::Instant::now() < until {
                while glib::MainContext::default().iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(3));
            }
        };
        compare.open(&[photo(1), photo(2)], Some(1), 0.0).unwrap();
        pump(1500);
        compare.original_button.set_active(true);
        pump(1500);
        let xdotool = |args: &[&str]| {
            assert!(std::process::Command::new("xdotool")
                .args(args)
                .status()
                .unwrap()
                .success());
        };
        for side in [1usize, 0] {
            let viewer = &compare.panes[side].viewer;
            let at = viewer
                .root
                .compute_point(&window, &gtk::graphene::Point::new(0.0, 0.0))
                .unwrap();
            let size = (viewer.root.width() as f64, viewer.root.height() as f64);
            // Right of the middle and near the top, over the photo.
            let pointer = (size.0 * 0.6, size.1 * 0.25);
            let (x, y) = (at.x() as f64 + pointer.0, at.y() as f64 + pointer.1);
            xdotool(&["mousemove", &x.to_string(), &y.to_string()]);
            pump(200);
            // The point of the photo (0..1) under the pointer.
            let place = |index: usize| {
                let viewer = &compare.panes[index].viewer;
                let fit = viewer.current_fit_scale();
                let zoom = if viewer.is_one_to_one() {
                    1.0
                } else {
                    viewer.current_manual_zoom_scale().max(fit)
                };
                let center = viewer.viewport_center();
                (
                    center.0 + (pointer.0 - size.0 / 2.0) / (3000.0 * zoom),
                    center.1 + (pointer.1 - size.1 / 2.0) / (4000.0 * zoom),
                )
            };
            let near = |a: (f64, f64), b: (f64, f64)| {
                (a.0 - b.0).abs() < 0.006 && (a.1 - b.1).abs() < 0.006
            };
            let mut failures = Vec::new();
            let mut check = |when: &str, wanted: (f64, f64)| {
                let (left, right) = (place(0), place(1));
                if !near(left, wanted) || !near(right, wanted) {
                    failures.push(format!("{when}: {wanted:?} left {left:?} right {right:?}"));
                }
            };
            let mut start = place(side);
            for step in 0..12 {
                xdotool(&["keydown", "ctrl", "click", "4", "keyup", "ctrl"]);
                pump(40);
                // Until the photo is wider than the pane it stays in the middle.
                if step == 7 {
                    start = place(side);
                }
                if step >= 7 {
                    check(&format!("side {side} step {step}"), start);
                }
            }
            pump(1500);
            check(&format!("side {side} sharp"), start);
            compare.set_one_to_one(true);
            pump(1500);
            check(&format!("side {side} at 1:1"), start);
            viewer.set_viewport_center((0.7, 0.6));
            pump(300);
            let panned = place(side);
            check(&format!("side {side} panned"), panned);
            for _ in 0..2 {
                xdotool(&["keydown", "ctrl", "click", "5", "keyup", "ctrl"]);
                pump(40);
            }
            check(&format!("side {side} out of 1:1"), panned);
            pump(1500);
            check(&format!("side {side} out of 1:1, sharp"), panned);
            assert!(failures.is_empty(), "{}", failures.join("\n"));
            compare.apply_view(Pane::Reference, PaneView::FIT);
            compare.apply_view(Pane::Candidate, PaneView::FIT);
            pump(500);
        }
        window.close();
        let _ = std::fs::remove_file(file);
    }
}
