//! The small picture of PIC in a theme's colours in "Design your own":
//! sidebar, search, photos and bottom bar, painted from the same named
//! colours the theme itself uses.

use std::f64::consts::{FRAC_PI_2, PI};
use std::path::Path;

use gtk::cairo::{Context, LinearGradient, RadialGradient};
use gtk::gdk::RGBA;
use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk::prelude::*;
use gtk4 as gtk;

use crate::css::theme_discovery::{defined_color, ThemeManifest};

const COLUMNS: usize = 3;
const PHOTOS: usize = COLUMNS * 2;
/// Photos looked at for ones with a ready thumbnail.
const CANDIDATES: i64 = 60;

#[derive(Clone, Copy)]
pub(super) struct PreviewColours {
    page: RGBA,
    /// Light from the top left, a warm pool low down and shade bottom right.
    light: Option<[RGBA; 3]>,
    text: RGBA,
    bar: RGBA,
    panel: RGBA,
    panel_text: RGBA,
    chosen: RGBA,
    chosen_text: RGBA,
    button: RGBA,
    /// The panels are rounded and stand clear of the window's edge.
    floating: bool,
}

impl PreviewColours {
    pub(super) fn of(css: &str, manifest: &ThemeManifest) -> Self {
        let (back, front) = if manifest.dark {
            (RGBA::new(0.12, 0.12, 0.12, 1.0), RGBA::WHITE)
        } else {
            (RGBA::new(0.96, 0.96, 0.96, 1.0), RGBA::BLACK)
        };
        let get = |names: &[&str]| defined_color(css, names);
        let page = get(&["page_bg", "view_bg_color", "window_bg_color"]).unwrap_or(back);
        let light = match (
            get(&["page_sun"]),
            get(&["page_glow"]),
            get(&["page_shade"]),
        ) {
            (Some(sun), Some(glow), Some(shade)) => Some([sun, glow, shade]),
            _ => None,
        };
        let accent = get(&["accent_bg_color"]).unwrap_or(front);
        let accent_text = get(&["accent_fg_color"]).unwrap_or(back);
        Self {
            page,
            light,
            text: get(&["page_fg", "view_fg_color", "window_fg_color"]).unwrap_or(front),
            bar: get(&["headerbar_bg_color"]).unwrap_or(back),
            panel: get(&["panel_paint", "window_bg_color"]).unwrap_or(back),
            panel_text: get(&["panel_fg", "window_fg_color"]).unwrap_or(front),
            chosen: get(&["panel_chosen"]).unwrap_or(accent),
            chosen_text: get(&["panel_chosen_fg"]).unwrap_or(accent_text),
            button: get(&["solid_bg"]).unwrap_or(accent),
            floating: manifest.user_surfaces,
        }
    }
}

struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn area(x: f64, y: f64, width: f64, height: f64) -> Area {
    Area {
        x,
        y,
        width: width.max(1.0),
        height: height.max(1.0),
    }
}

