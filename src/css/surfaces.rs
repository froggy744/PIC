//! The user's own panel and background colours for themes that allow it
//! (header key `surfaces: user`).
//!
//! From the two picked colours this derives every named colour such a theme
//! is painted with: the light over the page, text, buttons and what is
//! chosen, each readable on the surface it stands on.

use super::accent::{contrast, mix, parse, to_hex};
use gtk4::gdk::RGBA;

/// Contrast text needs on its surface (WCAG 1.4.3).
const TEXT_CONTRAST: f32 = 4.5;
/// Contrast below which a filled button or chosen row would sink into the
/// surface under it.
const FILL_CONTRAST: f32 = 1.8;

/// The blue of the dot in the PIC logo: the artwork's own, the one PIC uses
/// in dark mode, and a pale one for the blues and greys that hide both.
const BRAND_BLUES: [&str; 3] = ["#0C0EED", "#6465FF", "#B4B5FF"];

/// Ready-made panel colours in Settings > Themes. The theme's own comes first.
pub(crate) const PANEL_PRESETS: [(&str, &str); 10] = [
    ("Graphite", "#34373C"),
    ("Navy", "#16243D"),
    ("Petrol", "#12383D"),
    ("Forest", "#1D3527"),
    ("Olive", "#3B3C22"),
    ("Chocolate", "#3A271D"),
    ("Burgundy", "#451A25"),
    ("Plum", "#33203F"),
    ("White", "#F7F5F2"),
    ("Transparent", "transparent"),
];

/// Ready-made background colours in Settings > Themes.
pub(crate) const PAGE_PRESETS: [(&str, &str); 9] = [
    ("Stone", "#DEDBD6"),
    ("Sand", "#DCC7A3"),
    ("Clay", "#D2A78F"),
    ("Rose", "#D9B9B8"),
    ("Lavender", "#C4BCD6"),
    ("Sky", "#B4C7D9"),
    ("Sage", "#B7C4AE"),
    ("Slate", "#4B535D"),
    ("Charcoal", "#26272A"),
];

fn hex(value: &str) -> RGBA {
    parse(value).expect("valid colour")
}

/// Near-black or white, whichever reads better on `surface`; pure black for
/// the few middle tones on which neither is enough.
fn text_on(surface: &RGBA) -> RGBA {
    let (ink, white) = (hex("#151414"), hex("#FFFFFF"));
    let best = if contrast(&white, surface) > contrast(&ink, surface) {
        white
    } else {
        ink
    };
    if contrast(&best, surface) >= TEXT_CONTRAST {
        best
    } else {
        hex("#000000")
    }
}

/// The first logo blue that shows on `surface`.
fn brand_on(surface: &RGBA) -> RGBA {
    let [own, dark_mode, pale] = BRAND_BLUES.map(hex);
    [own, dark_mode]
        .into_iter()
        .find(|blue| contrast(blue, surface) >= FILL_CONTRAST)
        .unwrap_or(pale)
}

/// `from` moved towards `to`, as far as `readable` allows.
fn towards(from: &RGBA, to: &RGBA, readable: impl Fn(&RGBA) -> bool) -> RGBA {
    (0..=20)
        .rev()
        .map(|step| mix(from, to, step as f32 / 20.0))
        .find(readable)
        .unwrap_or(*from)
}

/// `color` with its distance from grey multiplied by `amount`.
fn saturate(color: &RGBA, amount: f32) -> RGBA {
    let grey = 0.2126 * color.red() + 0.7152 * color.green() + 0.0722 * color.blue();
    let channel = |value: f32| (grey + (value - grey) * amount).clamp(0.0, 1.0);
    RGBA::new(
        channel(color.red()),
        channel(color.green()),
        channel(color.blue()),
        1.0,
    )
}

