//! Clip player: plays the viewer's clip in the viewer's own picture, so its
//! place, its zoom and the gestures on it stay those of a photo. The still
//! picture shows until the first frame is there.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gst::prelude::*;
use gstreamer as gst;
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

use super::{clock_text, length_text, reader, stream};
use crate::photo_object::PhotoObject;
use crate::toolbar_action::icons;

/// On everything of the player the user can click.
pub const CONTROLS_CLASS: &str = "clip-controls";
/// While a clip plays, the controls hide this long after the last movement.
const CONTROLS_STAY: Duration = Duration::from_millis(2500);
/// The volume slider slides in again this long after its last use.
const VOLUME_STAY: Duration = Duration::from_millis(600);
/// One notch of the wheel.
const VOLUME_STEP: f64 = 0.05;
/// A clip with no picture by then is not going to start.
const START_LIMIT: Duration = Duration::from_secs(20);

/// A clip made as large as the window, also a small one. Without this it has
/// its own size, or less in a smaller window, like a photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// The whole clip, up to the edges of the window.
    Fit,
    /// Over the whole window; the edges that stick out are cut off.
    Fill,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sound {
    on: bool,
    /// 0 to 1 on the slider. `None`: as loud as the desktop has PIC.
    volume: Option<f64>,
}

impl Sound {
    /// Where the slider stands.
    fn shown(self) -> f64 {
        if self.on {
            self.volume.unwrap_or(1.0)
        } else {
            0.0
        }
    }

    /// The speaker button. Switched on, it is heard.
    fn toggled(self) -> Self {
        Self {
            on: !self.on,
            volume: self
                .volume
                .map(|volume| if volume < 0.05 { 0.5 } else { volume }),
        }
    }

    /// The slider or the wheel. At the bottom the sound is off.
    fn at(self, volume: f64) -> Self {
        if volume < 0.005 {
            return Self { on: false, ..self };
        }
        Self {
            on: true,
            volume: Some(volume.min(1.0)),
        }
    }

    /// Half way on the slider sounds half as loud.
    fn give(self, player: &gst::Element) {
        player.set_property("mute", !self.on);
        if let Some(volume) = self.volume {
            player.set_property("volume", volume.powi(3));
        }
    }
}

thread_local! {
    /// The sound stays so from clip to clip, until PIC is closed.
    static SOUND: Cell<Sound> = const { Cell::new(Sound { on: true, volume: None }) };
    /// So do playing a clip again and again, and its size.
    static LOOPS: Cell<bool> = const { Cell::new(false) };
    static FRAME: Cell<Option<Frame>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// No clip, or one that was not started.
    Still,
    /// Started; no picture of it yet.
    Opening,
    Playing,
    Paused,
    Ended,
    Failed,
}

/// A clip that was started.
struct Running {
    player: gst::Element,
    sink: gst::Element,
    frames: gdk::Paintable,
    _messages: gst::bus::BusWatchGuard,
}

impl Running {
    fn pause(&self) {
        // Before the change of state, which starts the counts again.
        if std::env::var_os("PICASA_TRACE").is_some() {
            let counts = self.sink.property::<gst::Structure>("stats");
            let count = |name| counts.get::<u64>(name).unwrap_or(0);
            eprintln!(
                "PIC_VIDEO pause shown={} dropped={}",
                count("rendered"),
                count("dropped")
            );
        }
        let _ = self.player.set_state(gst::State::Paused);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        stream::end(self.player.clone());
    }
}

