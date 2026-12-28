//! Frame watch: per-frame checks (toolbar fitting, resize, thumbnail repair)
//! that let the screen rest. A plain tick callback that never ends makes GTK
//! ask for every frame of the display for as long as the window exists, also
//! when nothing moves. [`watch`] takes the same closure as
//! `add_tick_callback` and runs it in the same phase, but pauses all watches
//! after [`REST_AFTER`] without input or drawing. Input, or a frame anything
//! else asks for, wakes them in that same frame; while paused they still run
//! [`BEAT`] apart, for a change that neither draws nor comes from input.
//!
//! For a check that lasts as long as its widget. An animation that ends uses
//! `add_tick_callback`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gdk, glib};

const REST_AFTER: Duration = Duration::from_secs(2);
const BEAT: Duration = Duration::from_millis(250);
/// The clock may still finish the frame that was under way when the watches
/// paused; that one is nobody's request.
const LAST_FRAME: Duration = Duration::from_millis(40);

/// When the watches run every frame. Pure.
#[derive(Clone, Copy, Debug)]
struct Rest {
    active: Instant,
    /// Since when they are paused.
    paused: Option<Instant>,
}

impl Rest {
    fn input(&mut self, now: Instant) -> bool {
        self.active = now;
        self.paused.take().is_some()
    }

    /// Something asked for a frame. True when the watches must wake for it.
    /// While they run, their own frames cannot be told from others, so only a
    /// pause shows whether anything else still draws.
    fn frame(&mut self, now: Instant) -> bool {
        match self.paused {
            Some(since) if now.duration_since(since) >= LAST_FRAME => self.input(now),
            _ => false,
        }
    }

    /// True when it is time to pause.
    fn pause(&mut self, now: Instant) -> bool {
        let due = self.paused.is_none() && now.duration_since(self.active) >= REST_AFTER;
        if due {
            self.paused = Some(now);
        }
        due
    }
}

type Check = Rc<dyn Fn(&gtk4::Widget, &gdk::FrameClock) -> glib::ControlFlow>;

struct Watch {
    widget: glib::WeakRef<gtk4::Widget>,
    check: Check,
    tick: RefCell<Option<gtk4::TickCallbackId>>,
    ended: Cell<bool>,
}

struct Watches {
    rest: Cell<Rest>,
    all: RefCell<Vec<Rc<Watch>>>,
    clocks: RefCell<Vec<glib::WeakRef<gdk::FrameClock>>>,
    windows: RefCell<Vec<glib::WeakRef<gtk4::Root>>>,
    /// Its own beat asks for a frame too.
    beating: Cell<bool>,
}

thread_local! {
    static WATCHES: Rc<Watches> = Rc::new(Watches {
        rest: Cell::new(Rest { active: Instant::now(), paused: Some(Instant::now()) }),
        all: RefCell::default(),
        clocks: RefCell::default(),
        windows: RefCell::default(),
        beating: Cell::new(false),
    });
}

/// Run `check` every frame while anything happens, until it breaks or
/// `widget` is gone.
pub fn watch<W: IsA<gtk4::Widget>>(
    widget: &W,
    check: impl Fn(&W, &gdk::FrameClock) -> glib::ControlFlow + 'static,
) {
    WATCHES.with(|watches| {
        watches.all.borrow_mut().push(Rc::new(Watch {
            widget: widget.upcast_ref::<gtk4::Widget>().downgrade(),
            check: Rc::new(move |widget, clock| {
                check(
                    widget.downcast_ref::<W>().expect("the watched widget"),
                    clock,
                )
            }),
            tick: RefCell::default(),
            ended: Cell::new(false),
        }));
        let on_realize = watches.clone();
        widget.connect_realize(move |widget| on_realize.listen(widget.upcast_ref()));
        if widget.is_realized() {
            watches.listen(widget.upcast_ref());
        }
        watches.input();
        // Awake already: the new one starts now.
        watches.run(false);
    });
}

/// Run every frame again, for motion a watch is about to carry without input
/// having come first.
pub fn wake() {
    WATCHES.with(|watches| watches.input());
}

impl Watches {
    fn change<T>(&self, change: impl FnOnce(&mut Rest, Instant) -> T) -> T {
        let mut rest = self.rest.get();
        let result = change(&mut rest, Instant::now());
        self.rest.set(rest);
        result
    }

