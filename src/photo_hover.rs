//! What happens to the photo under the pointer, in every view: it rises, a
//! shadow falls under it, an outline runs round it. Each has a switch in
//! Settings > Interface; the outline is off until it is turned on. The outline itself is in `css/photo_wall.css`.

use std::cell::{Cell, RefCell};

use gtk4 as gtk;
use rusqlite::Connection;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    Raise,
    Shadow,
    Outline,
}

impl Effect {
    fn key(self) -> &'static str {
        match self {
            Self::Raise => "photo-hover-raise",
            Self::Shadow => "photo-hover-shadow",
            Self::Outline => "photo-hover-outline",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effects {
    pub raise: bool,
    pub shadow: bool,
    pub outline: bool,
}

/// How long the photo under the pointer takes to rise, and to sink back once
/// the pointer has left, in every view. Slower down than up: on the way across
/// the photos the ones behind are still sinking while the next one rises.
/// `photo_wall.css` has the same times and curve for the outline, the shadow
/// and the album cards.
const RISE_MS: u32 = 240;
const SINK_MS: u32 = 380;
pub const EASING: libadwaita::Easing = libadwaita::Easing::EaseInOutSine;

pub fn time_ms(rising: bool) -> u32 {
    if rising {
        RISE_MS
    } else {
        SINK_MS
    }
}

/// One photo on its way up or down, for a view with its own clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct Rise {
    from: f64,
    up: bool,
    seconds: f64,
}

impl Rise {
    /// Already there, or down.
    pub fn at(up: bool) -> Self {
        Self {
            from: f64::from(up),
            up,
            seconds: 0.0,
        }
    }

    /// `seconds` later, on the way `up` or down from where it is. True while
    /// there is more to move.
    pub fn step(&mut self, up: bool, seconds: f64) -> bool {
        if up != self.up {
            *self = Self {
                from: self.level(),
                up,
                seconds: 0.0,
            };
        }
        self.seconds += seconds;
        self.level() != f64::from(up)
    }

    /// From 0, down, to 1.
    pub fn level(&self) -> f64 {
        let time = f64::from(time_ms(self.up)) / 1000.0;
        if self.seconds >= time {
            return f64::from(self.up);
        }
        // `EASING`, worked out here: libadwaita's own needs GTK to be running.
        let eased = (1.0 - (std::f64::consts::PI * self.seconds / time).cos()) / 2.0;
        self.from + (f64::from(self.up) - self.from) * eased
    }
}

/// Until the user chooses.
const DEFAULT: Effects = Effects {
    raise: true,
    shadow: true,
    outline: false,
};

thread_local! {
    static NOW: Cell<Effects> = const { Cell::new(DEFAULT) };
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
}

/// The library's saved choices, else the defaults.
pub fn saved(connection: &Connection) -> Effects {
    let on = |effect: Effect, default: bool| {
        crate::settings::saved_bool(connection, effect.key()).unwrap_or(default)
    };
    Effects {
        raise: on(Effect::Raise, DEFAULT.raise),
        shadow: on(Effect::Shadow, DEFAULT.shadow),
        outline: on(Effect::Outline, DEFAULT.outline),
    }
}

pub fn save(connection: &Connection, effect: Effect, on: bool) -> anyhow::Result<()> {
    crate::db::set_setting(connection, effect.key(), &on.to_string())?;
    apply(saved(connection));
    Ok(())
}

/// Use `effects` from now on, without saving.
pub fn apply(effects: Effects) {
    NOW.set(effects);
    PROVIDER.with_borrow(|provider| {
        if let Some(provider) = provider {
            provider.load_from_string(&css(effects));
        }
    });
}

/// Whether PIC draws photos under the pointer larger.
pub fn raises() -> bool {
    NOW.get().raise
}

/// Above every theme: these are the user's choices.
pub fn install(display: &gtk::gdk::Display) {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&css(NOW.get()));
    gtk::style_context_add_provider_for_display(
        display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 20,
    );
    PROVIDER.replace(Some(provider));
}

fn css(effects: Effects) -> String {
    let mut css = String::new();
    // An album card rises as a whole; the photos are drawn larger by
    // `SquareTile::raise` and the photostrip.
    if effects.raise {
        css += ".album-card:hover { transform: scale(1.025); }\n";
    }
    // Without it a theme's own shadow stays as it is.
    if effects.shadow {
        css += ".pointed:not(.honeycomb-tile) .photo-frame.photo-tile:not(.folder-photo-selected) \
                { box-shadow: 0 5px 14px alpha(black, 0.40); }\n";
    }
    // Every view draws the outline in these two.
    if !effects.outline {
        css += "@define-color pic_photo_pointed transparent;\n\
                @define-color pic_photo_pointed_line transparent;\n";
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Effects = Effects {
        raise: true,
        shadow: true,
        outline: true,
    };

    #[test]
    fn only_the_outline_is_off_until_it_is_turned_on() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let nothing_saved = saved(&connection);
        assert!(nothing_saved.raise && nothing_saved.shadow && !nothing_saved.outline);
        save(&connection, Effect::Outline, true).unwrap();
        assert_eq!(saved(&connection), ALL);
        save(&connection, Effect::Shadow, false).unwrap();
        let without_shadow = Effects {
            shadow: false,
            ..ALL
        };
        assert_eq!(saved(&connection), without_shadow);
        assert!(raises());
        save(&connection, Effect::Raise, false).unwrap();
        assert!(!raises());
        save(&connection, Effect::Shadow, true).unwrap();
        save(&connection, Effect::Raise, true).unwrap();
        assert_eq!(saved(&connection), ALL);
        assert!(raises());
    }

    #[test]
    fn a_photo_turns_round_where_it_is_and_sinks_slower_than_it_rose() {
        let frame = 1.0 / 60.0;
        let mut rise = Rise::default();
        assert!(!rise.step(false, frame), "nothing to do");
        let up = 1 + (0..60).take_while(|_| rise.step(true, frame)).count();
        assert_eq!((up, rise.level()), (15, 1.0));
        for _ in 0..6 {
            rise.step(false, frame);
        }
        let halfway = rise.level();
        assert!(halfway > 0.5 && halfway < 1.0, "{halfway}");
        rise.step(true, 0.0);
        assert_eq!(rise.level(), halfway);
        while rise.step(true, frame) {}
        let down = 1 + (0..60).take_while(|_| rise.step(false, frame)).count();
        assert_eq!((down, rise.level()), (23, 0.0));
    }

    /// The stylesheet cannot read these numbers, so it repeats them.
    #[test]
    fn the_outline_shadow_and_album_cards_keep_the_same_time() {
        let css = crate::css::PHOTO_WALL;
        let curve = "cubic-bezier(0.37, 0, 0.63, 1)";
        for what in ["outline-color", "box-shadow", "transform"] {
            for time in [RISE_MS, SINK_MS] {
                let transition = format!("{what} {time}ms {curve}");
                assert_eq!(css.matches(&transition).count(), 1, "{transition}");
            }
            assert_eq!(css.matches(&format!("{what} ")).count(), 2, "{what}");
        }
    }

    #[test]
    fn the_stylesheet_has_only_what_is_on() {
        let parts = |effects| {
            let css = css(effects);
            ["transform", "box-shadow", "transparent"].map(|part| css.contains(part))
        };
        assert_eq!(parts(ALL), [true, true, false]);
        let none = Effects {
            raise: false,
            shadow: false,
            outline: false,
        };
        assert_eq!(parts(none), [false, false, true]);
    }
}