pub struct ClipPlayer {
    picture: gtk::Picture,
    controls: gtk::Revealer,
    previous: gtk::Button,
    play: gtk::Button,
    next: gtk::Button,
    position: gtk::Label,
    timeline: gtk::Scale,
    length: gtk::Label,
    loops: gtk::ToggleButton,
    fit: gtk::ToggleButton,
    fill: gtk::ToggleButton,
    sound: gtk::Button,
    /// Over the speaker button and the slider that comes out beside it.
    sound_pointer: gtk::EventControllerMotion,
    volume: gtk::Scale,
    volume_room: gtk::Revealer,
    volume_used: Cell<Instant>,
    start: gtk::Button,
    message: gtk::Label,
    clip: RefCell<Option<PhotoObject>>,
    phase: Cell<Phase>,
    running: RefCell<Option<Running>>,
    /// The clip left behind: its last frame stays until the next photo is up.
    leaving: RefCell<Option<Running>>,
    /// Counts starts and stops, so a late answer of an old one is dropped.
    turn: Cell<u64>,
    /// A jump under way, and where the user wants to be after it.
    jumping: Cell<bool>,
    jump_to: Cell<Option<gst::ClockTime>>,
    moved: Cell<Instant>,
    awake: Cell<Option<u32>>,
    /// Sets the viewer's zoom.
    frame: RefCell<Option<Box<dyn Fn(Option<Frame>)>>>,
    /// Whether the viewer has a clip before (-1) or after (1) this one, and
    /// the way there.
    beside: RefCell<Option<Box<dyn Fn(i32) -> bool>>>,
    step: RefCell<Option<Box<dyn Fn(i32)>>>,
    me: Weak<Self>,
}

