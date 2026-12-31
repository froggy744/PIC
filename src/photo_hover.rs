//! What happens to the photo under the pointer, in every view: it rises, or
//! zooms inside its own edges, by a size the user chooses; a shadow falls under
//! it, an outline runs round it. All chosen in Settings > Interface
//! (`settings/mouse_over.rs`); the outline is off until it is turned on. The
//! outline itself is in `css/photo_wall.css`, the zoom in `photo_zoom.rs`.

use std::cell::{Cell, RefCell};

use gtk4 as gtk;
use rusqlite::Connection;

/// How the photo itself moves: one of these, never two.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    Still,
    Raise,
    Zoom,
}

/// How far it rises or zooms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    key: &'static str,
    /// In Settings; the star marks the default.
    pub name: &'static str,
    /// Pixels over each end of a gallery photo's longer side.
    raise: f32,
    /// Part of its size that the photo grows inside its tile.
    zoom: f32,
}

const fn size(key: &'static str, name: &'static str, raise: f32, zoom: f32) -> Size {
    Size {
        key,
        name,
        raise,
        zoom,
    }
}

/// Standard is what PIC did before there was a choice, and its website does.
pub const SIZES: [Size; 5] = [
    size("slight", "Slight", 3.0, 0.04),
    size("standard", "Standard *", STANDARD_RAISE, 0.07),
    size("more", "More", 7.0, 0.11),
    size("strong", "Strong", 9.0, 0.16),
    size("very-strong", "Very strong", 12.0, 0.25),
];
const STANDARD_RAISE: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    Shadow,
    Outline,
}

impl Effect {
    fn key(self) -> &'static str {
        match self {
            Self::Shadow => "photo-hover-shadow",
            Self::Outline => "photo-hover-outline",
        }
    }
}

const RAISE_KEY: &str = "photo-hover-raise";
const ZOOM_KEY: &str = "photo-hover-zoom";
const SIZE_KEY: &str = "photo-hover-size";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effects {
    pub motion: Motion,
    pub size: Size,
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
    motion: Motion::Zoom,
    size: SIZES[1],
    shadow: true,
    outline: false,
};

thread_local! {
    static NOW: Cell<Effects> = const { Cell::new(DEFAULT) };
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
}

/// The library's saved choices, else the defaults.
pub fn saved(connection: &Connection) -> Effects {
    let chosen = |key: &str| crate::settings::saved_bool(connection, key);
    let on = |key: &str, default: bool| chosen(key).unwrap_or(default);
    let motion = match (chosen(ZOOM_KEY), chosen(RAISE_KEY)) {
        (Some(true), _) => Motion::Zoom,
        (_, Some(true)) => Motion::Raise,
        (None, None) => DEFAULT.motion,
        _ => Motion::Still,
    };
    let size = crate::db::setting(connection, SIZE_KEY).ok().flatten();
    let size = SIZES
        .into_iter()
        .find(|known| Some(known.key) == size.as_deref());
    Effects {
        motion,
        size: size.unwrap_or(DEFAULT.size),
        shadow: on(Effect::Shadow.key(), DEFAULT.shadow),
        outline: on(Effect::Outline.key(), DEFAULT.outline),
    }
}

pub fn save(connection: &Connection, effect: Effect, on: bool) -> anyhow::Result<()> {
    keep(connection, effect.key(), &on.to_string())
}

pub fn save_motion(connection: &Connection, motion: Motion) -> anyhow::Result<()> {
    keep(
        connection,
        RAISE_KEY,
        &(motion == Motion::Raise).to_string(),
    )?;
    keep(connection, ZOOM_KEY, &(motion == Motion::Zoom).to_string())
}

pub fn save_size(connection: &Connection, size: Size) -> anyhow::Result<()> {
    keep(connection, SIZE_KEY, size.key)
}