    /// Hear the input and the frames of the window `widget` is in.
    fn listen(self: &Rc<Self>, widget: &gtk4::Widget) {
        fn new<T: glib::object::ObjectType>(
            known: &RefCell<Vec<glib::WeakRef<T>>>,
            item: &T,
        ) -> bool {
            let mut known = known.borrow_mut();
            known.retain(|known| known.upgrade().is_some());
            let new = !known
                .iter()
                .any(|known| known.upgrade().as_ref() == Some(item));
            if new {
                known.push(item.downgrade());
            }
            new
        }
        if let Some(clock) = widget
            .frame_clock()
            .filter(|clock| new(&self.clocks, clock))
        {
            let watches = self.clone();
            clock.connect_before_paint(move |_| {
                if !watches.beating.get() && watches.change(Rest::frame) {
                    watches.wake();
                }
            });
        }
        if let Some(root) = widget.root().filter(|root| new(&self.windows, root)) {
            let events = gtk4::EventControllerLegacy::new();
            events.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let watches = self.clone();
            events.connect_event(move |_, _| {
                watches.input();
                glib::Propagation::Proceed
            });
            root.add_controller(events);
        }
        self.input();
    }

    fn input(self: &Rc<Self>) {
        if self.change(Rest::input) {
            self.wake();
        }
    }

    fn wake(self: &Rc<Self>) {
        self.beating.set(false);
        self.run(false);
        let watches = self.clone();
        glib::timeout_add_local(Duration::from_millis(500), move || {
            if !watches.change(Rest::pause) {
                return glib::ControlFlow::Continue;
            }
            for watch in watches.all.borrow().iter() {
                if let Some(tick) = watch.tick.take() {
                    tick.remove();
                }
            }
            watches.beat();
            glib::ControlFlow::Break
        });
    }

    fn beat(self: &Rc<Self>) {
        let watches = self.clone();
        glib::timeout_add_local(BEAT, move || {
            if watches.rest.get().paused.is_none() {
                return glib::ControlFlow::Break;
            }
            watches.run(true);
            glib::ControlFlow::Continue
        });
    }

    /// Give every watch its tick callback: for one frame, or until the pause.
    fn run(self: &Rc<Self>, once: bool) {
        self.all
            .borrow_mut()
            .retain(|watch| !watch.ended.get() && watch.widget.upgrade().is_some());
        let all = self.all.borrow().clone();
        for watch in all {
            let Some(widget) = watch
                .widget
                .upgrade()
                .filter(|_| watch.tick.borrow().is_none())
            else {
                continue;
            };
            if once {
                // A hidden page needs no beat; showing it draws.
                if !widget.is_mapped() {
                    continue;
                }
                self.beating.set(true);
            }
            let ticking = watch.clone();
            let watches = self.clone();
            let id = widget.add_tick_callback(move |widget, clock| {
                let flow = (ticking.check)(widget, clock);
                if flow == glib::ControlFlow::Break {
                    ticking.ended.set(true);
                }
                // Woken meanwhile: this one stays.
                let beat = once && watches.rest.get().paused.is_some();
                if beat {
                    // The clock may add one more frame after this one.
                    watches.beating.set(false);
                    watches.change(|rest, now| rest.paused = Some(now));
                }
                if beat || flow == glib::ControlFlow::Break {
                    // Ends by itself: only forget the id.
                    ticking.tick.take();
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
            watch.tick.replace(Some(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_rests_after_quiet_and_wakes_for_input_and_others_frames() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut rest = Rest {
            active: start,
            paused: None,
        };
        assert!(!rest.pause(at(1_900)));
        assert!(!rest.frame(at(1_950)), "its own frames keep nothing awake");
        assert!(rest.pause(at(2_000)));
        assert!(!rest.pause(at(2_500)), "paused once");
        assert!(!rest.frame(at(2_016)), "the frame that was under way");
        assert!(rest.frame(at(2_100)), "something draws");
        assert!(!rest.input(at(3_000)), "awake already");
        assert!(!rest.pause(at(4_900)), "counted from the input");
        assert!(rest.pause(at(5_000)));
        assert!(rest.input(at(5_001)));
    }

    /// A quiet window stops asking for frames; a change without a frame is
    /// still seen by the next beat, and a redraw wakes the watch at once.
    #[test]
    #[ignore = "requires a GTK display"]
    fn a_quiet_window_stops_drawing_and_wakes_again() {
        gtk4::init().unwrap();
        let settle = |ms| {
            let until = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < until {
                while glib::MainContext::default().iteration(false) {}
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let label = gtk4::Label::new(Some("a"));
        let window = gtk4::Window::builder().child(&label).build();
        let runs = Rc::new(Cell::new(0));
        let counted = runs.clone();
        watch(&label, move |_, _| {
            counted.set(counted.get() + 1);
            glib::ControlFlow::Continue
        });
        window.present();
        settle(1_000);
        assert!(runs.get() > 30, "awake: {} runs", runs.get());
        settle(2_500);
        runs.set(0);
        settle(1_000);
        assert!(
            (1..=8).contains(&runs.get()),
            "at rest: {} runs",
            runs.get()
        );
        label.set_text("b");
        runs.set(0);
        settle(1_000);
        assert!(runs.get() > 30, "drawing wakes it: {} runs", runs.get());
        window.close();
    }
}