impl ClipPlayer {
    /// For the viewer whose overlay is `root` and whose photo is `picture`.
    pub fn new(root: &gtk::Overlay, picture: &gtk::Picture) -> Rc<Self> {
        let button = |icon: &str, tip: &str| {
            let button = gtk::Button::from_icon_name(icon);
            button.add_css_class("flat");
            button.add_css_class("circular");
            button.set_tooltip_text(Some(tip));
            // The arrow keys stay the viewer's.
            button.set_focus_on_click(false);
            button
        };
        let choice = |icon: &str, tip: &str| {
            let choice = gtk::ToggleButton::new();
            choice.set_icon_name(icon);
            choice.add_css_class("flat");
            choice.add_css_class("circular");
            choice.set_tooltip_text(Some(tip));
            choice.set_focus_on_click(false);
            choice
        };
        let time = || {
            let label = gtk::Label::new(None);
            label.add_css_class("numeric");
            label
        };
        let previous = button(icons::PREVIOUS, "Previous video");
        let play = button(icons::PLAY, "Play (Space)");
        let next = button(icons::NEXT, "Next video");
        let (position, length) = (time(), time());
        let timeline = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.1);
        timeline.set_hexpand(true);
        timeline.set_focus_on_click(false);
        timeline.update_property(&[gtk::accessible::Property::Label("Position in the video")]);
        let loops = choice(icons::LOOP, "Loop: play again and again");
        let fit = choice(
            icons::VIDEO_FIT,
            "Fit: the whole video, as large as possible",
        );
        let fill = choice(icons::VIDEO_FILL, "Fill: the whole window, no bars");
        let sound = button(icons::SOUND, "Sound off");
        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, VOLUME_STEP);
        volume.add_css_class("clip-volume");
        volume.set_focus_on_click(false);
        volume.update_property(&[gtk::accessible::Property::Label("Volume")]);
        let volume_room = gtk::Revealer::new();
        volume_room.set_transition_type(gtk::RevealerTransitionType::SlideLeft);
        volume_room.set_child(Some(&volume));
        // To the left, so that the button stays under the pointer.
        let sound_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        sound_box.append(&volume_room);
        sound_box.append(&sound);
        let sound_pointer = gtk::EventControllerMotion::new();
        sound_box.add_controller(sound_pointer.clone());

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        bar.add_css_class(CONTROLS_CLASS);
        bar.add_css_class("clip-bar");
        let transport = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        transport.append(&previous);
        transport.append(&play);
        transport.append(&next);
        bar.append(&transport);
        bar.append(&position);
        bar.append(&timeline);
        bar.append(&length);
        bar.append(&loops);
        bar.append(&fit);
        bar.append(&fill);
        bar.append(&sound_box);
        let controls = gtk::Revealer::new();
        controls.set_transition_type(gtk::RevealerTransitionType::Crossfade);
        controls.set_child(Some(&bar));
        controls.set_valign(gtk::Align::End);
        controls.set_halign(gtk::Align::Center);
        controls.set_visible(false);
        root.add_overlay(&controls);

        let start = button(icons::PLAY, "Play (Space)");
        start.remove_css_class("flat");
        start.add_css_class(CONTROLS_CLASS);
        start.add_css_class("clip-start");
        start.set_halign(gtk::Align::Center);
        start.set_valign(gtk::Align::Center);
        start.set_visible(false);
        root.add_overlay(&start);

        let message = gtk::Label::new(None);
        message.add_css_class("clip-message");
        message.set_wrap(true);
        message.set_max_width_chars(48);
        message.set_justify(gtk::Justification::Center);
        message.set_halign(gtk::Align::Center);
        message.set_valign(gtk::Align::Center);
        message.set_can_target(false);
        message.set_visible(false);
        root.add_overlay(&message);

        // Light or dark, by the theme or by the desktop.
        let parts: [gtk::Widget; 3] = [
            bar.clone().upcast(),
            start.clone().upcast(),
            message.clone().upcast(),
        ];
        let follow_mode = move |manager: &adw::StyleManager| {
            for part in &parts {
                if manager.is_dark() {
                    part.remove_css_class("clip-light");
                } else {
                    part.add_css_class("clip-light");
                }
            }
        };
        let manager = adw::StyleManager::default();
        follow_mode(&manager);
        manager.connect_dark_notify(follow_mode);

        let this = Rc::new_cyclic(|me| Self {
            picture: picture.clone(),
            controls,
            previous,
            play,
            next,
            position,
            timeline,
            length,
            loops,
            fit,
            fill,
            sound,
            sound_pointer,
            volume,
            volume_room,
            volume_used: Cell::new(Instant::now()),
            start,
            message,
            clip: RefCell::default(),
            phase: Cell::new(Phase::Still),
            running: RefCell::default(),
            leaving: RefCell::default(),
            turn: Cell::default(),
            jumping: Cell::default(),
            jump_to: Cell::default(),
            moved: Cell::new(Instant::now()),
            awake: Cell::default(),
            frame: RefCell::default(),
            beside: RefCell::default(),
            step: RefCell::default(),
            me: me.clone(),
        });
        this.connect(root);
        this
    }

    fn connect(self: &Rc<Self>, root: &gtk::Overlay) {
        for button in [&self.play, &self.start] {
            let me = self.me.clone();
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.toggle();
                }
            });
        }
        for (button, direction) in [(&self.previous, -1), (&self.next, 1)] {
            let me = self.me.clone();
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    if let Some(step) = me.step.borrow().as_ref() {
                        step(direction);
                    }
                }
            });
        }
        let me = self.me.clone();
        self.sound.connect_clicked(move |_| {
            SOUND.set(SOUND.get().toggled());
            if let Some(me) = me.upgrade() {
                me.apply_sound();
            }
        });
        let me = self.me.clone();
        self.volume.connect_change_value(move |_, _, volume| {
            if let Some(me) = me.upgrade() {
                me.set_volume(volume);
            }
            glib::Propagation::Stop
        });
        let me = self.me.clone();
        self.sound_pointer.connect_enter(move |_, _, _| {
            if let Some(me) = me.upgrade() {
                me.volume_used.set(Instant::now());
                me.volume_room.set_reveal_child(true);
            }
        });
        self.loops
            .connect_clicked(|loops| LOOPS.set(loops.is_active()));
        for (button, frame) in [(&self.fit, Frame::Fit), (&self.fill, Frame::Fill)] {
            let me = self.me.clone();
            button.connect_clicked(move |button| {
                // Once more: back to its own size.
                let frame = button.is_active().then_some(frame);
                FRAME.set(frame);
                if let Some(me) = me.upgrade() {
                    me.ask_frame(frame);
                }
            });
        }
        let me = self.me.clone();
        // Only the user's own moves, not the ones that follow the clip.
        self.timeline.connect_change_value(move |_, _, seconds| {
            if let Some(me) = me.upgrade() {
                me.jump(seconds);
            }
            glib::Propagation::Proceed
        });

        let motion = gtk::EventControllerMotion::new();
        motion.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = self.me.clone();
        let last = Cell::new((0.0, 0.0));
        motion.connect_motion(move |_, x, y| {
            // GTK repeats the place of a still pointer when widgets change.
            if last.replace((x, y)) != (x, y) {
                if let Some(me) = me.upgrade() {
                    me.moved.set(Instant::now());
                    me.controls.set_reveal_child(true);
                }
            }
        });
        root.add_controller(motion);

        // The viewer may put a new decode of the still over a clip that plays
        // (the window was resized, or zoomed in).
        let me = self.me.clone();
        self.picture.connect_paintable_notify(move |picture| {
            let Some(me) = me.upgrade() else { return };
            let shown = picture.paintable();
            let playing = me.frames().filter(|_| me.shows_frames());
            if let Some(frames) = playing {
                if shown.as_ref() != Some(&frames) {
                    picture.set_paintable(Some(&frames));
                }
            } else if me
                .leaving
                .borrow()
                .as_ref()
                .is_some_and(|old| shown.as_ref() != Some(&old.frames))
            {
                // Not inside the borrow: dropping it ends the old player.
                let old = me.leaving.take();
                drop(old);
            }
        });
    }

    /// `frame` shows the clip in the viewer at the chosen size.
    pub fn connect_frame(&self, frame: impl Fn(Option<Frame>) + 'static) {
        self.frame.replace(Some(Box::new(frame)));
    }

    /// `beside` tells whether there is a clip before (-1) or after (1) this
    /// one; `step` shows and plays it.
    pub fn connect_step(
        &self,
        beside: impl Fn(i32) -> bool + 'static,
        step: impl Fn(i32) + 'static,
    ) {
        self.beside.replace(Some(Box::new(beside)));
        self.step.replace(Some(Box::new(step)));
    }

    fn ask_frame(&self, frame: Option<Frame>) {
        if let Some(ask) = self.frame.borrow().as_ref() {
            ask(frame);
        }
    }

    /// The viewer's zoom changed.
    pub fn show_frame(&self, frame: Option<Frame>) {
        self.fit.set_active(frame == Some(Frame::Fit));
        self.fill.set_active(frame == Some(Frame::Fill));
    }

    /// The viewer turns to another photo. A clip waits for Play.
    pub fn show(&self, photo: Option<PhotoObject>) {
        self.stop();
        let clip = photo.filter(|photo| photo.is_clip() && photo.original_readable());
        let ms = clip.as_ref().and_then(PhotoObject::clip_ms).unwrap_or(0);
        self.clip.replace(clip);
        self.set_length(ms as f64 / 1000.0);
        self.set_position(0.0);
        self.set_phase(Phase::Still);
    }

    /// Stop for good: the viewer closes or shows something else. The last
    /// frame stays until the viewer has another picture.
    pub fn stop(&self) {
        self.turn.set(self.turn.get() + 1);
        self.jump_to.set(None);
        self.jumping.set(false);
        let Some(running) = self.running.take() else {
            return;
        };
        running.pause();
        self.keep_awake(false);
        if self.picture.paintable().as_ref() == Some(&running.frames) {
            let older = self.leaving.replace(Some(running));
            drop(older);
        }
        self.set_phase(Phase::Still);
    }

    /// The viewer is hidden: nothing of the clip is needed any more.
    pub fn close(&self) {
        self.stop();
        self.clip.take();
        self.set_phase(Phase::Still);
        if self.leaving.borrow().is_some() {
            self.picture.set_paintable(gdk::Paintable::NONE);
        }
        let old = self.leaving.take();
        drop(old);
    }

    /// Play, pause, or play again from the start.
    pub fn toggle(&self) {
        self.moved.set(Instant::now());
        match self.phase.get() {
            Phase::Still | Phase::Failed => self.begin(),
            Phase::Opening => {}
            Phase::Playing => self.set_playing(false),
            Phase::Paused => self.set_playing(true),
            Phase::Ended => {
                self.jump(0.0);
                self.set_playing(true);
            }
        }
    }

    fn set_playing(&self, play: bool) {
        let running = self.running.borrow();
        let Some(running) = running.as_ref() else {
            return;
        };
        if play {
            let _ = running.player.set_state(gst::State::Playing);
        } else {
            running.pause();
        }
        self.set_phase(if play { Phase::Playing } else { Phase::Paused });
    }

    fn begin(&self) {
        let Some(clip) = self.clip.borrow().clone() else {
            return;
        };
        self.stop();
        let turn = self.turn.get();
        self.set_phase(Phase::Opening);
        let me = self.me.clone();
        glib::timeout_add_local_once(START_LIMIT, move || {
            let waiting = |me: &Rc<Self>| me.turn.get() == turn && me.phase.get() == Phase::Opening;
            if let Some(me) = me.upgrade().filter(waiting) {
                me.fail("This video does not start.");
            }
        });
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            // Opening one on a share can take a while.
            let path = clip.path();
            let input = gio::spawn_blocking(move || reader::open(&path)).await;
            let Some(me) = me.upgrade().filter(|me| me.turn.get() == turn) else {
                return;
            };
            let input = input.unwrap_or_else(|_| Err(anyhow::anyhow!("the video did not open")));
            if let Err(error) = input.and_then(|input| me.run(input)) {
                me.fail(&format!("{error:#}"));
            }
        });
    }

    fn run(&self, input: reader::Input) -> anyhow::Result<()> {
        use anyhow::Context;
        stream::start()?;
        let sink = gst::ElementFactory::make("gtk4paintablesink").build()?;
        let frames = sink.property::<gdk::Paintable>("paintable");
        let gl = frames
            .property::<Option<gdk::GLContext>>("gl-context")
            .is_some();
        let video = (gl.then(|| {
            gst::ElementFactory::make("glsinkbin")
                .property("sink", &sink)
                .build()
                .ok()
        }))
        .flatten()
        .unwrap_or_else(|| sink.clone());
        let player = stream::player(&video, true)?;
        SOUND.get().give(&player);
        stream::load(&player, input)?;

        let me = self.me.clone();
        frames.connect_invalidate_contents(move |frames| {
            if let Some(me) = me.upgrade() {
                me.frame_arrived(frames);
            }
        });
        let me = self.me.clone();
        let messages = player
            .bus()
            .context("player without messages")?
            .add_watch_local(move |_, message| {
                let Some(me) = me.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                me.hear(message);
                glib::ControlFlow::Continue
            })?;
        let _ = player.set_state(gst::State::Playing);
        self.running.replace(Some(Running {
            player,
            sink,
            frames,
            _messages: messages,
        }));
        Ok(())
    }

    fn frames(&self) -> Option<gdk::Paintable> {
        Some(self.running.borrow().as_ref()?.frames.clone())
    }

    fn shows_frames(&self) -> bool {
        matches!(
            self.phase.get(),
            Phase::Playing | Phase::Paused | Phase::Ended
        )
    }

    fn frame_arrived(&self, frames: &gdk::Paintable) {
        if self.phase.get() != Phase::Opening
            || frames.intrinsic_width() <= 0
            || self.frames().as_ref() != Some(frames)
        {
            return;
        }
        self.set_phase(Phase::Playing);
        self.picture.set_paintable(Some(frames));
        if let Some(frame) = FRAME.get() {
            self.ask_frame(Some(frame));
        }
        self.moved.set(Instant::now());
        let (me, turn) = (self.me.clone(), self.turn.get());
        glib::timeout_add_local(Duration::from_millis(200), move || {
            match me.upgrade().filter(|me| me.turn.get() == turn) {
                Some(me) => {
                    me.follow();
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            }
        });
    }

    /// Move the timeline with the clip, and hide the controls of a pointer
    /// at rest.
    fn follow(&self) {
        let phase = self.phase.get();
        if phase == Phase::Playing {
            let (place, length) = {
                let running = self.running.borrow();
                let Some(running) = running.as_ref() else {
                    return;
                };
                (
                    running.player.query_position::<gst::ClockTime>(),
                    running.player.query_duration::<gst::ClockTime>(),
                )
            };
            if let Some(length) = length {
                self.set_length(length.nseconds() as f64 / 1e9);
            }
            if let Some(place) = place.filter(|_| !self.jumping.get()) {
                self.set_position(place.nseconds() as f64 / 1e9);
            }
        }
        if self.over_sound() {
            self.volume_used.set(Instant::now());
        } else if self.volume_used.get().elapsed() > VOLUME_STAY {
            self.volume_room.set_reveal_child(false);
        }
        let over_controls = self
            .controls
            .state_flags()
            .contains(gtk::StateFlags::PRELIGHT);
        if over_controls {
            self.moved.set(Instant::now());
        }
        let stay = phase != Phase::Playing || self.moved.get().elapsed() < CONTROLS_STAY;
        if self.controls.reveals_child() != stay {
            self.controls.set_reveal_child(stay);
        }
    }

    fn hear(&self, message: &gst::Message) {
        match message.view() {
            // Of the end the jump under way just left.
            gst::MessageView::Eos(_) if self.jumping.get() => {}
            gst::MessageView::Eos(_) if LOOPS.get() && self.phase.get() == Phase::Playing => {
                self.set_position(0.0);
                self.jump_now(gst::ClockTime::ZERO);
            }
            gst::MessageView::Eos(_) => {
                self.set_position(self.timeline.adjustment().upper());
                self.set_phase(Phase::Ended);
            }
            gst::MessageView::Error(error) => {
                let (text, _) = stream::explain(error);
                crate::window::debug_log(&format!(
                    "VIDEO error={} debug={:?}",
                    error.error(),
                    error.debug()
                ));
                self.fail(&text);
            }
            gst::MessageView::AsyncDone(_) => {
                self.jumping.set(false);
                if let Some(next) = self.jump_to.take() {
                    self.jump_now(next);
                }
            }
            // The sound device changed: take a new clock.
            gst::MessageView::ClockLost(_) if self.phase.get() == Phase::Playing => {
                self.set_playing(false);
                self.set_playing(true);
            }
            _ => {}
        }
    }

    fn jump(&self, seconds: f64) {
        self.moved.set(Instant::now());
        if !self.shows_frames() {
            return;
        }
        let end = self.timeline.adjustment().upper();
        let seconds = seconds.clamp(0.0, end);
        self.set_position(seconds);
        if self.phase.get() == Phase::Ended {
            self.set_playing(false);
        }
        let place = gst::ClockTime::from_nseconds((seconds * 1e9) as u64);
        // While dragging, one jump at a time and then the newest.
        if self.jumping.get() {
            self.jump_to.set(Some(place));
        } else {
            self.jump_now(place);
        }
    }

    fn jump_now(&self, place: gst::ClockTime) {
        let running = self.running.borrow();
        let Some(running) = running.as_ref() else {
            return;
        };
        self.jumping.set(true);
        // Away from the GTK thread: a jump waits for the read under way.
        running.player.call_async(move |player| {
            let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE;
            if player.seek_simple(flags, place).is_err() {
                let _ = player.post_message(gst::message::AsyncDone::builder().build());
            }
        });
    }

    fn fail(&self, text: &str) {
        self.stop();
        self.message.set_text(&format!(
            "{text}\nOpen With… in the right-click menu may still play it."
        ));
        self.set_phase(Phase::Failed);
    }

    fn over_sound(&self) -> bool {
        self.controls.is_visible() && self.sound_pointer.contains_pointer()
    }

    /// The wheel: with the pointer on the speaker or its slider it changes
    /// the volume. Otherwise it is the viewer's, and this is false.
    pub fn wheel_turned(&self, dy: f64) -> bool {
        let over = self.over_sound();
        if over {
            self.set_volume(SOUND.get().shown() - dy.signum() * VOLUME_STEP);
        }
        over
    }

    fn set_volume(&self, volume: f64) {
        self.volume_used.set(Instant::now());
        SOUND.set(SOUND.get().at(volume));
        self.apply_sound();
    }

    fn apply_sound(&self) {
        let sound = SOUND.get();
        let muted = !sound.on;
        self.volume.set_value(sound.shown());
        self.sound.set_icon_name(if muted {
            icons::SOUND_OFF
        } else {
            icons::SOUND
        });
        self.sound
            .set_tooltip_text(Some(if muted { "Sound on" } else { "Sound off" }));
        if let Some(running) = self.running.borrow().as_ref() {
            sound.give(&running.player);
        }
    }

    fn set_length(&self, seconds: f64) {
        if seconds > 0.0 && (self.timeline.adjustment().upper() - seconds).abs() > 0.05 {
            self.timeline.set_range(0.0, seconds);
        }
        let text = length_text((seconds * 1000.0) as i64).unwrap_or_default();
        if self.length.text() != text {
            self.length.set_text(&text);
        }
    }

    fn set_position(&self, seconds: f64) {
        self.timeline.set_value(seconds);
        let text = clock_text(seconds as i64);
        if self.position.text() != text {
            self.position.set_text(&text);
        }
    }

    fn set_phase(&self, phase: Phase) {
        self.phase.set(phase);
        let clip = self.clip.borrow().is_some();
        let started = !matches!(phase, Phase::Still | Phase::Failed);
        self.controls.set_visible(clip && started);
        self.controls.set_reveal_child(true);
        self.start
            .set_visible(clip && matches!(phase, Phase::Still | Phase::Ended));
        self.message.set_visible(clip && phase == Phase::Failed);
        let (icon, tip) = match phase {
            Phase::Playing | Phase::Opening => (icons::PAUSE, "Pause (Space)"),
            _ => (icons::PLAY, "Play (Space)"),
        };
        self.play.set_icon_name(icon);
        self.play.set_tooltip_text(Some(tip));
        self.timeline.set_sensitive(self.shows_frames());
        if clip && started {
            let beside = self.beside.borrow();
            let beside = |direction| beside.as_ref().is_some_and(|ask| ask(direction));
            self.previous.set_sensitive(beside(-1));
            self.next.set_sensitive(beside(1));
        }
        self.loops.set_active(LOOPS.get());
        self.apply_sound();
        self.keep_awake(phase == Phase::Playing);
    }

    /// The screen must not dim or lock while a clip plays.
    fn keep_awake(&self, on: bool) {
        let window = self.picture.root().and_downcast::<gtk::Window>();
        let application = gio::Application::default().and_downcast::<gtk::Application>();
        let Some(application) = application else {
            return;
        };
        match (on, self.awake.get()) {
            (true, None) => {
                let flags = gtk::ApplicationInhibitFlags::IDLE;
                let cookie = application.inhibit(window.as_ref(), flags, Some("Playing a video"));
                // 0: this desktop has no such service.
                self.awake.set(Some(cookie).filter(|cookie| *cookie != 0));
            }
            (false, Some(cookie)) => {
                application.uninhibit(cookie);
                self.awake.set(None);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slider_and_the_speaker_button_agree() {
        let new = Sound {
            on: true,
            volume: None,
        };
        assert_eq!(new.shown(), 1.0);
        let quiet = new.at(0.3);
        assert_eq!(quiet.shown(), 0.3);
        assert_eq!(quiet.toggled().shown(), 0.0);
        assert_eq!(quiet.toggled().toggled(), quiet, "as loud as before");
        // Moved up from silence, the sound is on.
        assert_eq!(quiet.toggled().at(0.05).shown(), 0.05);
        // Dragged down to silence, then switched on: heard.
        let silent = quiet.at(0.02).at(-0.1);
        assert!(!silent.on);
        assert_eq!(silent.toggled().shown(), 0.5);
        assert_eq!(quiet.at(1.4).shown(), 1.0);
    }
}
