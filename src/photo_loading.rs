//! The four dots shown over a photo while it loads. Look and motion are in
//! `base.css` (`.photo-loading`).

use std::cell::Cell;

use gtk4 as gtk;
use gtk4::prelude::*;
use rusqlite::Connection;

const KEY: &str = "show-photo-loading";

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(true) };
}

/// The library's saved choice; shown when none is saved.
pub fn saved(connection: &Connection) -> bool {
    crate::settings::saved_bool(connection, KEY).unwrap_or(true)
}

pub fn save(connection: &Connection, enabled: bool) -> anyhow::Result<()> {
    crate::db::set_setting(connection, KEY, &enabled.to_string())?;
    apply(enabled);
    Ok(())
}

/// Whether loading photos show the dots, from the next load on.
pub fn apply(enabled: bool) {
    ENABLED.set(enabled);
}

/// A hidden 2x2 grid of dots, centred in its overlay.
pub fn build() -> gtk::Grid {
    let dots = gtk::Grid::builder()
        .css_classes(["photo-loading"])
        .row_spacing(4)
        .column_spacing(4)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .can_target(false)
        .visible(false)
        .build();
    // Clockwise, the order the glow travels in.
    for (step, (column, row)) in [(0, 0), (1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
        let dot = gtk::Box::builder()
            .css_classes(["photo-loading-dot".to_string(), format!("step-{step}")])
            .build();
        dots.attach(&dot, column, row, 1, 1);
    }
    dots
}

/// Shows or hides the dots. The `active` class carries the animation, so it
/// starts afresh on every load and nothing runs while hidden. Stays hidden
/// when the user turned the dots off.
pub fn set_active(dots: &impl IsA<gtk::Widget>, active: bool) {
    let active = active && ENABLED.get();
    if active {
        dots.add_css_class("active");
    } else {
        dots.remove_css_class("active");
    }
    dots.set_visible(active);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn wait(ms: u64) {
        let done = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = done.clone();
        gtk::glib::timeout_add_local_once(Duration::from_millis(ms), move || flag.set(true));
        while !done.get() {
            gtk::glib::MainContext::default().iteration(true);
        }
    }

    /// The dots as drawn, 36x36 premultiplied BGRA.
    fn render(dots: &gtk::Grid, save_as: &str) -> Vec<u8> {
        let paintable = gtk::WidgetPaintable::new(Some(dots));
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, 36.0, 36.0);
        let node = snapshot.to_node().expect("the dots draw something");
        let texture = dots
            .native()
            .unwrap()
            .renderer()
            .unwrap()
            .render_texture(&node, Some(&gtk::graphene::Rect::new(0.0, 0.0, 36.0, 36.0)));
        if let Some(dir) = std::env::var_os("PIC_TEST_ARTIFACTS") {
            let _ = texture.save_to_png(std::path::Path::new(&dir).join(save_as));
        }
        let mut pixels = vec![0u8; 36 * 36 * 4];
        texture.download(&mut pixels, 36 * 4);
        pixels
    }

    /// The summed alpha of each dot, in clockwise order.
    fn dot_alphas(dots: &gtk::Grid, save_as: &str) -> [u64; 4] {
        let pixels = render(dots, save_as);
        let mut sums = [0u64; 4];
        for (index, pixel) in pixels.chunks_exact(4).enumerate() {
            let dot = match (index % 36 >= 18, index / 36 >= 18) {
                (false, false) => 0,
                (true, false) => 1,
                (true, true) => 2,
                (false, true) => 3,
            };
            sums[dot] += u64::from(pixel[3]);
        }
        sums
    }

    #[test]
    #[ignore = "needs a display"]
    fn the_glow_travels_round_the_dots_and_stops_when_hidden() {
        gtk::init().unwrap();
        let provider = gtk::CssProvider::new();
        provider.load_from_string(include_str!("css/base.css"));
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().unwrap(),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let theme = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().unwrap(),
            &theme,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
        theme.load_from_path("themes/Terminal/theme.css");
        gtk::Settings::default()
            .unwrap()
            .set_gtk_enable_animations(true);
        let dots = build();
        let overlay = gtk::Overlay::new();
        overlay.set_size_request(120, 120);
        overlay.add_overlay(&dots);
        let window = gtk::Window::builder().child(&overlay).build();
        window.present();
        wait(200);
        assert!(!dots.is_mapped());

        set_active(&dots, true);
        let mut brightest = std::collections::BTreeSet::new();
        for frame in 0..12 {
            wait(150);
            let alphas = dot_alphas(&dots, &format!("dots-{frame:02}.png"));
            brightest.insert((0..4).max_by_key(|&dot| alphas[dot]).unwrap());
        }
        assert_eq!(brightest.len(), 4, "every dot takes its turn");

        // At rest, a dot is the theme's accent colour.
        dots.remove_css_class("active");
        for (id, [red, green, blue]) in [
            ("Terminal", [0x72, 0xe4, 0x98]),
            ("darkroom", [0xe3, 0x9a, 0x3b]),
            ("gallery-white", [0x1a, 0x1a, 0x1a]),
            ("neomorphism", [0xc9, 0xd0, 0xd8]),
        ] {
            theme.load_from_path(format!("themes/{id}/theme.css"));
            wait(100);
            let pixels = render(&dots, &format!("theme-{id}.png"));
            let centre = (8 * 36 + 8) * 4;
            assert_eq!(pixels[centre..centre + 4], [blue, green, red, 255], "{id}");
        }

        set_active(&dots, false);
        assert!(!dots.is_visible() && !dots.has_css_class("active"));

        let library = Connection::open_in_memory().unwrap();
        library
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        assert!(saved(&library), "on unless turned off");
        save(&library, false).unwrap();
        assert!(!saved(&library));
        set_active(&dots, true);
        assert!(!dots.is_visible(), "turned off in Settings");
        save(&library, true).unwrap();
        set_active(&dots, true);
        assert!(dots.is_visible());
        window.destroy();
    }
}
