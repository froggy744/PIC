//! What happens to the photo under the pointer, in every view: it rises, a
//! shadow falls under it, an outline runs round it. Each can be turned off in
//! Settings > Interface. The outline itself is in `css/photo_wall.css`.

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

const ALL: Effects = Effects {
    raise: true,
    shadow: true,
    outline: true,
};

thread_local! {
    static NOW: Cell<Effects> = const { Cell::new(ALL) };
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
}

/// The library's saved choices; all on when none is saved.
pub fn saved(connection: &Connection) -> Effects {
    let on = |effect: Effect| crate::settings::saved_bool(connection, effect.key()).unwrap_or(true);
    Effects {
        raise: on(Effect::Raise),
        shadow: on(Effect::Shadow),
        outline: on(Effect::Outline),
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

    #[test]
    fn each_effect_is_on_until_it_is_turned_off() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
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