/// What a theme with user surfaces is painted with.
pub(crate) struct Surfaces {
    colours: Vec<(&'static str, RGBA)>,
    /// Alpha of the thin lines on the page, drawn in white.
    line: f32,
    /// The page is dark, so GTK's own widgets must be too.
    pub(crate) dark: bool,
}

impl Surfaces {
    /// A see-through `panel` (alpha 0) shows the page: what stands on it is
    /// made for the page and its light, and `panel_bg` is the page's colour,
    /// for the panels that lie over a photo.
    pub(crate) fn new(panel: &RGBA, page: &RGBA) -> Self {
        let (white, black, warm) = (hex("#FFFFFF"), hex("#000000"), hex("#FFF7E1"));

        let paint = *panel;
        let see_through = panel.alpha() == 0.0;
        let panel = if see_through { page } else { panel };

        // The page and the pools of light on it.
        let text = text_on(page);
        let dark = contrast(&white, &text) < 1.1;
        let on_page = |surface: &RGBA| contrast(&text, surface) >= TEXT_CONTRAST;
        let (sun, glow, shade, raised) = if dark {
            (
                mix(page, &warm, 0.16),
                mix(&saturate(page, 1.6), &warm, 0.08),
                mix(page, &black, 0.25),
                mix(page, &white, 0.09),
            )
        } else {
            (
                mix(page, &warm, 0.92),
                mix(&saturate(page, 3.0), &warm, 0.3),
                mix(&saturate(page, 1.8), &black, 0.13),
                mix(page, &white, 0.18),
            )
        };
        let [sun, glow, shade, raised] =
            [sun, glow, shade, raised].map(|colour| towards(page, &colour, on_page));
        let lights = [*page, sun, glow, shade, raised];
        let soft_text = towards(&text, &mix(&text, page, 0.25), |colour| {
            lights
                .iter()
                .all(|surface| contrast(colour, surface) >= TEXT_CONTRAST)
        });

        // Filled buttons on the page take the panel's colour if it shows.
        let shows = lights
            .iter()
            .all(|surface| contrast(panel, surface) >= FILL_CONTRAST);
        let solid = if shows { *panel } else { text };
        let on_solid = text_on(&solid);
        let solid_hover = towards(&solid, &mix(&solid, &on_solid, 0.18), |colour| {
            contrast(&on_solid, colour) >= TEXT_CONTRAST
        });

        // The panels, with the page's colour for what is chosen on them.
        let on_panel = text_on(panel);
        let reads = |colour: &RGBA| {
            contrast(colour, panel) >= TEXT_CONTRAST
                && (!see_through
                    || lights
                        .iter()
                        .all(|light| contrast(colour, light) >= TEXT_CONTRAST))
        };
        let panel_soft = if reads(page) {
            *page
        } else {
            towards(&on_panel, &mix(&on_panel, panel, 0.3), reads)
        };
        let chosen = if contrast(page, panel) >= FILL_CONTRAST {
            *page
        } else {
            on_panel
        };
        let auto = towards(&on_panel, &hex("#DDA45E"), reads);

        Self {
            colours: vec![
                ("page_bg", *page),
                ("page_bar", mix(page, &black, 0.07)),
                ("page_sun", sun),
                ("page_glow", glow),
                ("page_shade", shade),
                ("page_raised", raised),
                ("page_fg", text),
                ("page_soft", soft_text),
                ("page_brand", brand_on(page)),
                ("solid_bg", solid),
                ("solid_hover", solid_hover),
                ("solid_fg", on_solid),
                ("panel_bg", *panel),
                ("panel_paint", paint),
                ("panel_fg", on_panel),
                ("panel_soft", panel_soft),
                ("panel_chosen", chosen),
                ("panel_chosen_fg", text_on(&chosen)),
                ("panel_auto", auto),
                ("panel_brand", brand_on(panel)),
            ],
            line: if dark { 0.16 } else { 0.55 },
            dark,
        }
    }

    pub(crate) fn stylesheet(&self) -> String {
        let mut css: String = self
            .colours
            .iter()
            .map(|(name, colour)| format!("@define-color {name} {};\n", to_hex(colour)))
            .collect();
        css.push_str(&format!(
            "@define-color page_line rgba(255, 255, 255, {});\n",
            self.line
        ));
        css
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_two_picked_colours_give_readable_text_and_visible_choices() {
        let extremes = [
            "#000000", "#FFFFFF", "#777777", "#808080", "#FF0000", "#00FF00", "#0000FF", "#FFFF00",
            "#151414", "#C9BEB5",
        ];
        let picks: Vec<&str> = extremes
            .into_iter()
            .chain(PANEL_PRESETS.iter().map(|(_, hex)| *hex))
            .chain(PAGE_PRESETS.iter().map(|(_, hex)| *hex))
            .collect();
        for panel in &picks {
            for page in picks.iter().filter(|page| **page != "transparent") {
                let surfaces = Surfaces::new(&hex(panel), &hex(page));
                let get = |name: &str| {
                    let found = surfaces.colours.iter().find(|(key, _)| *key == name);
                    hex(&to_hex(&found.unwrap().1))
                };
                // A little slack: the colours are rounded to 8 bits.
                if hex(panel).alpha() == 0.0 {
                    for light in ["page_sun", "page_glow", "page_shade", "page_raised"] {
                        for text in ["panel_fg", "panel_soft", "panel_auto"] {
                            assert!(
                                contrast(&get(text), &get(light)) > TEXT_CONTRAST - 0.1,
                                "see-through panel on {page}: {text} on {light}"
                            );
                        }
                    }
                }
                let check = |front: &str, back: &str, least: f32| {
                    let found = contrast(&get(front), &get(back));
                    assert!(
                        found > least - 0.1,
                        "panel {panel} page {page}: {front} on {back} is {found:.2}"
                    );
                };
                for light in [
                    "page_bg",
                    "page_sun",
                    "page_glow",
                    "page_shade",
                    "page_raised",
                ] {
                    check("page_fg", light, TEXT_CONTRAST);
                    check("page_soft", light, TEXT_CONTRAST);
                    check("solid_bg", light, FILL_CONTRAST);
                }
                check("solid_fg", "solid_bg", TEXT_CONTRAST);
                check("solid_fg", "solid_hover", TEXT_CONTRAST);
                for text in ["panel_fg", "panel_soft", "panel_auto"] {
                    check(text, "panel_bg", TEXT_CONTRAST);
                }
                check("panel_chosen", "panel_bg", FILL_CONTRAST);
                check("page_brand", "page_bg", FILL_CONTRAST);
                check("panel_brand", "panel_bg", FILL_CONTRAST);
                check("panel_chosen_fg", "panel_chosen", TEXT_CONTRAST);
                assert_eq!(get("panel_paint"), hex(panel), "used exactly as picked");
                assert_eq!(get("page_bg"), hex(page), "used exactly as picked");
            }
        }
    }
}
