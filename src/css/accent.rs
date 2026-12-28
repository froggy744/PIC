//! The user's own accent colour for themes that allow it (header key
//! `accent: user`).
//!
//! From the picked colour this derives the three named colours such a theme
//! takes its accent from: the accent itself, the text on it, and the accent
//! used for text and icons.

use gtk4::gdk::RGBA;

/// Contrast below which an accent would sink into the panels. Low on
/// purpose: a deep crimson is used as picked, only near-black is lifted.
const MARK_CONTRAST: f32 = 1.4;
/// Contrast accent-coloured text needs against the panels (WCAG 1.4.3).
const TEXT_CONTRAST: f32 = 4.5;
/// White text is kept on an accent down to this contrast, dark text below.
const WHITE_TEXT_CONTRAST: f32 = 3.5;

/// Ready-made accents in Settings > Themes. The theme's own comes first there.
pub(crate) const PRESETS: [(&str, &str); 9] = [
    ("Amber", "#E39A3B"),
    ("Blue", "#3584E4"),
    ("Teal", "#2A9D98"),
    ("Green", "#4CA65B"),
    ("Yellow", "#D9B92E"),
    ("Red", "#E0524A"),
    ("Pink", "#D56199"),
    ("Purple", "#9A66D4"),
    ("Grey", "#8E96A0"),
];

fn grey(level: f32) -> RGBA {
    RGBA::new(level, level, level, 1.0)
}

fn luminance(color: &RGBA) -> f32 {
    let linear = |channel: f32| {
        if channel <= 0.040_45 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.red()) + 0.7152 * linear(color.green()) + 0.0722 * linear(color.blue())
}

pub(super) fn contrast(a: &RGBA, b: &RGBA) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(super) fn mix(from: &RGBA, to: &RGBA, amount: f32) -> RGBA {
    let channel = |a: f32, b: f32| a + (b - a) * amount;
    RGBA::new(
        channel(from.red(), to.red()),
        channel(from.green(), to.green()),
        channel(from.blue(), to.blue()),
        1.0,
    )
}

/// `color` at full brightness with its hue and saturation kept.
fn vivid(color: &RGBA) -> RGBA {
    let peak = color.red().max(color.green()).max(color.blue());
    if peak <= 0.0 {
        return *color;
    }
    RGBA::new(
        color.red() / peak,
        color.green() / peak,
        color.blue() / peak,
        1.0,
    )
}

/// `color`, changed just far enough to reach `target` against the panels.
/// Dark themes brighten it first and add white only when full brightness is
/// not enough, because white washes a colour out. Light themes darken it.
fn readable(color: &RGBA, dark_theme: bool, target: f32) -> RGBA {
    let (panel, steps) = if dark_theme {
        let bright = vivid(color);
        (grey(0.2), vec![(*color, bright), (bright, grey(1.0))])
    } else {
        (grey(0.96), vec![(*color, grey(0.0))])
    };
    steps
        .iter()
        .flat_map(|(from, to)| (0..=50).map(move |step| mix(from, to, step as f32 / 50.0)))
        .find(|candidate| contrast(candidate, &panel) >= target)
        .unwrap_or(grey(if dark_theme { 1.0 } else { 0.0 }))
}

/// A colour from a stylesheet or a setting. GDK's own parser does not know
/// `transparent`.
pub(crate) fn parse(value: &str) -> Option<RGBA> {
    if value == "transparent" {
        return Some(RGBA::new(0.0, 0.0, 0.0, 0.0));
    }
    RGBA::parse(value).ok()
}

/// `color` for a stylesheet or a setting: `#RRGGBB`, or `transparent`.
pub(crate) fn to_hex(color: &RGBA) -> String {
    if color.alpha() == 0.0 {
        return "transparent".to_owned();
    }
    let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02X}{:02X}{:02X}",
        byte(color.red()),
        byte(color.green()),
        byte(color.blue())
    )
}

/// The stylesheet that recolours an `accent: user` theme with `picked`.
pub(crate) fn stylesheet(picked: &RGBA, dark_theme: bool) -> String {
    let accent = readable(picked, dark_theme, MARK_CONTRAST);
    let on_accent = if contrast(&grey(1.0), &accent) >= WHITE_TEXT_CONTRAST {
        grey(1.0)
    } else {
        grey(0.08)
    };
    let text = readable(&accent, dark_theme, TEXT_CONTRAST);
    format!(
        "@define-color accent_bg_color {};\n\
         @define-color accent_fg_color {};\n\
         @define-color accent_color {};\n",
        to_hex(&accent),
        to_hex(&on_accent),
        to_hex(&text)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_picked_colour_gives_a_visible_accent_with_readable_text() {
        let extremes = ["#000000", "#FFFFFF", "#0A1A4A", "#FFFFC0", "#0000FF"];
        let presets = PRESETS.iter().map(|(_, hex)| *hex);
        for hex in extremes.into_iter().chain(presets) {
            for (dark, panel) in [(true, grey(0.2)), (false, grey(0.96))] {
                let css = stylesheet(&RGBA::parse(hex).unwrap(), dark);
                let colours: Vec<RGBA> = css
                    .lines()
                    .map(|line| {
                        let value = line.rsplit(' ').next().unwrap();
                        RGBA::parse(value.trim_end_matches(';')).unwrap()
                    })
                    .collect();
                let [accent, on_accent, text] = colours[..] else {
                    panic!("three colours in {css}");
                };
                // A little slack: the colours are rounded to 8 bits.
                assert!(contrast(&accent, &panel) > 1.35, "{hex} {dark} {css}");
                assert!(contrast(&on_accent, &accent) > 3.4, "{hex} {dark} {css}");
                assert!(contrast(&text, &panel) > 4.4, "{hex} {dark} {css}");
            }
        }
        // Strong colours are used exactly as picked, not washed out.
        for hex in ["#3584E4", "#9B1040"] {
            let css = stylesheet(&RGBA::parse(hex).unwrap(), true);
            assert!(css.contains(&format!("accent_bg_color {hex};")), "{css}");
        }
    }
}