fn keep(connection: &Connection, key: &str, value: &str) -> anyhow::Result<()> {
    crate::db::set_setting(connection, key, value)?;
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

/// How far a gallery photo under the pointer rises over each end of its longer
/// side, in pixels; 0 when it does not rise.
pub fn raise_px() -> f32 {
    let now = NOW.get();
    if now.motion == Motion::Raise {
        now.size.raise
    } else {
        0.0
    }
}

/// The chosen rise as a part of the standard one, for a view whose photos rise
/// by another measure.
pub fn raise_part() -> f32 {
    raise_px() / STANDARD_RAISE
}

/// How much a photo under the pointer grows inside its own edges, 0.07 for 7 %;
/// 0 when it does not zoom.
pub fn zoom() -> f32 {
    let now = NOW.get();
    if now.motion == Motion::Zoom {
        now.size.zoom
    } else {
        0.0
    }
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
    // An album card rises as a whole, a card of the index page without its
    // name, a large photo there in its own shape; the photos are drawn larger by
    // `SquareTile::raise` and the photostrip.
    if effects.motion == Motion::Raise {
        let scale = 1.0 + 0.025 * effects.size.raise / STANDARD_RAISE;
        css += &format!(
            ".album-card:hover, .home-cinema-card:hover .home-cinema-tile, \
             .home-mosaic .home-cinema-tile:hover {{ transform: scale({scale}); }}\n"
        );
    }
    // Without it a theme's own shadow stays as it is. A photo that zooms stays
    // in its place, so it casts none (owner, 2026-12-31).
    if effects.shadow && effects.motion != Motion::Zoom {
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

    /// Raise, zoom, shadow and outline as the views get them.
    fn now() -> (f32, f32, Effects) {
        (raise_px(), zoom(), NOW.get())
    }

    #[test]
    fn a_photo_raises_or_zooms_never_both_by_the_chosen_size() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        apply(saved(&connection));
        let (raise, zoom, first) = now();
        assert_eq!((raise, zoom), (0.0, 0.07), "zoom, standard");
        assert!(first.shadow && !first.outline);

        save_motion(&connection, Motion::Zoom).unwrap();
        assert_eq!((now().0, now().1), (0.0, 0.07));
        save_size(&connection, SIZES[4]).unwrap();
        assert_eq!((now().0, now().1), (0.0, 0.25));
        save_motion(&connection, Motion::Raise).unwrap();
        assert_eq!((now().0, now().1), (12.0, 0.0), "the size goes along");
        save_motion(&connection, Motion::Still).unwrap();
        assert_eq!((now().0, now().1), (0.0, 0.0));

        save(&connection, Effect::Outline, true).unwrap();
        save(&connection, Effect::Shadow, false).unwrap();
        let chosen = Effects {
            motion: Motion::Still,
            size: SIZES[4],
            shadow: false,
            outline: true,
        };
        assert_eq!(saved(&connection), chosen);
        assert_eq!(now().2, chosen);
        crate::db::set_setting(&connection, "photo-hover-size", "huge").unwrap();
        assert_eq!(saved(&connection).size, SIZES[1], "unknown: standard");
    }

    /// Settings of before the zoom: only whether the photo rises.
    #[test]
    fn a_raise_chosen_or_turned_off_earlier_stays_so() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        crate::db::set_setting(&connection, "photo-hover-raise", "false").unwrap();
        assert_eq!(saved(&connection).motion, Motion::Still);
        crate::db::set_setting(&connection, "photo-hover-raise", "true").unwrap();
        assert_eq!(saved(&connection).motion, Motion::Raise);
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
        let parts = |motion, size, on| {
            let css = css(Effects {
                motion,
                size,
                shadow: on,
                outline: on,
            });
            ["scale(1.025)", "scale(1.06)", "box-shadow", "transparent"]
                .map(|part| css.contains(part))
        };
        assert_eq!(
            parts(Motion::Raise, SIZES[1], true),
            [true, false, true, false]
        );
        assert_eq!(
            parts(Motion::Raise, SIZES[4], true),
            [false, true, true, false]
        );
        assert_eq!(
            parts(Motion::Zoom, SIZES[1], false),
            [false, false, false, true]
        );
        // A photo that stays in its place casts none.
        assert_eq!(
            parts(Motion::Zoom, SIZES[1], true),
            [false, false, false, false]
        );
    }
}
