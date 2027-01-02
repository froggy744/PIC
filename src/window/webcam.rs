//! Take photos with a webcam: the live picture in a window of its own, and
//! the photos in Pictures/Webcam and the library.
mod camera;

use super::{activity::OperationKind, captured_photo, PhotoActionContext};
use crate::db;
use adw::prelude::*;
use anyhow::{Context, Result};
use camera::{Finder, View, Webcam};
use gtk4::{self as gtk, gdk, glib};
use libadwaita as adw;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

const TITLE: &str = "Take Webcam Photo…";
const FOLDER: &str = "Webcam";
const MIRROR_SETTING_KEY: &str = "webcam-mirror";
const TIMERS: [(&str, u32); 3] = [("No timer", 0), ("3 seconds", 3), ("10 seconds", 10)];
/// A webcam that sends nothing for this long is not going to; one that stops
/// sending was taken away or hangs.
const START_LIMIT: Duration = Duration::from_secs(12);
const STOP_LIMIT: Duration = Duration::from_secs(4);

pub(super) fn install(context: PhotoActionContext, rebuild_watches: Rc<dyn Fn()>) {
    let button = gtk::Button::from_icon_name("camera-web-symbolic");
    button.set_tooltip_text(Some(TITLE));
    context.info.append_menu_action(&button, TITLE);
    let open: RefCell<Weak<Booth>> = RefCell::default();
    button.connect_clicked(move |_| {
        if let Some(booth) = open.borrow().upgrade() {
            booth.window.present();
            return;
        }
        if let Some(booth) = Booth::open(context.clone(), rebuild_watches.clone()) {
            open.replace(Rc::downgrade(&booth));
        }
    });
}

/// The open webcam window.
struct Booth {
    me: Weak<Self>,
    context: PhotoActionContext,
    rebuild_watches: Rc<dyn Fn()>,
    window: gtk::Window,
    pages: gtk::Stack,
    picture: gtk::Picture,
    message: adw::StatusPage,
    again: gtk::Button,
    choice: gtk::DropDown,
    timer: gtk::DropDown,
    mirror: gtk::ToggleButton,
    take: gtk::Button,
    count: gtk::Label,
    flash: gtk::Box,
    toasts: adw::ToastOverlay,
    finder: RefCell<Option<Finder>>,
    webcams: RefCell<Vec<Webcam>>,
    shown: RefCell<Option<Webcam>>,
    view: RefCell<Option<View>>,
    /// Counts the views that were opened: what an older one reports is late.
    turn: Cell<u32>,
    last_frame: Cell<Instant>,
    countdown: RefCell<Option<glib::SourceId>>,
    filling: Cell<bool>,
    saving: Cell<bool>,
    said: RefCell<Option<adw::Toast>>,
}