fn outline(cr: &Context, area: &Area, radius: f64) {
    let r = radius.min(area.width / 2.0).min(area.height / 2.0);
    let (right, bottom) = (area.x + area.width, area.y + area.height);
    cr.new_sub_path();
    cr.arc(right - r, area.y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(right - r, bottom - r, r, 0.0, FRAC_PI_2);
    cr.arc(area.x + r, bottom - r, r, FRAC_PI_2, PI);
    cr.arc(area.x + r, area.y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

fn source(cr: &Context, colour: &RGBA, alpha: f64) {
    let [r, g, b] = [colour.red(), colour.green(), colour.blue()].map(f64::from);
    cr.set_source_rgba(r, g, b, alpha * f64::from(colour.alpha()));
}

fn block(cr: &Context, at: &Area, radius: f64, colour: &RGBA, alpha: f64) {
    outline(cr, at, radius);
    source(cr, colour, alpha);
    let _ = cr.fill();
}

pub(super) fn draw(
    cr: &Context,
    width: i32,
    height: i32,
    colours: &PreviewColours,
    photos: &[Pixbuf],
) {
    let (w, h) = (f64::from(width), f64::from(height));
    let window = area(0.5, 0.5, w - 1.0, h - 1.0);
    let _ = cr.save();
    outline(cr, &window, 10.0);
    cr.clip();
    paint_page(cr, w, h, colours);

    let gap = if colours.floating { 9.0 } else { 0.0 };
    let radius = if colours.floating { 9.0 } else { 0.0 };
    let side = (w * 0.23).clamp(74.0, 124.0);
    let (top, foot) = (30.0, 26.0);
    let left = side + 2.0 * gap;
    let right = w - gap;

    // Bars, where the theme has them, then the panels.
    if !colours.floating {
        block(cr, &area(0.0, 0.0, w, top), 0.0, &colours.bar, 1.0);
    }
    let sidebar = area(gap, gap, side, h - 2.0 * gap);
    block(cr, &sidebar, radius, &colours.panel, 1.0);
    let bottom = area(left, h - gap - foot, right - left, foot);
    let foot_colour = if colours.floating {
        &colours.panel
    } else {
        &colours.bar
    };
    block(cr, &bottom, radius.min(8.0), foot_colour, 1.0);
    if !colours.floating {
        for line in [
            area(side, 0.0, 1.0, h),
            area(side, top, w - side, 1.0),
            area(side, bottom.y, w - side, 1.0),
        ] {
            block(cr, &line, 0.0, &colours.text, 0.12);
        }
    }

    paint_sidebar(cr, &sidebar, colours);

    // The search field and a main button.
    let field = (right - left) * 0.42;
    let middle = (left + right) / 2.0;
    let search = area(middle - field / 2.0, 9.0, field, 13.0);
    block(cr, &search, 6.5, &colours.text, 0.12);
    let button = area(right - 40.0 - (9.0 - gap), 9.0, 40.0, 13.0);
    block(cr, &button, 4.0, &colours.button, 1.0);

    // The bottom bar's buttons.
    for index in 0..6 {
        let x = right - 16.0 - f64::from(index) * 15.0;
        let icon = area(x, bottom.y + foot / 2.0 - 3.0, 6.0, 6.0);
        block(cr, &icon, 2.0, &colours.panel_text, 0.7);
    }
    let name = area(left + 10.0, bottom.y + foot / 2.0 - 2.0, 44.0, 4.0);
    block(cr, &name, 2.0, &colours.panel_text, 0.5);

    let inset = if colours.floating { 0.0 } else { 8.0 };
    let grid = area(
        left + inset,
        top + inset,
        right - left - 2.0 * inset,
        bottom.y - top - 2.0 * inset - gap,
    );
    paint_photos(cr, &grid, colours, photos);
    let _ = cr.restore();

    outline(cr, &window, 10.0);
    source(cr, &colours.text, 0.25);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

fn paint_page(cr: &Context, w: f64, h: f64, colours: &PreviewColours) {
    source(cr, &colours.page, 1.0);
    let _ = cr.paint();
    let Some([sun, glow, shade]) = colours.light else {
        return;
    };
    let pool = |x: f64, y: f64, reach: f64, colour: &RGBA, strength: f64| {
        let [r, g, b] = [colour.red(), colour.green(), colour.blue()].map(f64::from);
        let light = RadialGradient::new(x, y, 0.0, x, y, reach);
        light.add_color_stop_rgba(0.0, r, g, b, strength);
        light.add_color_stop_rgba(1.0, r, g, b, 0.0);
        if cr.set_source(&light).is_ok() {
            let _ = cr.paint();
        }
    };
    let [r, g, b] = [shade.red(), shade.green(), shade.blue()].map(f64::from);
    let dusk = LinearGradient::new(w * 0.4, 0.0, w, h);
    dusk.add_color_stop_rgba(0.0, r, g, b, 0.0);
    dusk.add_color_stop_rgba(1.0, r, g, b, 0.9);
    if cr.set_source(&dusk).is_ok() {
        let _ = cr.paint();
    }
    pool(w * 0.25, h * 0.85, w * 0.5, &glow, 0.6);
    pool(w * 0.08, 0.0, w * 0.6, &sun, 0.95);
}

fn paint_sidebar(cr: &Context, sidebar: &Area, colours: &PreviewColours) {
    let line = |y: f64, share: f64, strength: f64| {
        let at = area(sidebar.x + 14.0, y, (sidebar.width - 28.0) * share, 5.0);
        block(cr, &at, 2.5, &colours.panel_text, strength);
    };
    let first = sidebar.y + 16.0;
    line(first, 0.55, 0.9);
    let row = area(sidebar.x + 7.0, first + 19.0, sidebar.width - 14.0, 20.0);
    block(cr, &row, 5.0, &colours.chosen, 1.0);
    let label = area(row.x + 7.0, row.y + 7.5, (row.width - 14.0) * 0.6, 5.0);
    block(cr, &label, 2.5, &colours.chosen_text, 0.9);
    for (index, share) in [0.8, 0.55, 0.7, 0.45].into_iter().enumerate() {
        let y = row.y + 32.0 + index as f64 * 17.0;
        if y + 5.0 < sidebar.y + sidebar.height - 8.0 {
            line(y, share, 0.5);
        }
    }
}

fn paint_photos(cr: &Context, grid: &Area, colours: &PreviewColours, photos: &[Pixbuf]) {
    let gap = 6.0;
    let width = (grid.width - gap * (COLUMNS as f64 - 1.0)) / COLUMNS as f64;
    let height = (grid.height - gap) / 2.0;
    for index in 0..PHOTOS {
        let tile = area(
            grid.x + (index % COLUMNS) as f64 * (width + gap),
            grid.y + (index / COLUMNS) as f64 * (height + gap),
            width,
            height,
        );
        let Some(photo) = photos.get(index) else {
            block(cr, &tile, 5.0, &colours.text, 0.14);
            continue;
        };
        let _ = cr.save();
        outline(cr, &tile, 5.0);
        cr.clip();
        let (pw, ph) = (f64::from(photo.width()), f64::from(photo.height()));
        let scale = (tile.width / pw).max(tile.height / ph);
        cr.translate(
            tile.x + (tile.width - pw * scale) / 2.0,
            tile.y + (tile.height - ph * scale) / 2.0,
        );
        cr.scale(scale, scale);
        cr.set_source_pixbuf(photo, 0.0, 0.0);
        let _ = cr.paint();
        let _ = cr.restore();
    }
}

/// Up to six photos of the library at `database`, from their thumbnails:
/// favourites first, then the newest, wide ones before tall ones. Edited and
/// turned photos are left out, their thumbnails being the plain originals.
pub(super) fn library_photos(database: &Path) -> anyhow::Result<Vec<image::RgbaImage>> {
    let connection = rusqlite::Connection::open_with_flags(
        database,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let mut found: Vec<crate::db::Photo> = Vec::new();
    for favourites in [true, false] {
        let mut photos =
            crate::db::photos_limited(&connection, None, favourites, None, CANDIDATES)?;
        photos.retain(|photo| {
            photo.edit_recipe.is_empty()
                && photo.rotation == 0
                && found.iter().all(|taken| taken.id != photo.id)
        });
        photos.sort_by_key(|photo| photo.width < photo.height);
        found.extend(photos);
    }
    Ok(found
        .iter()
        .filter_map(|photo| {
            let thumbnail = crate::thumbnail::existing_cache_path_untraced(
                &photo.path,
                photo.mtime,
                photo.size_bytes,
            );
            let reader = image::ImageReader::open(thumbnail.ok()??).ok()?;
            let picture = reader.with_guessed_format().ok()?.decode().ok()?;
            Some(picture.into_rgba8())
        })
        .take(PHOTOS)
        .collect())
}

pub(super) fn pixbuf(picture: image::RgbaImage) -> Pixbuf {
    let (width, height) = (picture.width() as i32, picture.height() as i32);
    Pixbuf::from_bytes(
        &gtk::glib::Bytes::from_owned(picture.into_raw()),
        Colorspace::Rgb,
        true,
        8,
        width,
        height,
        width * 4,
    )
}