impl Booth {
    fn open(context: PhotoActionContext, rebuild_watches: Rc<dyn Fn()>) -> Option<Rc<Self>> {
        let parent = context.window.upgrade()?;
        let mirrored = db::setting(&context.connection.borrow(), MIRROR_SETTING_KEY)
            .ok()
            .flatten()
            .as_deref()
            != Some("false");

        let picture = gtk::Picture::new();
        picture.set_hexpand(true);
        picture.set_vexpand(true);
        picture.add_css_class("webcam-picture");
        picture.set_alternative_text(Some("What the webcam sees"));
        let count = gtk::Label::new(None);
        count.add_css_class("webcam-count");
        count.set_halign(gtk::Align::Center);
        count.set_valign(gtk::Align::Center);
        count.set_visible(false);
        let flash = gtk::Box::new(gtk::Orientation::Vertical, 0);
        flash.add_css_class("webcam-flash");
        flash.set_opacity(0.0);
        flash.set_can_target(false);
        let live = gtk::Overlay::new();
        live.set_child(Some(&picture));
        live.add_overlay(&count);
        live.add_overlay(&flash);

        let again = gtk::Button::with_label("Try Again");
        again.add_css_class("pill");
        again.set_halign(gtk::Align::Center);
        let message = adw::StatusPage::new();
        message.set_icon_name(Some("camera-web-symbolic"));
        message.set_child(Some(&again));
        let pages = gtk::Stack::new();
        pages.add_named(&message, Some("message"));
        pages.add_named(&live, Some("live"));

        let choice = gtk::DropDown::from_strings(&[]);
        choice.set_tooltip_text(Some("Webcam"));
        choice.set_visible(false);
        let timer = gtk::DropDown::from_strings(&TIMERS.map(|(label, _)| label));
        timer.set_tooltip_text(Some("Timer"));
        let take = gtk::Button::with_label("Take Photo");
        take.add_css_class("suggested-action");
        take.add_css_class("pill");
        take.set_sensitive(false);
        let mirror = gtk::ToggleButton::with_label("Mirror");
        mirror.set_active(mirrored);
        mirror.set_tooltip_text(Some(
            "Show the picture as in a mirror. Photos are saved as others see you",
        ));
        let left = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        left.append(&timer);
        left.append(&choice);
        let bar = gtk::CenterBox::new();
        bar.set_start_widget(Some(&left));
        bar.set_center_widget(Some(&take));
        bar.set_end_widget(Some(&mirror));
        left.set_valign(gtk::Align::Center);
        mirror.set_valign(gtk::Align::Center);

        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        root.set_margin_top(12);
        root.set_margin_bottom(12);
        root.set_margin_start(12);
        root.set_margin_end(12);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&pages));
        root.append(&toasts);
        root.append(&bar);
        let window = gtk::Window::builder()
            .title("Webcam")
            .transient_for(&parent)
            .default_width(860)
            .default_height(620)
            .child(&root)
            .default_widget(&take)
            .build();

        let booth = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            context,
            rebuild_watches,
            window,
            pages,
            picture,
            message,
            again,
            choice,
            timer,
            mirror,
            take,
            count,
            flash,
            toasts,
            finder: RefCell::default(),
            webcams: RefCell::default(),
            shown: RefCell::default(),
            view: RefCell::default(),
            turn: Cell::default(),
            last_frame: Cell::new(Instant::now()),
            countdown: RefCell::default(),
            filling: Cell::default(),
            saving: Cell::default(),
            said: RefCell::default(),
        });
        booth.connect();
        booth.say("Looking for a webcam…", "", false);
        booth.window.present();
        booth.take.grab_focus();
        booth.look();
        Some(booth)
    }

    fn connect(self: &Rc<Self>) {
        let on = |action: fn(&Rc<Self>)| {
            let me = self.me.clone();
            move || {
                if let Some(me) = me.upgrade() {
                    action(&me);
                }
            }
        };
        let take = on(Self::take);
        self.take.connect_clicked(move |_| take());
        let again = on(Self::look);
        self.again.connect_clicked(move |_| again());
        let chosen = on(|me| {
            let webcam = me
                .webcams
                .borrow()
                .get(me.choice.selected() as usize)
                .cloned();
            if let Some(webcam) = webcam.filter(|_| !me.filling.get()) {
                me.show(webcam);
            }
        });
        self.choice.connect_selected_notify(move |_| chosen());
        let mirrored = on(|me| {
            let on = me.mirror.is_active();
            if let Some(view) = me.view.borrow().as_ref() {
                view.mirror(on);
            }
            let value = if on { "true" } else { "false" };
            let _ = db::set_setting(&me.context.connection.borrow(), MIRROR_SETTING_KEY, value);
        });
        self.mirror.connect_toggled(move |_| mirrored());

        let keys = gtk::ShortcutController::new();
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("Escape"),
            Some(gtk::NamedAction::new("window.close")),
        ));
        self.window.add_controller(keys);
        // The window keeps all of this until it is closed.
        let kept = RefCell::new(Some(self.clone()));
        self.window.connect_close_request(move |_| {
            if let Some(me) = kept.take() {
                me.end_view();
                me.finder.take();
            }
            glib::Propagation::Proceed
        });
    }

    /// Show `title` in place of the picture.
    fn say(&self, title: &str, text: &str, again: bool) {
        self.message.set_title(title);
        let text = glib::markup_escape_text(text);
        self.message
            .set_description(Some(text.as_str()).filter(|text| !text.is_empty()));
        self.again.set_visible(again);
        self.pages.set_visible_child_name("message");
        self.take.set_sensitive(false);
    }

    fn end_view(&self) {
        self.turn.set(self.turn.get() + 1);
        self.stop_countdown();
        self.view.take();
        self.shown.take();
        self.picture.set_paintable(gdk::Paintable::NONE);
    }

    /// Look for webcams, from the start.
    fn look(self: &Rc<Self>) {
        self.end_view();
        self.finder.take();
        self.say("Looking for a webcam…", "", false);
        let (me, turn) = (self.me.clone(), self.turn.get());
        glib::spawn_future_local(async move {
            let changed = {
                let me = me.clone();
                move || {
                    if let Some(me) = me.upgrade() {
                        me.fill();
                    }
                }
            };
            let finder = Finder::start(changed).await;
            let Some(me) = me.upgrade().filter(|me| me.turn.get() == turn) else {
                return;
            };
            match finder {
                Ok(finder) => {
                    me.finder.replace(Some(finder));
                    me.fill();
                }
                Err(error) => me.say("The webcam cannot be used", &format!("{error:#}"), true),
            }
        });
    }

    /// The webcams as they are connected now. The shown one stays.
    fn fill(self: &Rc<Self>) {
        let Some(webcams) = self.finder.borrow().as_ref().map(Finder::webcams) else {
            return;
        };
        let names: Vec<&str> = webcams.iter().map(|webcam| webcam.name.as_str()).collect();
        let shown = self.shown.borrow().clone();
        let place = shown.and_then(|shown| webcams.iter().position(|webcam| *webcam == shown));
        self.filling.set(true);
        self.choice.set_model(Some(&gtk::StringList::new(&names)));
        self.choice.set_selected(place.unwrap_or(0) as u32);
        self.filling.set(false);
        self.choice.set_visible(webcams.len() > 1);
        let first = webcams.first().cloned();
        self.webcams.replace(webcams);
        match first {
            Some(_) if place.is_some() => {}
            Some(first) => self.show(first),
            None => {
                self.end_view();
                self.say(
                    "No webcam found",
                    "Connect one, and its picture appears here.",
                    true,
                );
            }
        }
    }

    fn show(self: &Rc<Self>, webcam: Webcam) {
        self.end_view();
        self.say("Starting the webcam…", "", false);
        let turn = self.turn.get();
        let failed = {
            let me = self.me.clone();
            move |text: String| {
                if let Some(me) = me.upgrade().filter(|me| me.turn.get() == turn) {
                    if me.picture.paintable().is_some() {
                        me.end_view();
                        me.say("The webcam stopped", "Is it still connected?", true);
                    } else {
                        me.end_view();
                        me.say("The webcam cannot be used", &text, true);
                    }
                }
            }
        };
        let view = match self.finder.borrow().as_ref() {
            Some(finder) => View::open(finder, &webcam, self.mirror.is_active(), failed.clone()),
            None => return,
        };
        let view = match view {
            Ok(view) => view,
            Err(error) => return failed(format!("{error:#}")),
        };
        let me = self.me.clone();
        self.last_frame.set(Instant::now());
        view.frames.connect_invalidate_contents(move |frames| {
            let Some(me) = me.upgrade().filter(|me| me.turn.get() == turn) else {
                return;
            };
            me.last_frame.set(Instant::now());
            if me.picture.paintable().is_none() && frames.intrinsic_width() > 0 {
                me.picture.set_paintable(Some(frames));
                me.pages.set_visible_child_name("live");
                me.take.set_sensitive(!me.saving.get());
                me.take.grab_focus();
            }
        });
        self.view.replace(Some(view));
        self.shown.replace(Some(webcam));
        let me = self.me.clone();
        glib::timeout_add_seconds_local(1, move || {
            let Some(me) = me.upgrade().filter(|me| me.turn.get() == turn) else {
                return glib::ControlFlow::Break;
            };
            let started = me.picture.paintable().is_some();
            let limit = if started { STOP_LIMIT } else { START_LIMIT };
            if me.last_frame.get().elapsed() < limit {
                return glib::ControlFlow::Continue;
            }
            failed("It sends no picture.".into());
            glib::ControlFlow::Break
        });
    }

    fn stop_countdown(&self) -> bool {
        self.count.set_visible(false);
        self.take.set_label("Take Photo");
        self.countdown.take().map(glib::SourceId::remove).is_some()
    }

    /// Take a photo, now or after the timer. Once more: not after all.
    fn take(self: &Rc<Self>) {
        if self.stop_countdown() {
            return;
        }
        let seconds = TIMERS
            .get(self.timer.selected() as usize)
            .map_or(0, |(_, seconds)| *seconds);
        if seconds == 0 {
            self.shoot();
            return;
        }
        self.count.set_label(&seconds.to_string());
        self.count.set_visible(true);
        self.take.set_label("Cancel");
        let (me, left) = (self.me.clone(), Cell::new(seconds));
        let tick = glib::timeout_add_seconds_local(1, move || {
            let Some(me) = me.upgrade() else {
                return glib::ControlFlow::Break;
            };
            left.set(left.get() - 1);
            if left.get() > 0 {
                me.count.set_label(&left.get().to_string());
                return glib::ControlFlow::Continue;
            }
            // This source ends by itself.
            me.countdown.take();
            me.stop_countdown();
            me.shoot();
            glib::ControlFlow::Break
        });
        self.countdown.replace(Some(tick));
    }

    fn shoot(self: &Rc<Self>) {
        let Some(sample) = self.view.borrow().as_ref().and_then(View::now) else {
            return;
        };
        let Ok(database) = db::connection_path(&self.context.connection.borrow()) else {
            return;
        };
        adw::TimedAnimation::builder()
            .widget(&self.flash)
            .value_from(0.9)
            .value_to(0.0)
            .duration(350)
            .target(&adw::PropertyAnimationTarget::new(&self.flash, "opacity"))
            .build()
            .play();
        self.saving.set(true);
        self.take.set_sensitive(false);
        let (me, context) = (self.me.clone(), self.context.clone());
        let rebuild_watches = self.rebuild_watches.clone();
        glib::spawn_future_local(async move {
            let saved = gio::spawn_blocking(move || {
                save(&camera::picture(&sample)?, &captured_photo::folder(FOLDER)?)
            })
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("The photo was not saved")));
            if let Some(me) = me.upgrade() {
                me.saving.set(false);
                me.take.set_sensitive(me.picture.paintable().is_some());
                me.take.grab_focus();
                if saved.is_ok() {
                    let toast = adw::Toast::new("Saved in Pictures, folder Webcam");
                    toast.set_timeout(2);
                    if let Some(older) = me.said.replace(Some(toast.clone())) {
                        older.dismiss();
                    }
                    me.toasts.add_toast(toast);
                }
            }
            // A scan under way comes first; the next photo does not wait.
            let added = match saved {
                Ok(path) => {
                    captured_photo::add_to_library(&context, &rebuild_watches, database, path).await
                }
                Err(error) => Err(error),
            };
            if let Err(error) = added {
                let activity = context.operation_progress.activity();
                activity
                    .begin(OperationKind::Other("webcam".into()), "Webcam", None)
                    .finish(&format!("Webcam photo failed: {error:#}"));
                if let Some(me) = me.upgrade() {
                    me.toasts
                        .add_toast(adw::Toast::new("The photo was not added"));
                }
            }
        });
    }
}

fn save(picture: &image::RgbImage, directory: &std::path::Path) -> Result<PathBuf> {
    let name = format!("Webcam {}", captured_photo::timestamp());
    captured_photo::publish(directory, &name, "jpg", |file| {
        image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(file), 95)
            .encode_image(picture)
            .context("The photo could not be written")
    })
}

#[cfg(test)]
mod tests;
