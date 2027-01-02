//! Photo screensaver: a Picasa-inspired mosaic/picture pile and an iPhoto-inspired
//! cinematic slideshow. Decode/rendering runs off the GTK thread. All original
//! images and non-destructive edits remain untouched.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::Connection;

use crate::{db, edit, thumbnail};
mod comb;
mod gpu;
mod matrix;
mod rhythm;
mod soundtrack;
mod style;
use rhythm::{Conductor, Moment, Pace};
use soundtrack::Soundtrack;
use style::{Background, Stage, Style};

const STYLE_KEY: &str = "screensaver-style";
const TERMINAL_STYLE_KEY: &str = "screensaver-terminal-style";
const SOURCE_KEY: &str = "screensaver-source";
const DURATION_KEY: &str = "screensaver-duration";
const SHUFFLE_KEY: &str = "screensaver-shuffle";
const EXCLUDE_PORTRAITS_KEY: &str = "screensaver-exclude-portraits";
const SHUFFLE_TILES_KEY: &str = "screensaver-shuffle-tiles";
const MOSAIC_TILES_KEY: &str = "screensaver-mosaic-tiles";
const PICASA_TRANSITION_KEY: &str = "screensaver-picasa-transition";
const DEFAULT_MOSAIC_TILES: usize = 6;
const DEFAULT_DURATION_SECONDS: u32 = 3;
const DEFAULT_TRANSITION_MS: u32 = 900;
const MAX_WALL_TILES: usize = 10_000;
/// Largest count with hand-placed layouts in print_rect(); beyond these the
/// prints are scattered over a computed grid so any tile count works.
const PICTURE_PILE_SLOTS: usize = 5;
const FLOATING_SLOTS: usize = 6;
/// Picture Pile / Floating Prints are painted with shadows every frame, so the
/// user-chosen tile count is capped (walls have no such cap).
const PRINT_MAX_SLOTS: usize = 64;
/// Flying Photos keeps a bounded field of prints in the air. Every print in
/// flight owns a live texture, so the count is capped more tightly than a
/// still wall.
const FLY_MAX_SLOTS: usize = 32;
const TRANSITION_KEY: &str = "screensaver-transition-ms";
const MOVEMENT_SPEED_KEY: &str = "screensaver-movement-speed";
const CAPTION_KEY: &str = "screensaver-captions";
const CLOCK_KEY: &str = "screensaver-clock";
const BACKGROUND_COLOUR_KEY: &str = "screensaver-background-colour";
/// The songs, as a JSON list of paths.
const MUSIC_KEY: &str = "screensaver-music";
const FOLLOW_MUSIC_KEY: &str = "screensaver-follow-music";
/// Honeycomb: all hexagons turn in a wave instead of one by one.
const WAVE_KEY: &str = "screensaver-honeycomb-wave";
const PREFETCH: usize = 3;
const HQ_PATIENCE: Duration = Duration::from_secs(3);

fn tile_count_setting_key(style: Style) -> String {
    format!("{MOSAIC_TILES_KEY}-{}", style.key())
}

/// Picasa-specific tile transitions; iPhoto always uses its cinematic fade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PicasaTransition {
    Flip,
    Crossfade,
    Cut,
}
impl PicasaTransition {
    fn from_saved(value: &str) -> Self {
        match value {
            "flip" => Self::Flip,
            "cut" => Self::Cut,
            _ => Self::Crossfade, // Existing screensavers retain old behaviour.
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Flip => "flip",
            Self::Crossfade => "crossfade",
            Self::Cut => "cut",
        }
    }
    #[cfg(test)]
    fn dropdown_index(self) -> u32 {
        match self {
            Self::Flip => 0,
            Self::Crossfade => 1,
            Self::Cut => 2,
        }
    }
    #[cfg(test)]
    fn from_dropdown(value: u32) -> Self {
        match value {
            0 => Self::Flip,
            2 => Self::Cut,
            _ => Self::Crossfade,
        }
    }
    /// A two-sided horizontal card turn, edge-on at midpoint.
    fn flip_width(self, progress: f64) -> f64 {
        if self != Self::Flip {
            return 1.0;
        }
        let eased = smootherstep(progress.clamp(0.0, 1.0));
        ((std::f64::consts::PI * eased).cos()).abs().max(0.025)
    }
}

#[derive(Clone, Debug)]
enum Source {
    All,
    Favorites,
    Selected(Vec<i64>),
    Album(i64),
    Folder(i64),
}
impl Source {
    fn key(&self) -> String {
        match self {
            Self::All => "all".into(),
            Self::Favorites => "favorites".into(),
            Self::Selected(_) => "selected".into(),
            Self::Album(id) => format!("album:{id}"),
            Self::Folder(id) => format!("folder:{id}"),
        }
    }
    fn photos(&self, connection: &Connection) -> anyhow::Result<Vec<db::Photo>> {
        let mut photos = self.photos_and_videos(connection)?;
        photos.retain(|photo| photo.clip_ms.is_none());
        Ok(photos)
    }
    fn photos_and_videos(&self, connection: &Connection) -> anyhow::Result<Vec<db::Photo>> {
        match self {
            Self::All => db::photos(connection, None, false, None),
            Self::Favorites => db::photos(connection, None, true, None),
            Self::Selected(ids) => ids
                .iter()
                .map(|id| db::photo(connection, *id))
                .collect::<anyhow::Result<Vec<_>>>()
                .map(|rows| {
                    rows.into_iter()
                        .flatten()
                        .filter(|photo| !photo.trashed)
                        .collect()
                }),
            Self::Album(id) => db::photos_in_album(connection, *id, None),
            Self::Folder(id) => db::photos(connection, Some(*id), false, None),
        }
    }
    /// The slides to show, in show order.
    fn slides(
        &self,
        connection: &Connection,
        exclude_portraits: bool,
        shuffled: bool,
    ) -> anyhow::Result<Vec<Slide>> {
        let mut photos = self.photos(connection)?;
        if exclude_portraits {
            photos.retain(|photo| {
                displayed_is_portrait(photo.width, photo.height, photo.rotation, &photo.edit_recipe)
                    != Some(true)
            });
        }
        if shuffled {
            shuffle(&mut photos);
        }
        Ok(photos.into_iter().map(Slide::from).collect())
    }
}

#[derive(Clone)]
struct Preferences {
    style: Style,
    source: String,
    seconds: u32,
    shuffle: bool,
    exclude_portraits: bool,
    shuffle_tiles: bool,
    mosaic_tiles: usize,
    picasa_transition: PicasaTransition,
    transition_ms: u32,
    movement_speed: f64,
    captions: bool,
    clock: bool,
    background_colour: Option<[u8; 3]>,
    music: Vec<PathBuf>,
    /// Photos change on the beat instead of every `seconds`.
    follow_music: bool,
    honeycomb_wave: bool,
}
impl Preferences {
    /// `own_style`: the active theme keeps a style of its own (Terminal);
    /// until it has one it starts from the other themes' style.
    fn load(connection: &Connection, own_style: bool) -> Self {
        let setting = |key| {
            db::setting(connection, key)
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        // First: the tile count below belongs to the style.
        let own = own_style.then(|| setting(TERMINAL_STYLE_KEY));
        let style = Style::from_saved(
            &own.filter(|own| !own.is_empty())
                .unwrap_or_else(|| setting(STYLE_KEY)),
        );
        Self {
            style,
            source: setting(SOURCE_KEY),
            seconds: setting(DURATION_KEY)
                .parse::<u32>()
                .unwrap_or(DEFAULT_DURATION_SECONDS)
                .clamp(3, 30),
            shuffle: setting(SHUFFLE_KEY) != "false",
            exclude_portraits: setting(EXCLUDE_PORTRAITS_KEY) == "true",
            shuffle_tiles: setting(SHUFFLE_TILES_KEY) != "false",
            mosaic_tiles: setting(&tile_count_setting_key(style))
                .parse::<usize>()
                .ok()
                .filter(|count| *count > 0)
                .or_else(|| {
                    setting(MOSAIC_TILES_KEY)
                        .parse::<usize>()
                        .ok()
                        .filter(|count| *count > 0)
                })
                .unwrap_or(style.default_tiles()),
            picasa_transition: PicasaTransition::from_saved(&setting(PICASA_TRANSITION_KEY)),
            transition_ms: setting(TRANSITION_KEY)
                .parse::<u32>()
                .unwrap_or(DEFAULT_TRANSITION_MS)
                .clamp(200, 3000),
            movement_speed: setting(MOVEMENT_SPEED_KEY)
                .parse::<f64>()
                .ok()
                .filter(|speed| speed.is_finite())
                .unwrap_or(1.0)
                .clamp(0.25, 3.0),
            captions: setting(CAPTION_KEY) == "true",
            clock: setting(CLOCK_KEY) == "true",
            background_colour: parse_background_colour(&setting(BACKGROUND_COLOUR_KEY)),
            music: serde_json::from_str(&setting(MUSIC_KEY)).unwrap_or_default(),
            follow_music: setting(FOLLOW_MUSIC_KEY) != "false",
            honeycomb_wave: setting(WAVE_KEY) == "true",
        }
    }
    fn save(&self, connection: &Connection, own_style: bool) {
        let style_key = if own_style {
            TERMINAL_STYLE_KEY
        } else {
            STYLE_KEY
        };
        if let Err(error) = db::set_setting(
            connection,
            &tile_count_setting_key(self.style),
            &self.mosaic_tiles.to_string(),
        ) {
            eprintln!("PIC screensaver: could not save per-style tile count: {error}");
        }
        for (key, value) in [
            (style_key, self.style.key().to_owned()),
            (SOURCE_KEY, self.source.clone()),
            (DURATION_KEY, self.seconds.to_string()),
            (SHUFFLE_KEY, self.shuffle.to_string()),
            (EXCLUDE_PORTRAITS_KEY, self.exclude_portraits.to_string()),
            (SHUFFLE_TILES_KEY, self.shuffle_tiles.to_string()),
            (MOSAIC_TILES_KEY, self.mosaic_tiles.to_string()),
            (
                PICASA_TRANSITION_KEY,
                self.picasa_transition.key().to_string(),
            ),
            (TRANSITION_KEY, self.transition_ms.to_string()),
            (
                MOVEMENT_SPEED_KEY,
                format!("{:.2}", self.movement_speed.clamp(0.25, 3.0)),
            ),
            (CAPTION_KEY, self.captions.to_string()),
            (CLOCK_KEY, self.clock.to_string()),
            (
                MUSIC_KEY,
                serde_json::to_string(&self.music).unwrap_or_default(),
            ),
            (FOLLOW_MUSIC_KEY, self.follow_music.to_string()),
            (WAVE_KEY, self.honeycomb_wave.to_string()),
            (
                BACKGROUND_COLOUR_KEY,
                self.background_colour
                    .map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"))
                    .unwrap_or_default(),
            ),
        ] {
            if let Err(error) = db::set_setting(connection, key, &value) {
                eprintln!("PIC screensaver: could not save {key}: {error}");
            }
        }
    }
}

fn parse_background_colour(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    Some([
        u8::from_str_radix(&hex[0..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..6], 16).ok()?,
    ])
}

fn default_background_colour(style: Style, widget: &gtk::Widget) -> [u8; 3] {
    match style.spec().background {
        Background::Colour(colour) => colour,
        Background::Theme => crate::coverflow::lookup_theme_color(widget, "theme_bg_color")
            .or_else(|| crate::coverflow::lookup_theme_color(widget, "window_bg_color"))
            .map(|colour| {
                [
                    (colour.red() * 255.0).round() as u8,
                    (colour.green() * 255.0).round() as u8,
                    (colour.blue() * 255.0).round() as u8,
                ]
            })
            .unwrap_or(if adw::StyleManager::default().is_dark() {
                [31, 31, 31]
            } else {
                [247, 247, 247]
            }),
    }
}

#[derive(Clone)]
struct Slide {
    path: String,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
    rotation: i32,
    edit_recipe: String,
    source_long_edge: u32,
    caption: String,
}
impl From<db::Photo> for Slide {
    fn from(photo: db::Photo) -> Self {
        let filename = crate::source::filename(&photo.path);
        let date = photo.taken_at.as_deref().unwrap_or_default();
        let date = date.get(..10).unwrap_or(date);
        let caption = if date.is_empty() {
            filename
        } else {
            format!("{filename}  ·  {date}")
        };
        Self {
            source_long_edge: photo.long_edge(),
            path: photo.path,
            mtime: photo.mtime,
            size_bytes: photo.size_bytes,
            rotation: photo.rotation,
            edit_recipe: photo.edit_recipe,
            caption,
        }
    }
}

/// Classify the edited image as the viewer presents it. Unknown metadata is
/// checked again after decode so it cannot put a portrait on screen.
fn displayed_is_portrait(
    width: Option<i64>,
    height: Option<i64>,
    rotation: i32,
    recipe: &str,
) -> Option<bool> {
    let mut width = u32::try_from(width?).ok().filter(|value| *value > 0)?;
    let mut height = u32::try_from(height?).ok().filter(|value| *value > 0)?;
    if rotation.rem_euclid(180) == 90 {
        std::mem::swap(&mut width, &mut height);
    }
    let recipe = edit::EditRecipe::decode(recipe);
    let (width, height) = edit::render::estimated_output_dimensions(width, height, &recipe);
    Some(height > width)
}

fn accept_orientation(pixels: Pixels, exclude_portraits: bool) -> Option<Pixels> {
    if exclude_portraits && pixels.height > pixels.width {
        None
    } else {
        Some(pixels)
    }
}

/// Read local time only when the displayed minute changes. The overlay is
/// updated from the GTK frame clock, with no extra GLib timer or network I/O.
fn local_clock_text() -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|date| date.format("%H:%M").ok())
        .map(|text| text.to_string())
        .unwrap_or_else(|| "--:--".to_string())
}

fn random_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
}
fn shuffle<T>(items: &mut [T]) {
    let mut seed = random_seed() | 1;
    for i in (1..items.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        items.swap(i, (seed as usize) % (i + 1));
    }
}

fn option_cell(label: &str, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let cell = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let title = gtk::Label::new(Some(label));
    title.set_xalign(0.0);
    title.set_hexpand(true);
    control.set_halign(gtk::Align::End);
    control.set_hexpand(false);
    cell.append(&title);
    cell.append(control);
    cell
}

fn inspector_group(title: &str) -> (gtk::Box, gtk::Box) {
    let group = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let heading = gtk::Label::new(Some(title));
    heading.set_xalign(0.0);
    heading.add_css_class("caption");
    heading.add_css_class("dim-label");
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.add_css_class("card");
    group.append(&heading);
    group.append(&card);
    (group, card)
}

fn relayout_inspector_group(card: &gtk::Box, rows: &[gtk::Widget], visible: &[bool]) -> bool {
    while let Some(child) = card.first_child() {
        card.remove(&child);
    }
    let mut shown = 0;
    for (row, show) in rows.iter().zip(visible.iter().copied()) {
        row.set_visible(show);
        if show {
            if shown > 0 {
                let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
                separator.add_css_class("screensaver-inspector-separator");
                card.append(&separator);
            }
            row.set_margin_start(10);
            row.set_margin_end(10);
            row.set_margin_top(3);
            row.set_margin_bottom(3);
            card.append(row);
            shown += 1;
        }
    }
    shown > 0
}

fn option_flags(style: Style) -> [bool; 7] {
    let multi = !style.single_photo() && style != Style::MatrixRain;
    [
        !style.single_photo() && style != Style::Flying,
        style != Style::MatrixRain,
        style == Style::PhotoDrift,
        multi,
        style.uses_photos(),
        multi,
        style.uses_photos(),
    ]
}

fn transition_picker(initial: PicasaTransition) -> (gtk::Box, Rc<Cell<PicasaTransition>>) {
    let selected = Rc::new(Cell::new(initial));
    let group = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    group.add_css_class("linked");
    let choices = [
        (PicasaTransition::Flip, "Flip"),
        (PicasaTransition::Crossfade, "Fade"),
        (PicasaTransition::Cut, "Cut"),
    ];
    let buttons: Rc<RefCell<Vec<(PicasaTransition, gtk::ToggleButton)>>> =
        Rc::new(RefCell::new(Vec::new()));
    for (mode, label) in choices {
        let button = gtk::ToggleButton::with_label(label);
        button.set_active(mode == initial);
        let selected = Rc::clone(&selected);
        let buttons_for_click = Rc::clone(&buttons);
        button.connect_clicked(move |_| {
            selected.set(mode);
            for (candidate, button) in buttons_for_click.borrow().iter() {
                button.set_active(*candidate == mode);
            }
        });
        buttons.borrow_mut().push((mode, button.clone()));
        group.append(&button);
    }
    (group, selected)
}

/// Draw compact picker icons and wider detail previews with the same palette.
fn style_preview(style: Style, width: i32, height: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(width);
    area.set_content_height(height);
    area.set_hexpand(true);
    area.set_vexpand(true);
    area.set_draw_func(move |_, cr, aw, ah| {
        let wide = width > 100;
        let w = if wide { 100.0 } else { 66.0 };
        let h = 42.0;
        let scale = (aw as f64 / w).min(ah as f64 / h);
        let _ = cr.save();
        cr.set_source_rgb(0.10, 0.14, 0.18);
        let _ = cr.paint();
        cr.translate((aw as f64 - w * scale) / 2.0, (ah as f64 - h * scale) / 2.0);
        cr.scale(scale, scale);
        let photo = |x: f64, y: f64, pw: f64, ph: f64, angle: f64, tint: usize, alpha: f64| {
            let skies = [
                (0.48, 0.65, 0.68),
                (0.68, 0.58, 0.51),
                (0.55, 0.62, 0.55),
                (0.55, 0.57, 0.68),
            ];
            let hills = [
                (0.24, 0.39, 0.39),
                (0.43, 0.36, 0.33),
                (0.31, 0.42, 0.35),
                (0.34, 0.36, 0.46),
            ];
            let (sr, sg, sb) = skies[tint % 4];
            let (hr, hg, hb) = hills[tint % 4];
            let _ = cr.save();
            cr.translate(x + pw / 2.0, y + ph / 2.0);
            cr.rotate(angle);
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.25 * alpha);
            cr.rectangle(-pw / 2.0 + 0.8, -ph / 2.0 + 1.2, pw, ph);
            let _ = cr.fill();
            cr.set_source_rgba(0.75, 0.76, 0.72, alpha);
            cr.rectangle(-pw / 2.0, -ph / 2.0, pw, ph);
            let _ = cr.fill();
            cr.rectangle(-pw / 2.0 + 0.6, -ph / 2.0 + 0.6, pw - 1.2, ph - 1.2);
            cr.clip();
            cr.set_source_rgba(sr, sg, sb, alpha);
            let _ = cr.paint();
            cr.set_source_rgba(hr, hg, hb, alpha);
            cr.move_to(-pw / 2.0, ph * 0.25);
            cr.line_to(-pw * 0.12, -ph * 0.06);
            cr.line_to(pw * 0.12, ph * 0.13);
            cr.line_to(pw * 0.32, -ph * 0.1);
            cr.line_to(pw / 2.0, ph * 0.1);
            cr.line_to(pw / 2.0, ph / 2.0);
            cr.line_to(-pw / 2.0, ph / 2.0);
            cr.close_path();
            let _ = cr.fill();
            cr.set_source_rgba(0.89, 0.80, 0.64, 0.8 * alpha);
            cr.arc(
                pw * 0.23,
                -ph * 0.22,
                ph * 0.065,
                0.0,
                std::f64::consts::TAU,
            );
            let _ = cr.fill();
            let _ = cr.restore();
        };
        let cx = w / 2.0;
        match style {
            Style::Mosaic => {
                let size = if wide { 11.0 } else { 10.0 };
                for row in 0..3 {
                    for col in 0..5 {
                        photo(
                            cx - 2.5 * size + col as f64 * size,
                            5.0 + row as f64 * size,
                            size - 1.0,
                            size - 1.0,
                            0.0,
                            row * 5 + col,
                            1.0,
                        );
                    }
                }
            }
            Style::Grid => {
                let pw = if wide { 22.0 } else { 18.0 };
                for row in 0..2 {
                    for col in 0..3 {
                        photo(
                            cx - 1.5 * pw + col as f64 * pw,
                            4.0 + row as f64 * 17.0,
                            pw - 0.8,
                            16.2,
                            0.0,
                            row * 3 + col,
                            1.0,
                        );
                    }
                }
            }
            Style::Honeycomb => {
                // Seven hexagons, one of them turning.
                let pw = if wide { 15.0 } else { 13.0 };
                let ph = pw * 1.1547;
                for (index, (row, column)) in [
                    (0, -0.5),
                    (0, 0.5),
                    (1, -1.0),
                    (1, 0.0),
                    (1, 1.0),
                    (2, -0.5),
                    (2, 0.5),
                ]
                .into_iter()
                .enumerate()
                {
                    let (x, y) = (cx + column * pw, 21.0 + (row as f64 - 1.0) * pw * 0.866);
                    let _ = cr.save();
                    cr.translate(x, y);
                    if index == 4 {
                        cr.scale(0.55, 1.0);
                    }
                    for corner in 0..6 {
                        let turn = f64::from(corner) * std::f64::consts::FRAC_PI_3;
                        cr.line_to(turn.sin() * ph * 0.47, turn.cos() * ph * 0.47);
                    }
                    cr.close_path();
                    cr.clip();
                    let (w, h) = (pw + 2.0, ph + 2.0);
                    photo(-w / 2.0, -h / 2.0, w, h, 0.0, index, 1.0);
                    let _ = cr.restore();
                }
            }
            Style::PicturePile => {
                for (x, y, a, i) in [
                    (-25.0, 8.0, -0.16, 0),
                    (-12.0, 6.0, 0.12, 1),
                    (1.0, 9.0, -0.08, 2),
                ] {
                    photo(cx + x, y, 25.0, 23.0, a, i, 1.0);
                }
            }
            Style::Floating => {
                for (x, y, a, i) in [
                    (-28.0, 4.0, -0.09, 0),
                    (4.0, 4.0, 0.08, 1),
                    (-27.0, 23.0, 0.08, 2),
                    (5.0, 23.0, -0.08, 3),
                ] {
                    photo(cx + x, y, 23.0, 15.0, a, i, 1.0);
                }
            }
            Style::IPhoto => {
                photo(cx - 29.0, 3.0, 58.0, 36.0, 0.0, 0, 1.0);
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.8);
                cr.set_line_width(0.6);
                cr.rectangle(cx - 19.0, 9.0, 38.0, 23.0);
                let _ = cr.stroke();
            }
            Style::Fade => {
                photo(cx - 30.0, 4.0, 48.0, 30.0, 0.0, 1, 0.75);
                photo(cx - 18.0, 8.0, 48.0, 30.0, 0.0, 0, 0.82);
            }
            Style::CoverFlow => {
                photo(cx - 29.0, 10.0, 18.0, 22.0, -0.10, 2, 0.8);
                photo(cx + 11.0, 10.0, 18.0, 22.0, 0.10, 1, 0.8);
                photo(cx - 14.0, 5.0, 28.0, 30.0, 0.0, 0, 1.0);
            }
            Style::Flying => {
                cr.set_source_rgba(0.8, 0.85, 0.85, 0.18);
                cr.set_line_width(0.4);
                for (x, y) in [(-28.0, -16.0), (28.0, -16.0), (-28.0, 16.0), (28.0, 16.0)] {
                    cr.move_to(cx, 21.0);
                    cr.line_to(cx + x, 21.0 + y);
                    let _ = cr.stroke();
                }
                photo(cx - 2.0, 19.0, 4.0, 3.0, 0.0, 2, 1.0);
                photo(cx - 25.0, 7.0, 12.0, 9.0, -0.08, 0, 1.0);
                photo(cx + 5.0, 22.0, 23.0, 15.0, 0.08, 1, 1.0);
            }
            Style::PhotoDrift => {
                for (x, y, pw, ph, a, i) in [
                    (-29.0, 5.0, 14.0, 10.0, -0.08, 0),
                    (-12.0, 16.0, 20.0, 14.0, 0.06, 1),
                    (14.0, 5.0, 12.0, 9.0, 0.08, 2),
                    (10.0, 25.0, 18.0, 12.0, -0.05, 3),
                ] {
                    photo(cx + x, y, pw, ph, a, i, 1.0);
                }
            }
            Style::Surprise => {
                photo(cx - 28.0, 5.0, 23.0, 15.0, 0.0, 0, 1.0);
                photo(cx - 28.0, 23.0, 23.0, 14.0, 0.0, 1, 1.0);
                photo(cx + 1.0, 8.0, 26.0, 26.0, 0.12, 2, 1.0);
            }
            Style::MatrixRain | Style::MatrixKenBurns => {
                cr.set_source_rgb(0.0, 0.025, 0.008);
                cr.rectangle(0.0, 0.0, w, h);
                let _ = cr.fill();
                for col in 0..(w as usize / 4) {
                    for row in 0..7 {
                        let v = ((col * 7 + row * 11) % 9) as f64 / 9.0;
                        cr.set_source_rgba(0.08, 0.8, 0.28, 0.15 + v * 0.6);
                        cr.rectangle(col as f64 * 4.0 + 1.0, row as f64 * 6.0 + 1.0, 1.0, 2.5);
                        let _ = cr.fill();
                    }
                }
                if style == Style::MatrixKenBurns {
                    cr.set_source_rgba(0.4, 1.0, 0.6, 0.8);
                    cr.set_line_width(0.6);
                    cr.rectangle(cx - 22.0, 8.0, 44.0, 26.0);
                    let _ = cr.stroke();
                }
            }
        }
        let _ = cr.restore();
    });
    area
}

/// Equal-width columns that keep all thirteen style tiles in three rows.
const PICKER_COLUMNS: usize = 5;
fn style_picker(
    initial: Style,
    on_change: impl Fn(Style) + 'static,
) -> (gtk::Grid, Rc<Cell<Style>>) {
    let chosen = Rc::new(Cell::new(initial));
    let cards = gtk::Grid::new();
    cards.set_column_homogeneous(true);
    cards.set_row_spacing(6);
    cards.set_column_spacing(6);
    let buttons: Rc<RefCell<Vec<(Style, gtk::ToggleButton)>>> = Rc::new(RefCell::new(Vec::new()));
    let on_change: Rc<dyn Fn(Style)> = Rc::new(on_change);
    for (index, candidate) in Style::CHOICES.into_iter().enumerate() {
        let card = gtk::ToggleButton::new();
        card.set_hexpand(true);
        card.set_size_request(82, 70);
        card.set_active(candidate == initial);
        card.set_tooltip_text(Some(candidate.subtitle()));
        card.add_css_class("screensaver-style-tile");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 2);
        content.set_halign(gtk::Align::Center);
        content.append(&style_preview(candidate, 46, 28));
        let label = candidate.label();
        let tile_label = match label.split_once(' ') {
            Some((first, rest)) => format!("{first}\n{rest}"),
            None => label.to_owned(),
        };
        let title = gtk::Label::new(Some(&tile_label));
        title.set_justify(gtk::Justification::Center);
        title.add_css_class("caption");
        content.append(&title);
        card.set_child(Some(&content));
        buttons.borrow_mut().push((candidate, card.clone()));
        let buttons_for_click = Rc::clone(&buttons);
        let chosen = Rc::clone(&chosen);
        let on_change = Rc::clone(&on_change);
        card.connect_clicked(move |_| {
            chosen.set(candidate);
            for (style, button) in buttons_for_click.borrow().iter() {
                button.set_active(*style == candidate);
            }
            on_change(candidate);
        });
        let (column, row) = (index % PICKER_COLUMNS, index / PICKER_COLUMNS);
        cards.attach(&card, column as i32, row as i32, 1, 1);
    }
    (cards, chosen)
}

/// Ask for songs; `chosen` is not called when the user thinks better of it.
fn choose_songs(parent: Option<&gtk::Window>, chosen: impl FnOnce(Vec<PathBuf>) + 'static) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Music"));
    for suffix in soundtrack::FILE_TYPES {
        filter.add_suffix(suffix);
    }
    let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title("Choose Songs")
        .accept_label("Choose")
        .filters(&filters)
        .modal(true)
        .build();
    if let Some(folder) = glib::user_special_dir(glib::UserDirectory::Music) {
        dialog.set_initial_folder(Some(&gtk::gio::File::for_path(folder)));
    }
    dialog.open_multiple(parent, None::<&gtk::gio::Cancellable>, move |files| {
        let Ok(files) = files else {
            return;
        };
        let mut songs: Vec<PathBuf> = (0..files.n_items())
            .filter_map(|index| files.item(index).and_downcast::<gtk::gio::File>())
            .filter_map(|file| file.path())
            .collect();
        // The chooser has no order of its own; names like "1 Arrival" do,
        // and "10" comes after "2".
        songs.sort_by_cached_key(|song| {
            glib::FilenameCollationKey::from(song.to_string_lossy().as_ref())
        });
        if !songs.is_empty() {
            chosen(songs);
        }
    });
}

/// Opens the settings/launch dialog without changing PIC's current viewer.
pub fn open(
    parent: &adw::ApplicationWindow,
    connection: Rc<RefCell<Connection>>,
    selected_ids: Vec<i64>,
    // The active theme asks the screensaver to remember a style of its own
    // (theme header `features: own-screensaver-style`; Terminal).
    own_style: bool,
) {
    let terminal = own_style;
    let current = Preferences::load(&connection.borrow(), terminal);
    let mut sources = vec![
        ("All Photos".to_owned(), Source::All),
        ("Favourites".to_owned(), Source::Favorites),
    ];
    if !selected_ids.is_empty() {
        sources.insert(
            0,
            (
                format!("Selected Photos ({})", selected_ids.len()),
                Source::Selected(selected_ids),
            ),
        );
    }
    if let Ok(albums) = db::album_list(&connection.borrow(), None) {
        sources.extend(
            albums
                .into_iter()
                .map(|album| (format!("Album · {}", album.name), Source::Album(album.id))),
        );
    }
    if let Ok(folders) = db::folders(&connection.borrow()) {
        sources.extend(folders.into_iter().map(|folder| {
            (
                format!("Folder · {}", folder.name),
                Source::Folder(folder.id),
            )
        }));
    }

    let dialog = gtk::Window::builder()
        .title("PIC Screensaver")
        .default_width(920)
        .default_height(600)
        .resizable(false)
        .modal(true)
        .transient_for(parent)
        .build();
    dialog.add_css_class("screensaver-settings-window");
    let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    body.set_margin_top(16);
    body.set_margin_bottom(16);
    body.set_margin_start(16);
    body.set_margin_end(16);

    let heading = gtk::Label::new(Some("Screensaver"));
    heading.add_css_class("title-2");
    heading.add_css_class("screensaver-dialog-heading");
    heading.set_xalign(0.0);
    body.append(&heading);

    let source_names: Vec<String> = sources.iter().map(|(name, _)| name.clone()).collect();
    let names: Vec<&str> = source_names.iter().map(String::as_str).collect();
    let source = gtk::DropDown::from_strings(&names);
    // Explicit selections default to precisely those images.
    let selected = if matches!(
        sources.first().map(|(_, kind)| kind),
        Some(Source::Selected(_))
    ) {
        0
    } else {
        sources
            .iter()
            .position(|(_, kind)| kind.key() == current.source)
            .unwrap_or(0)
    };
    source.set_selected(selected as u32);

    let interval_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 3.0, 30.0, 1.0);
    interval_scale.set_value(current.seconds as f64);
    interval_scale.set_digits(0);
    interval_scale.set_draw_value(false);
    interval_scale.add_mark(
        DEFAULT_DURATION_SECONDS as f64,
        gtk::PositionType::Bottom,
        None,
    );
    interval_scale.set_hexpand(true);
    interval_scale.set_width_request(110);
    let interval_value = gtk::Label::new(None);
    interval_value.set_width_chars(4);
    interval_value.add_css_class("dim-label");
    let interval_control = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    interval_control.append(&interval_scale);
    interval_control.append(&interval_value);
    let source_row = option_cell("Photos", &source);
    let interval_row = option_cell("Change every", &interval_control);

    let (transition_control, transition_selected) = transition_picker(current.picasa_transition);
    transition_control.set_tooltip_text(Some("Tile transition style"));
    let transition_row = option_cell("Transition", &transition_control);

    let transition_time = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.2, 3.0, 0.1);
    transition_time.set_value(current.transition_ms as f64 / 1000.0);
    transition_time.set_digits(1);
    transition_time.set_draw_value(false);
    transition_time.add_mark(
        DEFAULT_TRANSITION_MS as f64 / 1000.0,
        gtk::PositionType::Bottom,
        None,
    );
    transition_time.set_width_request(110);
    let transition_time_value = gtk::Label::new(None);
    transition_time_value.set_width_chars(5);
    transition_time_value.add_css_class("dim-label");
    let transition_time_control = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    transition_time_control.append(&transition_time);
    transition_time_control.append(&transition_time_value);
    let animation_time = option_cell("Duration", &transition_time_control);

    let movement_speed = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.25, 3.0, 0.25);
    movement_speed.set_value(current.movement_speed);
    movement_speed.set_digits(2);
    movement_speed.set_draw_value(false);
    movement_speed.add_mark(1.0, gtk::PositionType::Bottom, None);
    movement_speed.set_width_request(110);
    let movement_speed_value = gtk::Label::new(None);
    movement_speed_value.set_width_chars(5);
    movement_speed_value.add_css_class("dim-label");
    let movement_control = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    movement_control.append(&movement_speed);
    movement_control.append(&movement_speed_value);
    let movement_row = option_cell("Speed", &movement_control);

    let mosaic_tiles = gtk::Scale::with_range(
        gtk::Orientation::Horizontal,
        1.0,
        MAX_WALL_TILES as f64,
        1.0,
    );
    mosaic_tiles.set_value(current.mosaic_tiles as f64);
    mosaic_tiles.set_digits(0);
    mosaic_tiles.set_draw_value(false);
    mosaic_tiles.set_width_request(94);
    let mosaic_tiles_value = gtk::SpinButton::new(Some(&mosaic_tiles.adjustment()), 1.0, 0);
    mosaic_tiles_value.set_width_chars(5);
    mosaic_tiles_value.set_tooltip_text(Some("Tile count"));
    let tiles_control = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    tiles_control.append(&mosaic_tiles);
    tiles_control.append(&mosaic_tiles_value);
    let tiles_row = option_cell("Tiles", &tiles_control);
    let mut saved_tile_counts = HashMap::new();
    for style in Style::CHOICES {
        let saved = db::setting(&connection.borrow(), &tile_count_setting_key(style))
            .ok()
            .flatten()
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|count| *count > 0)
            .or_else(|| (style == current.style).then_some(current.mosaic_tiles))
            .unwrap_or(style.default_tiles());
        saved_tile_counts.insert(style, saved);
    }
    let tile_counts = Rc::new(RefCell::new(saved_tile_counts));
    mosaic_tiles.set_tooltip_text(Some(
        "Mosaic and Changing Grid support 10,000 tiles. Photos may repeat.",
    ));

    let captions_switch = gtk::Switch::new();
    captions_switch.set_active(current.captions);
    captions_switch.set_tooltip_text(Some("Filename and date"));
    let captions_row = option_cell("Captions", &captions_switch);
    let clock_switch = gtk::Switch::new();
    clock_switch.set_active(current.clock);
    clock_switch.set_tooltip_text(Some("Local time"));
    let clock_row = option_cell("Clock", &clock_switch);
    let background_colour = Rc::new(Cell::new(current.background_colour));
    let colour_style = Rc::new(Cell::new(current.style));
    let colour_button = gtk::Button::from_icon_name("color-select-symbolic");
    colour_button.add_css_class("screensaver-background-swatch");
    let control_size = gtk::SizeGroup::new(gtk::SizeGroupMode::Both);
    control_size.add_widget(&clock_switch);
    control_size.add_widget(&colour_button);
    colour_button.set_cursor_from_name(Some("pointer"));
    colour_button.set_tooltip_text(Some("Background colour"));
    let colour_css = gtk::CssProvider::new();
    #[allow(deprecated)]
    colour_button
        .style_context()
        .add_provider(&colour_css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
    let update_colour_swatch: Rc<dyn Fn()> = {
        let selected = Rc::clone(&background_colour);
        let style = Rc::clone(&colour_style);
        let button = colour_button.clone();
        Rc::new(move || {
            let [r, g, b] = selected
                .get()
                .unwrap_or_else(|| default_background_colour(style.get(), button.upcast_ref()));
            let ink = if 299 * r as u32 + 587 * g as u32 + 114 * b as u32 >= 128_000 {
                "#111111"
            } else {
                "#ffffff"
            };
            colour_css.load_from_string(&format!("button.screensaver-background-swatch {{ background-color: #{r:02x}{g:02x}{b:02x}; color: {ink}; }}"));
        })
    };
    let background_row = option_cell("Background colour", &colour_button);
    {
        let background_colour = Rc::clone(&background_colour);
        let colour_style = Rc::clone(&colour_style);
        let update_colour_swatch = Rc::clone(&update_colour_swatch);
        let dialog = dialog.downgrade();
        colour_button.connect_clicked(move |_| {
            let Some(parent) = dialog.upgrade() else {
                return;
            };
            let [r, g, b] = background_colour.get().unwrap_or_else(|| {
                default_background_colour(colour_style.get(), parent.upcast_ref())
            });
            let initial =
                gtk::gdk::RGBA::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0);
            let selected = Rc::clone(&background_colour);
            let update_colour_swatch = Rc::clone(&update_colour_swatch);
            let chooser = gtk::ColorDialog::new();
            chooser.set_with_alpha(false);
            chooser.choose_rgba(
                Some(&parent),
                Some(&initial),
                None::<&gtk::gio::Cancellable>,
                move |result| {
                    if let Ok(color) = result {
                        selected.set(Some([
                            (color.red() * 255.0).round() as u8,
                            (color.green() * 255.0).round() as u8,
                            (color.blue() * 255.0).round() as u8,
                        ]));
                        update_colour_swatch();
                    }
                },
            );
        });
    }
    let shuffle_photos_switch = gtk::Switch::new();
    shuffle_photos_switch.set_active(current.shuffle);
    let shuffle_photos_row = option_cell("Shuffle photos", &shuffle_photos_switch);
    let shuffle_tiles_switch = gtk::Switch::new();
    shuffle_tiles_switch.set_active(current.shuffle_tiles);
    shuffle_tiles_switch.set_tooltip_text(Some("Shuffle tiles"));
    let shuffle_tiles_row = option_cell("Shuffle tiles", &shuffle_tiles_switch);
    let exclude_portraits_switch = gtk::Switch::new();
    exclude_portraits_switch.set_active(current.exclude_portraits);
    exclude_portraits_switch.set_tooltip_text(Some(
        "Skip vertical photos after edits",
    ));
    let exclude_portraits_row = option_cell("Skip portraits", &exclude_portraits_switch);

    let music = Rc::new(RefCell::new(current.music.clone()));
    let music_name = gtk::Label::new(None);
    music_name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    music_name.set_max_width_chars(16);
    let music_button = gtk::Button::new();
    music_button.set_child(Some(&music_name));
    let no_music = gtk::Button::from_icon_name("edit-clear-symbolic");
    no_music.add_css_class("flat");
    no_music.set_tooltip_text(Some("No music"));
    let music_control = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    music_control.append(&no_music);
    music_control.append(&music_button);
    let music_row = option_cell("Songs", &music_control);
    let follow_switch = gtk::Switch::new();
    follow_switch.set_active(current.follow_music);
    follow_switch.set_tooltip_text(Some(
        "Photos change on the beat: faster in lively parts, slower in calm ones",
    ));
    let follow_row = option_cell("Follow the music", &follow_switch);

    let wave_switch = gtk::Switch::new();
    wave_switch.set_active(current.honeycomb_wave);
    wave_switch.set_tooltip_text(Some(
        "All hexagons turn in a wave, from the top right of the screen to the bottom left",
    ));
    let wave_row = option_cell("Flow from top right", &wave_switch);

    let (source_group, source_card) = inspector_group("Source");
    let (music_group, music_card) = inspector_group("Music");
    relayout_inspector_group(
        &music_card,
        &[music_row.upcast(), follow_row.clone().upcast()],
        &[true, true],
    );
    let (animation_group, animation_card) = inspector_group("Animation");
    let (display_group, display_card) = inspector_group("Display");
    let source_rows = vec![source_row.clone().upcast(), interval_row.clone().upcast()];
    let animation_rows = vec![
        transition_row.clone().upcast(),
        animation_time.clone().upcast(),
        movement_row.clone().upcast(),
        tiles_row.clone().upcast(),
        wave_row.upcast(),
    ];
    let display_rows = vec![
        captions_row.clone().upcast(),
        clock_row.clone().upcast(),
        shuffle_photos_row.clone().upcast(),
        shuffle_tiles_row.clone().upcast(),
        exclude_portraits_row.clone().upcast(),
        background_row.clone().upcast(),
    ];
    let source_card_for_layout = source_card.clone();
    let source_group_for_layout = source_group.clone();
    let animation_card_for_layout = animation_card.clone();
    let animation_group_for_layout = animation_group.clone();
    let display_card_for_layout = display_card.clone();
    let display_group_for_layout = display_group.clone();
    let source_rows_for_layout = source_rows.clone();
    let animation_rows_for_layout = animation_rows.clone();
    let display_rows_for_layout = display_rows.clone();
    // A wave changes all hexagons, in an order of its own: no one photo to
    // name, and nothing to shuffle.
    let in_waves = {
        let rows = [captions_row.clone(), shuffle_tiles_row.clone()];
        move |waves: bool| rows.iter().for_each(|row| row.set_sensitive(!waves))
    };
    {
        let in_waves = in_waves.clone();
        wave_switch.connect_active_notify(move |switch| in_waves(switch.is_active()));
    }
    let wave_switch_for_layout = wave_switch.clone();
    let relayout: Rc<dyn Fn(Style)> = Rc::new(move |style| {
        in_waves(style == Style::Honeycomb && wave_switch_for_layout.is_active());
        let flags = option_flags(style);
        let has_photos = style.uses_photos();
        let source_visible = relayout_inspector_group(
            &source_card_for_layout,
            &source_rows_for_layout,
            &[has_photos, has_photos],
        );
        source_group_for_layout.set_visible(source_visible);
        let animation_visible = relayout_inspector_group(
            &animation_card_for_layout,
            &animation_rows_for_layout,
            &[
                flags[0],
                flags[1],
                flags[2],
                flags[3],
                style == Style::Honeycomb,
            ],
        );
        animation_group_for_layout.set_visible(animation_visible);
        let display_visible = relayout_inspector_group(
            &display_card_for_layout,
            &display_rows_for_layout,
            &[has_photos, true, flags[4], flags[5], flags[6], true],
        );
        display_group_for_layout.set_visible(display_visible);
    });

    let preview_frame = gtk::Frame::new(None);
    preview_frame.add_css_class("card");
    preview_frame.set_hexpand(true);
    let preview = gtk::Box::new(gtk::Orientation::Vertical, 0);
    preview.set_hexpand(true);
    preview.set_vexpand(true);
    preview.append(&style_preview(current.style, 520, 230));
    preview_frame.set_child(Some(&preview));
    let selected_title = gtk::Label::new(Some(current.style.label()));
    selected_title.add_css_class("title-3");
    selected_title.set_xalign(0.0);
    let selected_subtitle = gtk::Label::new(Some(current.style.subtitle()));
    selected_subtitle.add_css_class("dim-label");
    selected_subtitle.set_xalign(0.0);

    let style_heading = gtk::Label::new(Some("Styles"));
    style_heading.set_xalign(0.0);
    style_heading.add_css_class("caption");
    style_heading.add_css_class("dim-label");
    let gallery = gtk::Box::new(gtk::Orientation::Vertical, 5);
    gallery.append(&style_heading);

    let visual_column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    visual_column.set_hexpand(true);
    visual_column.append(&preview_frame);
    visual_column.append(&selected_title);
    visual_column.append(&selected_subtitle);
    visual_column.append(&gallery);
    let inspector = gtk::Box::new(gtk::Orientation::Vertical, 9);
    inspector.set_width_request(300);
    inspector.append(&source_group);
    inspector.append(&music_group);
    inspector.append(&animation_group);
    inspector.append(&display_group);

    let main_row = gtk::Box::new(gtk::Orientation::Horizontal, 18);
    main_row.set_vexpand(true);
    main_row.append(&visual_column);
    main_row.append(&inspector);
    body.append(&main_row);

    let preview_for_style = preview.clone();
    let title_for_style = selected_title.clone();
    let subtitle_for_style = selected_subtitle.clone();
    let relayout_for_style = Rc::clone(&relayout);
    let tiles_for_style = mosaic_tiles.clone();
    let active_tile_style = Rc::new(Cell::new(current.style));
    let active_tile_style_for_update = Rc::clone(&active_tile_style);
    let tile_counts_for_update = Rc::clone(&tile_counts);
    let update_style: Rc<dyn Fn(Style)> = Rc::new(move |style| {
        let previous_style = active_tile_style_for_update.get();
        let style_changed = previous_style != style;
        if style_changed {
            tile_counts_for_update.borrow_mut().insert(
                previous_style,
                tiles_for_style.value().round().max(1.0) as usize,
            );
        }
        let limit = style.spec().stage.tile_limit();
        tiles_for_style.set_range(1.0, limit as f64);
        tiles_for_style.clear_marks();
        tiles_for_style.add_mark(
            style.default_tiles() as f64,
            gtk::PositionType::Bottom,
            None,
        );
        if style_changed {
            let count = tile_counts_for_update
                .borrow()
                .get(&style)
                .copied()
                .unwrap_or(style.default_tiles())
                .min(limit);
            tiles_for_style.set_value(count as f64);
            active_tile_style_for_update.set(style);
        }
        colour_style.set(style);
        update_colour_swatch();
        if let Some(old) = preview_for_style.first_child() {
            preview_for_style.remove(&old);
        }
        preview_for_style.append(&style_preview(style, 520, 230));
        title_for_style.set_text(style.label());
        subtitle_for_style.set_text(
            if style.playable(crate::coverflow::is_supported) == style {
                style.subtitle()
            } else {
                "Needs OpenGL 3.2. This computer plays Fullscreen Fade instead."
            },
        );
        relayout_for_style(style);
    });
    let update_for_picker = Rc::clone(&update_style);
    let (style_picker, style_selected) =
        style_picker(current.style, move |style| update_for_picker(style));
    gallery.append(&style_picker);
    update_style(current.style);

    let notice = gtk::Label::new(None);
    notice.set_visible(false);
    notice.set_wrap(true);
    notice.set_xalign(0.0);
    notice.add_css_class("dim-label");
    body.append(&notice);

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer.set_margin_top(6);
    let summary = gtk::Label::new(None);
    summary.set_xalign(0.0);
    summary.set_hexpand(true);
    summary.add_css_class("dim-label");
    let cancel = gtk::Button::with_label("Cancel");
    let reset = gtk::Button::with_label("Reset");
    let start = gtk::Button::with_label("Start");
    start.add_css_class("suggested-action");
    footer.append(&summary);
    footer.append(&cancel);
    footer.append(&reset);
    footer.append(&start);
    body.append(&footer);
    dialog.set_child(Some(&body));
    let update_summary = {
        let summary = summary.clone();
        let source_names = source_names.clone();
        let source = source.clone();
        let interval_scale = interval_scale.clone();
        let music = Rc::clone(&music);
        let follow_switch = follow_switch.clone();
        let (music_button, no_music) = (music_button.clone(), no_music.clone());
        Rc::new(move || {
            let songs = music.borrow();
            music_name.set_text(&match songs.as_slice() {
                [] => "Choose…".to_owned(),
                [song] => song
                    .file_stem()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                songs => format!("{} songs", songs.len()),
            });
            let names = songs.iter().filter_map(|song| song.file_name());
            let names: Vec<_> = names.map(|name| name.to_string_lossy()).collect();
            music_button.set_tooltip_text(Some(&if names.is_empty() {
                "Choose one or more songs".to_owned()
            } else {
                names.join("\n")
            }));
            no_music.set_visible(!songs.is_empty());
            follow_row.set_sensitive(!songs.is_empty());
            let follows = !songs.is_empty() && follow_switch.is_active();
            interval_row.set_sensitive(!follows);
            let source_name = source_names
                .get(source.selected() as usize)
                .map(String::as_str)
                .unwrap_or("Photos");
            let interval = interval_scale.value().round() as u32;
            summary.set_text(&if follows {
                format!("{source_name} · on the beat")
            } else {
                format!("{source_name} · every {interval} s")
            });
        }) as Rc<dyn Fn()>
    };
    update_summary();
    {
        let update = Rc::clone(&update_summary);
        follow_switch.connect_active_notify(move |_| update());
        let (songs, update) = (Rc::clone(&music), Rc::clone(&update_summary));
        no_music.connect_clicked(move |_| {
            songs.borrow_mut().clear();
            update();
        });
        let (songs, update) = (Rc::clone(&music), Rc::clone(&update_summary));
        let window = dialog.downgrade();
        music_button.connect_clicked(move |_| {
            let (songs, update) = (Rc::clone(&songs), Rc::clone(&update));
            choose_songs(window.upgrade().as_ref(), move |chosen| {
                songs.replace(chosen);
                update();
            });
        });
    }
    let summary_for_source = Rc::clone(&update_summary);
    source.connect_selected_notify(move |_| summary_for_source());
    let interval_value_for_change = interval_value.clone();
    let summary_for_interval = Rc::clone(&update_summary);
    interval_scale.connect_value_changed(move |scale| {
        interval_value_for_change.set_text(&format!("{} s", scale.value().round() as u32));
        summary_for_interval();
    });
    interval_value.set_text(&format!("{} s", current.seconds));
    let fade_value_for_change = transition_time_value.clone();
    transition_time.connect_value_changed(move |scale| {
        fade_value_for_change.set_text(&format!("{:.1} s", scale.value()));
    });
    let speed_value_for_change = movement_speed_value.clone();
    movement_speed.connect_value_changed(move |scale| {
        speed_value_for_change.set_text(&format!("{:.2}", scale.value()));
    });
    transition_time_value.set_text(&format!("{:.1} s", current.transition_ms as f64 / 1000.0));
    movement_speed_value.set_text(&format!("{:.2}", current.movement_speed));

    {
        let source = source.clone();
        let interval_scale = interval_scale.clone();
        let transition_time = transition_time.clone();
        let movement_speed = movement_speed.clone();
        let mosaic_tiles = mosaic_tiles.clone();
        let captions_switch = captions_switch.clone();
        let clock_switch = clock_switch.clone();
        let shuffle_photos_switch = shuffle_photos_switch.clone();
        let shuffle_tiles_switch = shuffle_tiles_switch.clone();
        let exclude_portraits_switch = exclude_portraits_switch.clone();
        let background_colour = Rc::clone(&background_colour);
        let tile_counts = Rc::clone(&tile_counts);
        let default_style = style_picker
            .child_at(0, 0)
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap();
        let default_transition = transition_control
            .first_child()
            .unwrap()
            .next_sibling()
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap();
        let notice = notice.clone();
        let (no_music, follow_switch) = (no_music.clone(), follow_switch.clone());
        let wave_switch = wave_switch.clone();
        reset.connect_clicked(move |_| {
            background_colour.set(None);
            no_music.emit_clicked();
            follow_switch.set_active(true);
            wave_switch.set_active(false);
            default_style.emit_clicked();
            default_transition.emit_clicked();
            source.set_selected(0);
            interval_scale.set_value(DEFAULT_DURATION_SECONDS as f64);
            transition_time.set_value(DEFAULT_TRANSITION_MS as f64 / 1000.0);
            movement_speed.set_value(1.0);
            mosaic_tiles.set_value(DEFAULT_MOSAIC_TILES as f64);
            tile_counts
                .borrow_mut()
                .insert(Style::Mosaic, DEFAULT_MOSAIC_TILES);
            captions_switch.set_active(false);
            clock_switch.set_active(false);
            shuffle_photos_switch.set_active(true);
            shuffle_tiles_switch.set_active(true);
            exclude_portraits_switch.set_active(false);
            notice.set_visible(false);
        });
    }

    let dialog_for_cancel = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(dialog) = dialog_for_cancel.upgrade() {
            dialog.close();
        }
    });

    let parent = parent.clone();
    let dialog_for_start = dialog.downgrade();
    start.connect_clicked(move |button| {
        let source_index = source.selected() as usize;
        let Some((_, photo_source)) = sources.get(source_index) else {
            return;
        };
        let requested_tiles = if style_selected.get().uses_photos() {
            mosaic_tiles.value().round().max(1.0) as usize
        } else {
            DEFAULT_MOSAIC_TILES
        };
        let prefs = Preferences {
            style: style_selected.get(),
            source: photo_source.key(),
            seconds: (interval_scale.value().round() as u32).clamp(3, 30),
            shuffle: shuffle_photos_switch.is_active(),
            exclude_portraits: exclude_portraits_switch.is_active(),
            shuffle_tiles: shuffle_tiles_switch.is_active(),
            mosaic_tiles: requested_tiles,
            picasa_transition: transition_selected.get(),
            transition_ms: (transition_time.value() * 1000.0).round() as u32,
            movement_speed: movement_speed.value().clamp(0.25, 3.0),
            captions: captions_switch.is_active(),
            clock: clock_switch.is_active(),
            background_colour: background_colour.get(),
            music: music.borrow().clone(),
            follow_music: follow_switch.is_active(),
            honeycomb_wave: wave_switch.is_active(),
        };
        let edge = {
            let connection = connection.borrow();
            (
                crate::settings::honeycomb_border_width(&connection),
                crate::settings::honeycomb_roundness(&connection),
            )
        };
        let style = prefs
            .style
            .resolved()
            .playable(crate::coverflow::is_supported);
        if !style.uses_photos() && prefs.music.is_empty() {
            prefs.save(&connection.borrow(), terminal);
            if let Some(dialog) = dialog_for_start.upgrade() { dialog.close(); }
            start_screensaver(&parent, Vec::new(), prefs, style, edge, None);
            return;
        }
        // Off the GTK thread: about 0.5 s for 100,000 photos.
        let database = match db::connection_path(&connection.borrow()) {
            Ok(database) => database,
            Err(error) => {
                notice.set_text(&format!("Could not load photos: {error}"));
                notice.set_visible(true);
                return;
            }
        };
        notice.set_text("Listening to the music…");
        notice.set_visible(!prefs.music.is_empty());
        button.set_sensitive(false);
        let photo_source = photo_source.clone();
        let (exclude_portraits, shuffled) = (prefs.exclude_portraits, prefs.shuffle);
        let songs = prefs.music.clone();
        let (button, notice) = (button.downgrade(), notice.downgrade());
        let (parent, connection) = (parent.clone(), connection.clone());
        let dialog = dialog_for_start.clone();
        crate::background_job::run(
            move || {
                let connection = db::open_existing(&database)?;
                let slides = if style.uses_photos() {
                    photo_source.slides(&connection, exclude_portraits, shuffled)?
                } else {
                    Vec::new()
                };
                // No photos is the problem to tell about first.
                let music = if songs.is_empty() || (slides.is_empty() && style.uses_photos()) {
                    None
                } else {
                    Some(Soundtrack::prepare(songs)?)
                };
                Ok((slides, music))
            },
            move |show| {
                // Cancelled meanwhile: nothing starts and nothing is saved.
                let (Some(dialog), Some(button), Some(notice)) =
                    (dialog.upgrade(), button.upgrade(), notice.upgrade())
                else {
                    return;
                };
                if !dialog.is_visible() {
                    return;
                }
                button.set_sensitive(true);
                let problem = match show {
                    Ok((slides, music)) if !slides.is_empty() || !style.uses_photos() => {
                        prefs.save(&connection.borrow(), terminal);
                        dialog.close();
                        start_screensaver(&parent, slides, prefs, style, edge, music);
                        return;
                    }
                    Ok(_) if exclude_portraits => "No landscape or square photos in this collection. Choose another source or turn off Exclude portrait photos.".to_owned(),
                    Ok(_) => "This collection has no photos. Choose another source.".to_owned(),
                    // The music's own words name the song.
                    Err(error) if error.starts_with("Could not play") => error,
                    Err(error) => format!("Could not load photos: {error}"),
                };
                notice.set_text(&problem);
                notice.set_visible(true);
            },
        );
    });
    dialog.present();
}

struct Pixels {
    width: i32,
    height: i32,
    data: Vec<u8>,
}
struct ImageResult {
    index: usize,
    high_quality: bool,
    pixels: Option<Pixels>,
}
fn texture_pixels(image: image::RgbaImage) -> Pixels {
    let (width, height) = image.dimensions();
    Pixels {
        width: width as i32,
        height: height as i32,
        data: image.into_raw(),
    }
}

/// Decode the already-generated local cache without touching the original.
/// Remote NFS/SMB reads MUST NOT run on this worker: a reachable server with
/// missing exports can block source reads indefinitely.
fn decode_cached_preview(slide: &Slide) -> Option<Pixels> {
    let recipe = edit::EditRecipe::decode(&slide.edit_recipe);
    let (path, recipe) = match thumbnail::edited_source(
        &slide.path,
        slide.mtime,
        slide.size_bytes,
        &recipe,
        thumbnail::DevelopMiss::Leave,
    ) {
        thumbnail::EditedSource::Developed(path, recipe) => (path, recipe),
        other => (
            thumbnail::existing_cache_path(&slide.path, slide.mtime, slide.size_bytes)
                .ok()
                .flatten()?,
            match other {
                thumbnail::EditedSource::StandIn(display) => display,
                _ => recipe,
            },
        ),
    };
    edit::render::render_thumbnail(
        path.to_str()?,
        slide.rotation,
        &recipe,
        slide.source_long_edge,
    )
    .ok()
    .map(texture_pixels)
}

fn decode_original(
    slide: &Slide,
    dimensions: (u32, u32),
    cancelled: &AtomicBool,
) -> anyhow::Result<Pixels> {
    let mut recipe = edit::EditRecipe::decode(&slide.edit_recipe);
    let stop = || cancelled.load(Ordering::Relaxed);
    let (width, height) = dimensions;
    // A Scene2 edit starts from the sensor develop, as in the viewer.
    let developed = match thumbnail::scene2_thumbnail_settings(&slide.path, &recipe) {
        Some(settings) => thumbnail::decode_scene2_for_viewer_float(
            &slide.path,
            &settings,
            true,
            width,
            height,
            crate::develop::DevelopIntent::Foreground,
            &stop,
        )?,
        None => None,
    };
    let decoded: edit::render::RenderFrame = match developed {
        Some(image) => {
            recipe = recipe.display_stage();
            image.into()
        }
        None => {
            thumbnail::decode_for_viewer_with_cancel(&slide.path, width, height, None, stop)?.into()
        }
    };
    anyhow::ensure!(
        !cancelled.load(Ordering::Relaxed),
        "screensaver decode cancelled"
    );
    let size = edit::render::RenderSize {
        source_long_edge: thumbnail::source_long_edge(&slide.path).unwrap_or(0),
        max_edge: 0,
    };
    let rendered = edit::render::render_sized(
        decoded,
        slide.rotation,
        &recipe,
        size,
        &mut edit::render::NoObserver,
    )
    .expect("a render nobody cancels always completes");
    Ok(texture_pixels(rendered))
}

/// Keep cached previews responsive even when an in-flight remote RAW read is
/// hung. Original upgrades run on separate local and network workers.
fn start_decode_worker(
    slides: Vec<Slide>,
    style: Style,
    mosaic_tiles: usize,
    exclude_portraits: bool,
    cut: Option<comb::Cut>,
    local_workers: usize,
    requests: Receiver<usize>,
    results: mpsc::SyncSender<ImageResult>,
    cancelled: Arc<AtomicBool>,
) {
    // How this style shows a decoded photo.
    let prepare = move |pixels: Pixels| match cut {
        Some(cut) => cut.cut(pixels),
        None => Some(matrix::prepare(pixels, style)),
    };
    let slides = Arc::new(slides);
    let (local_tx, local_rx) = mpsc::channel::<usize>();
    let (remote_tx, remote_rx) = mpsc::channel::<usize>();

    // A wave needs a screenful of photos at a time.
    let local_rx = Arc::new(Mutex::new(local_rx));
    let remote_rx = Arc::new(Mutex::new(remote_rx));
    let mut receivers = vec![(Arc::clone(&local_rx), false); local_workers];
    receivers.push((remote_rx, true));
    for (receiver, is_remote) in receivers {
        let slides = Arc::clone(&slides);
        let results = results.clone();
        let cancelled = Arc::clone(&cancelled);
        std::thread::spawn(move || {
            loop {
                let next = receiver
                    .lock()
                    .unwrap_or_else(|lock| lock.into_inner())
                    .recv();
                let Ok(index) = next else {
                    break;
                };
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                let Some(photo) = slides.get(index) else {
                    continue;
                };
                let dimensions = match cut {
                    Some(cut) => cut.decode_size(),
                    None => style.spec().stage.decode_size(mosaic_tiles),
                };
                let started = Instant::now();
                // Only the original worker may probe a source. In particular,
                // a local-looking path can itself be a stalled NFS mount.
                let decoded = if crate::source::cached_file_available(&photo.path) {
                    decode_original(photo, dimensions, &cancelled)
                } else {
                    Err(anyhow::anyhow!("original is currently offline"))
                };
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                if std::env::var_os("PIC_SCREENSAVER_TRACE").is_some() {
                    eprintln!(
                        "PIC_SCREEN decode kind=original network={is_remote} index={index} ok={} ms={}",
                        decoded.is_ok(), started.elapsed().as_millis(),
                    );
                }
                if let Err(error) = &decoded {
                    eprintln!(
                        "PIC screensaver: original unavailable {}: {error}",
                        photo.path
                    );
                }
                if results
                    .send(ImageResult {
                        index,
                        high_quality: true,
                        pixels: decoded
                            .ok()
                            .and_then(|pixels| accept_orientation(pixels, exclude_portraits))
                            .and_then(prepare),
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
    }

    // Other styles can show a cached preview while the original loads. Cover
    // Flow skips that path so its large cards are always made from source
    // photos; the original worker remains responsible for source access.
    std::thread::spawn(move || {
        while let Ok(index) = requests.recv() {
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
            let Some(photo) = slides.get(index) else {
                continue;
            };
            if style != Style::CoverFlow {
                let started = Instant::now();
                let cached = decode_cached_preview(photo);
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                if std::env::var_os("PIC_SCREENSAVER_TRACE").is_some() {
                    eprintln!(
                        "PIC_SCREEN decode kind=cache index={index} hit={} ms={}",
                        cached.is_some(),
                        started.elapsed().as_millis(),
                    );
                }
                if results
                    .send(ImageResult {
                        index,
                        high_quality: false,
                        pixels: cached
                            .and_then(|pixels| accept_orientation(pixels, exclude_portraits))
                            .and_then(prepare),
                    })
                    .is_err()
                {
                    break;
                }
            }

            // Source availability checks belong to the other workers, not
            // this cache-only path (even mount-backed local paths may block).
            if photo.path.contains("://") {
                let _ = remote_tx.send(index);
            } else {
                let _ = local_tx.send(index);
            }
        }
    });
}

struct Surface {
    texture: gtk::gdk::Texture,
    high_quality: bool,
    revision: u64,
}
struct Player {
    style: Style,
    count: usize,
    interval: Duration,
    /// How long the photo on screen stays: `interval`, or what the music says.
    hold: Duration,
    /// The music on this frame; `None` while the clock changes the photos.
    beat: Option<Moment>,
    movement_speed: f64,
    transition: Duration,
    /// The user's, while the music sets `transition`.
    chosen_transition: Option<Duration>,
    switched_at: Instant,
    started: bool,
    paused_at: Option<Instant>,
    next: usize,
    current: usize,
    previous: Option<usize>,
    slots: Vec<usize>,
    fading_slot: Option<(usize, usize)>,
    /// When each slot turns in a wave, 0 to 1; empty: one slot at a time.
    turns: Vec<f64>,
    /// What every slot showed before the wave that runs now.
    wave: Vec<usize>,
    /// How long that wave takes to cross the screen.
    sweep: Duration,
    changes: usize,
    shuffle_tiles: bool,
    tile_order: Vec<usize>,
    preload_cursor: usize,
    backfill_cursor: usize,
    backfill_pending: HashSet<usize>,
    frames: HashMap<usize, Surface>,
    order: VecDeque<usize>,
    requested: HashSet<usize>,
    failed: HashSet<usize>,
    next_revision: u64,
}
impl Player {
    fn new(
        style: Style,
        count: usize,
        seconds: u32,
        shuffle_tiles: bool,
        mosaic_tiles: usize,
    ) -> Self {
        let desired_slots = style.spec().stage.slots(mosaic_tiles);
        let slots = if count == 0 {
            Vec::new()
        } else {
            (0..desired_slots)
                .map(|slot| slot % count)
                .collect::<Vec<_>>()
        };
        let mut tile_order = (0..slots.len()).collect::<Vec<_>>();
        if shuffle_tiles {
            shuffle(&mut tile_order);
        }
        Self {
            style,
            count,
            interval: Duration::from_secs(seconds as u64),
            hold: Duration::from_secs(seconds as u64),
            beat: None,
            movement_speed: 1.0,
            transition: Duration::from_millis(DEFAULT_TRANSITION_MS as u64),
            chosen_transition: None,
            switched_at: Instant::now(),
            started: false,
            paused_at: None,
            next: if style.single_photo() {
                1
            } else {
                slots.len().min(count)
            },
            current: 0,
            previous: None,
            slots,
            fading_slot: None,
            turns: Vec::new(),
            wave: Vec::new(),
            sweep: Duration::ZERO,
            changes: 0,
            shuffle_tiles,
            tile_order,
            preload_cursor: 0,
            backfill_cursor: desired_slots.min(count),
            backfill_pending: HashSet::new(),
            frames: HashMap::new(),
            order: VecDeque::new(),
            requested: HashSet::new(),
            failed: HashSet::new(),
            next_revision: 0,
        }
    }
    fn request(&mut self, index: usize, tx: &Sender<usize>) {
        if self.count == 0 {
            return;
        }
        let index = index % self.count;
        // A loaded image or a known-bad source must not be repeatedly queued.
        // requested stays set until its original upgrade completes, even
        // when a cached preview arrives or another frame is evicted.
        if self.frames.contains_key(&index) || self.failed.contains(&index) {
            return;
        }
        if self.requested.insert(index) {
            if tx.send(index).is_err() {
                self.requested.remove(&index);
            }
        }
    }
    fn prefetch(&mut self, tx: &Sender<usize>) {
        if self.count == 0 {
            return;
        }
        if self.style == Style::CoverFlow {
            for index in coverflow_neighbor_indices(self.current, self.count) {
                self.request(index, tx);
            }
            for offset in 1..=PREFETCH {
                self.request((self.current + offset) % self.count, tx);
            }
        } else if self.style.single_photo() {
            for i in 0..PREFETCH {
                self.request((self.current + i) % self.count, tx);
            }
        } else {
            // Initial tiles are loaded once. A pending preview is NOT blank:
            // the local cache worker and original worker may still finish.
            if self.preload_cursor < self.slots.len() {
                let end = self.preload_cursor.saturating_add(24).min(self.slots.len());
                for slot in self.preload_cursor..end {
                    self.request(self.slots[slot], tx);
                }
                self.preload_cursor = end;
            }

            // Look for substitutes only after a tile has definitively failed
            // both cache and original decoding, never just because it is slow.
            // Queue at most one candidate per failed slot, and wait for the
            // result before requesting another. This avoids scanning entire
            // libraries and flooding a stalled NFS share.
            let blank_slots = self
                .slots
                .iter()
                .filter(|id| self.failed.contains(id) && !self.frames.contains_key(id))
                .count();
            let mut available = blank_slots.saturating_sub(self.backfill_pending.len());
            while available > 0 && self.backfill_cursor < self.count {
                let index = self.backfill_cursor;
                self.backfill_cursor += 1;
                if self.slots.contains(&index)
                    || self.requested.contains(&index)
                    || self.frames.contains_key(&index)
                    || self.failed.contains(&index)
                {
                    continue;
                }
                self.backfill_pending.insert(index);
                self.request(index, tx);
                available -= 1;
            }
            // If every unused photo has been tried, reuse decoded photos for
            // failed slots, including repeated occurrences of the same photo.
            if self.backfill_cursor >= self.count && self.backfill_pending.is_empty() {
                let replacements: Vec<_> = self
                    .frames
                    .keys()
                    .copied()
                    .filter(|id| !self.failed.contains(id))
                    .collect();
                if !replacements.is_empty() {
                    let mut replaced = false;
                    for (slot, id) in self.slots.iter_mut().enumerate() {
                        if self.failed.contains(id) && !self.frames.contains_key(id) {
                            *id = replacements[slot % replacements.len()];
                            replaced = true;
                        }
                    }
                    if replaced {
                        self.next_revision = self.next_revision.wrapping_add(1);
                    }
                }
            }
            // The next wave is a screenful: loaded first, it would stop the
            // opening halfway.
            if self.opening() {
                return;
            }
            for i in 0..self.turns.len().max(PREFETCH) {
                self.request((self.next + i) % self.count, tx);
            }
        }
    }
    /// Are hexagons that will move in waves still getting their first photo?
    /// One that is slow to load does not hold up the first wave for ever.
    fn opening(&self) -> bool {
        !self.turns.is_empty()
            && self.changes == 0
            && self.elapsed() < self.interval
            && (self.preload_cursor < self.slots.len()
                || !self.slots.iter().all(|index| self.ready(*index)))
    }
    // Only explicit substitutes can replace an initial tile, and only
    // after that tile has failed both cache and original decoding.
    fn failed_slot_for_backfill(&self, candidate: usize) -> Option<usize> {
        if self.style.single_photo()
            || self.slots.contains(&candidate)
            || !self.backfill_pending.contains(&candidate)
        {
            return None;
        }
        self.slots
            .iter()
            .position(|id| self.failed.contains(id) && !self.frames.contains_key(id))
    }
    fn receive(&mut self, result: ImageResult) {
        // Remember the candidate before completing its original request.
        let replacement_slot = self.failed_slot_for_backfill(result.index);
        if result.high_quality {
            // An original result (success or failure) completes the request.
            // A cached result only completes the preview phase.
            self.requested.remove(&result.index);
            self.backfill_pending.remove(&result.index);
        }
        let Some(pixels) = result.pixels else {
            // A missing local preview isn't a failed photo: the independent
            // original worker may still succeed. Only a failed original with
            // no usable preview is considered unavailable.
            if result.high_quality && !self.frames.contains_key(&result.index) {
                self.failed.insert(result.index);
            }
            return;
        };
        if self
            .frames
            .get(&result.index)
            .is_some_and(|f| f.high_quality && !result.high_quality)
        {
            return;
        }
        let bytes = glib::Bytes::from_owned(pixels.data);
        let texture: gtk::gdk::Texture = gtk::gdk::MemoryTexture::new(
            pixels.width,
            pixels.height,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            pixels.width as usize * 4,
        )
        .upcast();
        self.next_revision = self.next_revision.wrapping_add(1);
        self.frames.insert(
            result.index,
            Surface {
                texture,
                high_quality: result.high_quality,
                revision: self.next_revision,
            },
        );
        self.failed.remove(&result.index);
        if let Some(blank_slot) = replacement_slot {
            // Never replace a tile merely because its decode is pending.
            // In particular, ordinary look-ahead images (100, 101, 102 ...)
            // must not displace the first 100 photos during mosaic startup.
            self.slots[blank_slot] = result.index;
            self.backfill_pending.remove(&result.index);
            if result.index == self.next {
                self.next = (self.next + 1) % self.count;
            }
        }
        self.order.retain(|index| *index != result.index);
        self.order.push_back(result.index);
        // Preserve every active tile plus a small prefetch margin.
        let max_frames = if self.style == Style::CoverFlow {
            11
        } else if self.style.single_photo() {
            5
        } else {
            // A wave: what was shown, what is, and what comes next.
            self.slots.len() + 2 * self.turns.len() + PREFETCH + 2
        };
        while self.frames.len() > max_frames {
            let protected = |id: usize| {
                id == self.current
                    || self.previous == Some(id)
                    || self.slots.contains(&id)
                    || self.fading_slot.is_some_and(|(_, old)| old == id)
                    || self.wave.contains(&id)
            };
            let Some(pos) = self.order.iter().position(|id| !protected(*id)) else {
                break;
            };
            let Some(old) = self.order.remove(pos) else {
                break;
            };
            self.frames.remove(&old);
            // Do not clear requested: the original might still be decoding.
            // Clearing it here requeues the same network RAW every frame.
        }
    }
    fn available(&self, index: usize) -> bool {
        self.frames.contains_key(&index)
    }
    /// May `index` replace a tile now? Walls and prints wait for the original
    /// (or its definitive failure) so a tile never changes sharpness after it
    /// appears; if the original is slow they fall back to the preview.
    fn ready(&self, index: usize) -> bool {
        let Some(frame) = self.frames.get(&index) else {
            return false;
        };
        frame.high_quality
            || !self.requested.contains(&index)
            || self.elapsed() > self.interval + HQ_PATIENCE
    }
    fn update(&mut self, tx: &Sender<usize>) {
        // Do not keep an obsolete outgoing image/slot alive after its fade.
        // This also allows the LRU to release old GPU textures.
        if self.progress() >= 1.0 {
            self.previous = None;
            self.fading_slot = None;
            self.wave.clear();
            self.sweep = Duration::ZERO;
        }
        self.prefetch(tx);
        if self.style.single_photo() && !self.started {
            // Begin the first slide only when it can actually be displayed.
            if !self.available(self.current) {
                if !self.failed.contains(&self.current) {
                    return;
                }
                let Some(index) = (1..self.count)
                    .map(|offset| (self.current + offset) % self.count)
                    .find(|index| !self.failed.contains(index))
                else {
                    return;
                };
                self.current = index;
                self.next = (index + 1) % self.count;
                self.request(index, tx);
                if !self.available(index) {
                    return;
                }
            }
            self.started = true;
            self.switched_at = self.paused_at.unwrap_or_else(Instant::now);
            return;
        }
        let due = match self.beat {
            // A beat that falls in a transition is passed over.
            Some(beat) => beat.change && self.progress() >= 1.0,
            None => self.elapsed() >= self.interval,
        };
        if self.paused_at.is_some() || self.count == 0 || !due {
            return;
        }
        if !self.turns.is_empty() {
            self.start_wave(tx);
            return;
        }
        // If every selected photo is already on screen, there is no new image
        // to fade in. Keep the pile still instead of promoting the same photo
        // again, which looks like a jump without an actual replacement.
        if !self.style.single_photo() && self.count <= self.slots.len() {
            return;
        }
        if self.style.single_photo() {
            for _ in 0..self.count {
                let index = self.next % self.count;
                if index == self.current {
                    self.next = (index + 1) % self.count;
                    continue;
                }
                if self.available(index) {
                    self.previous = Some(self.current);
                    self.current = index;
                    self.next = (index + 1) % self.count;
                    self.switched();
                    break;
                }
                if !self.failed.contains(&index) {
                    self.request(index, tx);
                    break;
                }
                self.next = (index + 1) % self.count;
            }
        } else {
            for _ in 0..self.count {
                let index = self.next % self.count;
                if self.slots.contains(&index) {
                    self.next = (index + 1) % self.count;
                    continue;
                }
                if self.ready(index) {
                    let step = self.changes % self.tile_order.len().max(1);
                    if self.shuffle_tiles && step == 0 && self.changes > 0 {
                        // Refresh the permutation only after a complete pass:
                        // every tile changes once before one changes again.
                        shuffle(&mut self.tile_order);
                    }
                    let slot = self.tile_order[step];
                    let former = std::mem::replace(&mut self.slots[slot], index);
                    self.fading_slot = Some((slot, former));
                    self.next = (index + 1) % self.count;
                    self.switched();
                    break;
                }
                if !self.failed.contains(&index) {
                    self.request(index, tx);
                    break;
                }
                self.next = (index + 1) % self.count;
            }
        }
        self.prefetch(tx);
    }
    /// Give every slot its next photo, once all of them are loaded. With few
    /// photos they move on through the comb.
    fn start_wave(&mut self, tx: &Sender<usize>) {
        if self.progress() < 1.0 || self.slots.is_empty() {
            return;
        }
        // All on screen already: one place further, so every slot changes.
        let from = if self.count - self.failed.len() <= self.slots.len() {
            self.slots[0] + 1
        } else {
            self.next
        };
        let coming: Vec<usize> = (from..from + self.count)
            .map(|index| index % self.count)
            .filter(|index| !self.failed.contains(index))
            .take(self.slots.len())
            .collect();
        if coming.is_empty() {
            return;
        }
        for index in &coming {
            self.request(*index, tx);
        }
        // A photo that does not come (a share that hangs) stops no wave.
        let patient = self.elapsed() < self.interval + HQ_PATIENCE;
        if patient && !coming.iter().all(|index| self.ready(*index)) {
            return;
        }
        let mut changed = false;
        let former = self.slots.clone();
        for (slot, shown) in self.slots.iter_mut().enumerate() {
            let index = coming[slot % coming.len()];
            if index != *shown && self.frames.contains_key(&index) {
                *shown = index;
                changed = true;
            }
        }
        if !changed {
            return;
        }
        self.wave = former;
        self.next = (coming[coming.len() - 1] + 1) % self.count;
        self.switched();
        // Nearly until the next wave, so the comb hardly ever stands still.
        let free = self.hold.saturating_sub(self.transition).as_secs_f64();
        self.sweep = Duration::from_secs_f64((free * 0.8).clamp(0.6, 4.0));
        self.prefetch(tx);
    }
    /// How far `slot` has turned in this wave.
    fn turn(&self, slot: usize) -> f64 {
        let wait = self.sweep.as_secs_f64() * self.turns.get(slot).copied().unwrap_or(0.0);
        let turning = self.elapsed().as_secs_f64() - wait;
        (turning / self.transition.as_secs_f64().max(0.2)).clamp(0.0, 1.0)
    }
    /// A photo has just changed.
    fn switched(&mut self) {
        self.switched_at = Instant::now();
        self.changes += 1;
        self.hold = self.interval;
        if let Some(beat) = self.beat {
            self.hold = Duration::from_secs_f64(beat.hold);
            self.chosen_transition.get_or_insert(self.transition);
            self.transition = Duration::from_secs_f64(beat.transition);
        } else if let Some(chosen) = self.chosen_transition {
            self.transition = chosen;
        }
    }
    fn elapsed(&self) -> Duration {
        self.paused_at
            .unwrap_or_else(Instant::now)
            .duration_since(self.switched_at)
    }
    fn pause_or_resume(&mut self) -> bool {
        if let Some(then) = self.paused_at.take() {
            self.switched_at += then.elapsed();
            false
        } else {
            self.paused_at = Some(Instant::now());
            true
        }
    }
    fn progress(&self) -> f64 {
        let whole = self.transition.as_secs_f64().max(0.2) + self.sweep.as_secs_f64();
        (self.elapsed().as_secs_f64() / whole).clamp(0.0, 1.0)
    }
}

// Smooth start/finish and alternate pan directions per photograph.
fn smootherstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn coverflow_neighbor_indices(current: usize, count: usize) -> std::ops::Range<usize> {
    if count == 0 {
        return 0..0;
    }
    let current = current.min(count - 1);
    current.saturating_sub(crate::coverflow::VISIBLE_RADIUS)
        ..current
            .saturating_add(crate::coverflow::VISIBLE_RADIUS + 1)
            .min(count)
}

/// GPU camera movement in actual CSS pixels, never GTK's unsupported
/// percentage translations. Four directions give individual photos variety.
fn cinematic_motion(index: usize, progress: f64) -> (f64, f64, f64) {
    let eased = smootherstep(progress.clamp(0.0, 1.0));
    let scale = 1.08 + 0.08 * eased;
    let (from_x, from_y, to_x, to_y) = match index % 4 {
        0 => (-25.0, 20.0, 25.0, -20.0),
        1 => (25.0, -20.0, -25.0, 20.0),
        2 => (-28.0, -15.0, 28.0, 15.0),
        _ => (28.0, 15.0, -28.0, -15.0),
    };
    (
        scale,
        from_x + (to_x - from_x) * eased,
        from_y + (to_y - from_y) * eased,
    )
}

fn start_screensaver(
    parent: &adw::ApplicationWindow,
    slides: Vec<Slide>,
    prefs: Preferences,
    style: Style,
    // The gallery's Honeycomb border and roundness, from Settings.
    (border, roundness): (u32, u32),
    music: Option<Soundtrack>,
) {
    if slides.is_empty() && style.uses_photos() {
        return;
    }
    // The monitor that contains PIC's main window.
    let monitor = parent
        .native()
        .and_then(|native| native.surface())
        .and_then(|surface| gtk::prelude::WidgetExt::display(parent).monitor_at_surface(&surface));
    let comb = (style == Style::Honeycomb).then(|| {
        let (width, height) = monitor.as_ref().map_or((1920, 1080), |monitor| {
            (monitor.geometry().width(), monitor.geometry().height())
        });
        // Fewer, larger hexagons for a few photos: some must wait their turn,
        // or nothing would change.
        let tiles = prefs.mosaic_tiles.min((slides.len() * 2 / 3).max(1));
        comb::Comb::fit(f64::from(width), f64::from(height), tiles)
    });
    let cut = comb.map(|comb| comb::Cut {
        tile: comb.tile(),
        scale: monitor.as_ref().map_or(1, |monitor| monitor.scale_factor()),
        border,
        roundness,
    });
    let transition = Duration::from_millis(prefs.transition_ms.clamp(200, 3000) as u64);
    let mut player = Player::new(
        style,
        slides.len(),
        prefs.seconds,
        prefs.shuffle_tiles,
        comb.map_or(prefs.mosaic_tiles, |comb| comb.cells()),
    );
    player.transition = transition;
    player.movement_speed = prefs.movement_speed.clamp(0.25, 3.0);
    if let Some(comb) = comb {
        player.tile_order.retain(|slot| comb.seen(*slot));
        if prefs.honeycomb_wave {
            player.turns = comb.wave();
            player.turns.truncate(player.slots.len());
        }
    }
    let conductor = music.as_ref().filter(|_| prefs.follow_music).map(|music| {
        let to_come = slides.len().saturating_sub(player.slots.len());
        let pace = if player.turns.is_empty() {
            Pace::fit(!style.single_photo(), to_come, music.seconds)
        } else {
            Pace::waves()
        };
        player.interval = Duration::from_secs_f64(pace.typical);
        player.hold = player.interval;
        // A cut is there at once; any other change is seen halfway.
        let halfway = style.single_photo() || prefs.picasa_transition != PicasaTransition::Cut;
        RefCell::new(Conductor::new(pace, transition.as_secs_f64(), halfway))
    });
    let music = music.map(Rc::new);
    let player = Rc::new(RefCell::new(player));
    // Captions use catalog metadata and path basenames, never original EXIF.
    let captions: Vec<String> = slides.iter().map(|slide| slide.caption.clone()).collect();
    let (request_tx, request_rx) = mpsc::channel::<usize>();
    // Bound decoded-frame buffering. Unbounded RGBA frames could consume
    // hundreds of MB while GTK was busy rendering/closing.
    let (result_tx, result_rx) = mpsc::sync_channel::<ImageResult>(2);
    let cancelled = Arc::new(AtomicBool::new(false));
    // Render at the resolution of tiles actually displayed, not just the
    // requested count (e.g. 10,000 requested from a three-photo collection).
    let active_mosaic_tiles = player.borrow().slots.len().max(1);
    if style.uses_photos() {
        start_decode_worker(
            slides,
            style,
            active_mosaic_tiles,
            prefs.exclude_portraits,
            cut,
            if prefs.honeycomb_wave && comb.is_some() {
                4
            } else {
                1
            },
            request_rx,
            result_tx,
            Arc::clone(&cancelled),
        );
    }

    // Fullscreen surfaces should be independent application windows on
    // Wayland, not transient dialogs attached to the main gallery. Closing
    // a fullscreen transient can confuse compositor focus and window teardown.
    let screen = gtk::Window::builder()
        .title("PIC Screensaver")
        .decorated(false)
        .build();
    screen.set_application(parent.application().as_ref());
    screen.set_cursor_from_name(Some("none"));
    gpu::install_css();
    let stage = Rc::new(RefCell::new(gpu::Stage::new(
        style,
        player.borrow().slots.len(),
        prefs.picasa_transition,
    )));
    if let Some(colour) = prefs.background_colour {
        stage.borrow().set_background_colour(colour);
    }
    stage.borrow().root.set_focusable(true);
    let stage_overlay = gtk::Overlay::new();
    stage_overlay.set_child(Some(&stage.borrow().root));

    // A single footer owns both optional overlays. GtkCenterBox reserves a
    // dedicated end slot for the clock instead of allowing a long centered
    // filename to draw on top of it. It also keeps the clock consistently
    // inset from the bottom/right edges on differently sized monitors.
    let footer = gtk::CenterBox::new();
    footer.set_halign(gtk::Align::Fill);
    footer.set_valign(gtk::Align::End);
    footer.set_margin_start(28);
    footer.set_margin_end(30);
    footer.set_margin_bottom(28);
    footer.set_can_target(false);

    let caption = gtk::Label::new(None);
    caption.add_css_class("screensaver-caption");
    caption.set_halign(gtk::Align::Center);
    caption.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    caption.set_max_width_chars(48);
    caption.set_visible(false);
    caption.set_can_target(false);
    footer.set_center_widget(Some(&caption));

    let clock = gtk::Label::new(None);
    clock.add_css_class("screensaver-clock");
    clock.set_halign(gtk::Align::End);
    clock.set_margin_start(20);
    clock.set_can_target(false);
    clock.set_visible(prefs.clock && style.uses_photos());
    if prefs.clock && style.uses_photos() {
        clock.set_label(&local_clock_text());
    }
    footer.set_end_widget(Some(&clock));
    stage_overlay.add_overlay(&footer);
    screen.set_child(Some(&stage_overlay));

    // Controller callbacks must not own the window they are attached to:
    // a strong GtkWindow reference creates a cycle and leaves PIC waiting
    // for the old fullscreen window to be destroyed.
    // Key/mouse callbacks arrive inside GTK's event dispatch. Destruction
    // of an active fullscreen surface in that stack can stall Wayland/GTK.
    // Hide and cancel immediately, then close on the next idle iteration.
    // All callback captures are weak; never keep the closed window alive.
    let closing = Rc::new(Cell::new(false));
    let weak_for_exit = screen.downgrade();
    let cancel_for_exit = Arc::clone(&cancelled);
    let request_exit: Rc<dyn Fn()> = Rc::new(move || {
        if closing.replace(true) {
            return;
        }
        cancel_for_exit.store(true, Ordering::Relaxed);
        if let Some(window) = weak_for_exit.upgrade() {
            window.set_visible(false);
            glib::idle_add_local_once(move || {
                window.close();
            });
        }
    });
    let keys = gtk::EventControllerKey::new();
    let close_for_keys = request_exit.clone();
    let play_for_keys = Rc::clone(&player);
    let music_for_keys = music.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::space {
            let paused = play_for_keys.borrow_mut().pause_or_resume();
            if let Some(music) = &music_for_keys {
                music.set_paused(paused);
            }
            if std::env::var_os("PIC_SCREENSAVER_TRACE").is_some() {
                eprintln!("PIC_SCREEN playback paused={paused}");
            }
        } else {
            close_for_keys();
        }
        glib::Propagation::Stop
    });
    screen.add_controller(keys);

    let clicked = gtk::GestureClick::new();
    let close_for_click = request_exit.clone();
    clicked.connect_pressed(move |_, _, _, _| close_for_click());
    screen.add_controller(clicked);

    let motion = gtk::EventControllerMotion::new();
    let origin = Rc::new(RefCell::new(None::<(f64, f64)>));
    let first_frame = Instant::now();
    let close_for_motion = request_exit.clone();
    let has_music = music.is_some();
    motion.connect_motion(move |_, x, y| {
        // A show with music plays to people: a knock against the table must
        // not end it. A key or a click does.
        if has_music {
            return;
        }
        if first_frame.elapsed() < Duration::from_millis(850) {
            *origin.borrow_mut() = Some((x, y));
            return;
        }
        let mut position = origin.borrow_mut();
        if let Some((ox, oy)) = *position {
            if (x - ox).hypot(y - oy) > 26.0 {
                close_for_motion();
            }
        } else {
            *position = Some((x, y));
        }
    });
    screen.add_controller(motion);

    // Closing the window cancels queued work immediately. An in-flight RAW
    // decode can finish naturally off-thread, but no further photo is decoded.
    let cancel_on_close = Arc::clone(&cancelled);
    screen.connect_close_request(move |_| {
        cancel_on_close.store(true, Ordering::Relaxed);
        glib::Propagation::Proceed
    });
    if let Some((music, application)) = music.as_ref().zip(parent.application()) {
        // The display must not go dark in the middle of a song.
        let awake = application.inhibit(
            Some(&screen),
            gtk::ApplicationInhibitFlags::IDLE,
            Some("Playing photos with music"),
        );
        let (starts, ends) = (Rc::downgrade(music), Rc::downgrade(music));
        screen.connect_map(move |_| {
            if let Some(music) = starts.upgrade() {
                music.set_paused(false);
            }
        });
        screen.connect_unmap(move |_| {
            if let Some(music) = ends.upgrade() {
                music.stop();
            }
            if awake != 0 {
                application.uninhibit(awake);
            }
        });
    }
    let weak_screen = screen.downgrade();
    let caption_last = Cell::new(None::<usize>);
    let last_clock_minute = Cell::new(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            / 60,
    );
    // The GTK frame clock drives composited fades at the display refresh
    // rate. A 50ms GLib timer was limited to ~20fps and caused visible steps.
    // The callback is owned by the fullscreen widget and naturally stops
    // when that widget is no longer being presented.
    screen.add_tick_callback(move |_, frame_clock| {
        if cancelled.load(Ordering::Relaxed) {
            return glib::ControlFlow::Break;
        }
        let Some(screen) = weak_screen.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if !screen.is_visible() {
            return glib::ControlFlow::Break;
        }
        {
            let mut player = player.borrow_mut();
            for _ in 0..2 {
                match result_rx.try_recv() {
                    Ok(result) => player.receive(result),
                    Err(_) => break,
                }
            }
            if let Some((music, conductor)) = music.as_ref().zip(conductor.as_ref()) {
                let mut conductor = conductor.borrow_mut();
                while let Some((song, rhythm)) = music.heard() {
                    conductor.learn(song, rhythm);
                }
                // Without music the clock goes on by itself.
                player.beat = music
                    .position()
                    .and_then(|(song, at)| conductor.now(song, at, player.changes));
            }
            player.update(&request_tx);
            stage.borrow_mut().sync(&player, frame_clock.frame_time());
            if prefs.clock && style.uses_photos() {
                let minute = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
                    / 60;
                if minute != last_clock_minute.get() {
                    last_clock_minute.set(minute);
                    clock.set_label(&local_clock_text());
                }
            }
            if prefs.captions {
                // For a wall, show the newest tile's label; for fullscreen,
                // show the current single photograph.
                let active_id = if style.single_photo() {
                    Some(player.current)
                } else {
                    player.fading_slot.map(|(slot, _)| player.slots[slot])
                };
                if active_id != caption_last.get() {
                    caption_last.set(active_id);
                    if let Some(text) = active_id.and_then(|id| captions.get(id)) {
                        caption.set_label(text);
                        caption.set_visible(true);
                    } else {
                        caption.set_visible(false);
                    }
                }
            }
        }
        glib::ControlFlow::Continue
    });
    // Fullscreen that same monitor. Without
    // an explicit output, compositors may place the independent window on a
    // different monitor when multiple displays are connected.
    if let Some(monitor) = monitor {
        screen.fullscreen_on_monitor(&monitor);
    } else {
        screen.fullscreen();
    }
    screen.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverflow_style_round_trips_and_prefetches_a_bounded_neighbor_window() {
        assert_eq!(Style::from_saved("coverflow"), Style::CoverFlow);
        assert_eq!(Style::CoverFlow.key(), "coverflow");
        assert!(Style::CoverFlow.single_photo());
        assert_eq!(coverflow_neighbor_indices(0, 1), 0..1);
        assert_eq!(coverflow_neighbor_indices(0, 20), 0..5);
        assert_eq!(coverflow_neighbor_indices(10, 20), 6..15);
        assert_eq!(coverflow_neighbor_indices(19, 20), 15..20);
        let mut player = Player::new(Style::CoverFlow, 20, 5, false, 20);
        let (tx, rx) = mpsc::channel();
        player.prefetch(&tx);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![0, 1, 2, 3, 4]);
        assert!(player.frames.len() <= 11);
        let mut end = Player::new(Style::CoverFlow, 20, 5, false, 20);
        end.current = 19;
        let (tx, rx) = mpsc::channel();
        end.prefetch(&tx);
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            vec![15, 16, 17, 18, 19, 0, 1, 2]
        );
        for index in 0..20 {
            player.receive(ImageResult {
                index,
                high_quality: true,
                pixels: Some(Pixels {
                    width: 2,
                    height: 2,
                    data: vec![255; 16],
                }),
            });
        }
        assert!(player.frames.len() <= 11);
    }

    #[test]
    fn coverflow_screensaver_preference_survives_reopening_settings() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let mut preferences = Preferences::load(&connection, false);
        preferences.style = Style::CoverFlow;
        preferences.source = Source::Album(37).key();
        preferences.save(&connection, false);
        let loaded = Preferences::load(&connection, false);
        assert_eq!(loaded.style, Style::CoverFlow);
        assert_eq!(loaded.source, "album:37");
    }

    #[test]
    fn cover_flow_plays_as_a_fade_where_it_cannot_be_drawn() {
        assert_eq!(Style::CoverFlow.playable(|| false), Style::Fade);
        assert_eq!(Style::CoverFlow.playable(|| true), Style::CoverFlow);
        // Every other style plays as chosen, and never asks about OpenGL.
        assert_eq!(Style::Honeycomb.playable(|| unreachable!()), Style::Honeycomb);
    }

    #[test]
    fn coverflow_advances_past_a_failed_photo_and_wraps() {
        let mut player = Player::new(Style::CoverFlow, 3, 1, false, 6);
        let pixels = || Pixels {
            width: 2,
            height: 2,
            data: vec![255; 16],
        };
        player.receive(ImageResult {
            index: 0,
            high_quality: true,
            pixels: Some(pixels()),
        });
        player.receive(ImageResult {
            index: 1,
            high_quality: true,
            pixels: None,
        });
        player.receive(ImageResult {
            index: 2,
            high_quality: true,
            pixels: Some(pixels()),
        });
        let (tx, _) = mpsc::channel();
        player.update(&tx);
        assert_eq!(player.current, 0);
        player.switched_at -= Duration::from_secs(2);
        player.update(&tx);
        assert_eq!(player.current, 2);
        player.switched_at -= Duration::from_secs(2);
        player.update(&tx);
        assert_eq!(player.current, 0);
        assert!(player.frames.len() <= 11);
    }

    #[test]
    fn last_screensaver_settings_round_trip_in_library_db() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
            .unwrap();
        let prefs = Preferences {
            style: Style::Floating,
            source: Source::Album(42).key(),
            seconds: 14,
            shuffle: false,
            shuffle_tiles: true,
            mosaic_tiles: 24,
            picasa_transition: PicasaTransition::Crossfade,
            transition_ms: 1700,
            movement_speed: 1.75,
            captions: true,
            clock: true,
            background_colour: None,
            exclude_portraits: true,
            music: vec!["/music/1 Arrival.mp3".into(), "/music/2 Ave.flac".into()],
            follow_music: false,
            honeycomb_wave: true,
        };
        prefs.save(&connection, false);
        let restored = Preferences::load(&connection, false);
        assert_eq!(restored.style, Style::Floating);
        assert_eq!(restored.source, "album:42");
        assert_eq!(restored.seconds, 14);
        assert!(!restored.shuffle);
        assert!(restored.shuffle_tiles);
        assert_eq!(restored.mosaic_tiles, 24);
        assert_eq!(restored.picasa_transition, PicasaTransition::Crossfade);
        assert_eq!(restored.transition_ms, 1700);
        assert!((restored.movement_speed - 1.75).abs() < f64::EPSILON);
        assert!(restored.captions);
        assert!(restored.clock);
        assert!(restored.exclude_portraits);
        assert_eq!(restored.music, prefs.music);
        assert!(!restored.follow_music);
        assert!(restored.honeycomb_wave);
        let another = Preferences {
            clock: false,
            style: Style::Fade,
            ..prefs
        };
        another.save(&connection, false);
        let restored = Preferences::load(&connection, false);
        assert_eq!(restored.style, Style::Fade);
        assert!(!restored.clock);
        assert!(restored.captions);
    }

    #[test]
    fn tile_defaults_follow_the_saved_style_and_preserve_custom_counts() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        for (style, expected) in [
            ("flying", 30),
            ("photo-drift", 30),
            ("floating", 12),
            ("pile", 6),
            ("mosaic", 6),
            ("grid", 6),
        ] {
            db::set_setting(&connection, STYLE_KEY, style).unwrap();
            assert_eq!(
                Preferences::load(&connection, false).mosaic_tiles,
                expected,
                "{style}"
            );
        }
        db::set_setting(&connection, MOSAIC_TILES_KEY, "17").unwrap();
        assert_eq!(Preferences::load(&connection, false).mosaic_tiles, 17);
    }

    #[test]
    fn a_theme_with_its_own_style_gets_that_styles_tiles() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let load = |own| {
            let prefs = Preferences::load(&connection, own);
            (prefs.style, prefs.mosaic_tiles)
        };
        let mut prefs = Preferences::load(&connection, false);
        (prefs.style, prefs.mosaic_tiles) = (Style::Mosaic, 10_000);
        prefs.save(&connection, false);
        assert_eq!(load(true), (Style::Mosaic, 10_000), "no own style yet");

        (prefs.style, prefs.mosaic_tiles) = (Style::Grid, 30);
        prefs.save(&connection, true);
        assert_eq!(load(false), (Style::Mosaic, 10_000));
        assert_eq!(load(true), (Style::Grid, 30));
    }

    #[test]
    fn tile_counts_persist_independently_by_style() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let mut mosaic = Preferences::load(&connection, false);
        mosaic.mosaic_tiles = 42;
        mosaic.save(&connection, false);
        let grid = Preferences {
            style: Style::Grid,
            mosaic_tiles: 9,
            ..mosaic.clone()
        };
        grid.save(&connection, false);
        db::set_setting(&connection, STYLE_KEY, Style::Mosaic.key()).unwrap();
        assert_eq!(Preferences::load(&connection, false).mosaic_tiles, 42);
        db::set_setting(&connection, STYLE_KEY, Style::Grid.key()).unwrap();
        assert_eq!(Preferences::load(&connection, false).mosaic_tiles, 9);
    }

    #[test]
    fn ten_thousand_repeated_tiles_replace_failed_photos_after_remaining_photos_load() {
        let mut player = Player::new(Style::Mosaic, 2, 3, false, MAX_WALL_TILES);
        assert_eq!(player.slots.len(), MAX_WALL_TILES);
        player.receive(ImageResult {
            index: 0,
            high_quality: true,
            pixels: None,
        });
        player.receive(ImageResult {
            index: 1,
            high_quality: true,
            pixels: Some(Pixels {
                width: 1,
                height: 1,
                data: vec![20, 30, 40, 255],
            }),
        });
        player.prefetch(&mpsc::channel().0);
        assert!(player.slots.iter().all(|id| *id == 1));
    }

    #[test]
    fn default_screensaver_timings_leave_time_between_transitions() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let prefs = Preferences::load(&connection, false);
        assert_eq!(prefs.seconds, 3);
        assert_eq!(prefs.transition_ms, 900);
        prefs.save(&connection, false);
        assert_eq!(Preferences::load(&connection, false).transition_ms, 900);
    }

    #[test]
    fn screensaver_background_colour_is_saved_and_defaults_to_style_background() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let mut prefs = Preferences::load(&connection, false);
        assert_eq!(prefs.background_colour, None);
        prefs.background_colour = Some([18, 52, 86]);
        prefs.save(&connection, false);
        assert_eq!(
            Preferences::load(&connection, false).background_colour,
            Some([18, 52, 86])
        );
    }

    #[test]
    fn portrait_filter_uses_visible_rotation_and_crop() {
        assert_eq!(
            displayed_is_portrait(Some(4000), Some(6000), 0, ""),
            Some(true)
        );
        assert_eq!(
            displayed_is_portrait(Some(4000), Some(6000), 90, ""),
            Some(false)
        );
        assert_eq!(
            displayed_is_portrait(Some(4000), Some(4000), 0, ""),
            Some(false)
        );
        assert_eq!(displayed_is_portrait(None, Some(6000), 0, ""), None);
        let mut recipe = edit::EditRecipe::default();
        recipe.crop = edit::model::CropRect {
            left: 0.3,
            top: 0.0,
            right: 0.7,
            bottom: 1.0,
        };
        assert_eq!(
            displayed_is_portrait(Some(4000), Some(3000), 0, &recipe.encode()),
            Some(true)
        );
    }

    #[test]
    fn portrait_filter_checks_decoded_photos_when_metadata_is_unknown() {
        let pixels = |width, height| Pixels {
            width,
            height,
            data: vec![255; (width * height * 4) as usize],
        };
        assert!(accept_orientation(pixels(2, 3), true).is_none());
        assert!(accept_orientation(pixels(3, 2), true).is_some());
        assert!(accept_orientation(pixels(2, 2), true).is_some());
        assert!(accept_orientation(pixels(2, 3), false).is_some());
    }

    #[test]
    fn horizontal_style_picker_labels_and_previews_are_distinct() {
        let styles = Style::CHOICES;
        let mut labels = HashSet::new();
        for style in styles {
            assert!(!style.label().is_empty());
            assert!(!style.subtitle().is_empty());
            assert!(labels.insert(style.label()));
        }
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn screensaver_settings_measure_without_gtk_warnings() {
        libadwaita::init().unwrap();
        let parent = adw::ApplicationWindow::builder().build();
        let connection = Rc::new(RefCell::new(Connection::open_in_memory().unwrap()));
        open(&parent, connection, Vec::new(), false);
        let dialog = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .find(|window| window.title().as_deref() == Some("PIC Screensaver"))
            .unwrap();
        let body = dialog.child().unwrap();
        let main_row = body.first_child().unwrap().next_sibling().unwrap();
        for width in [840, 888, 920] {
            main_row.measure(gtk::Orientation::Vertical, width);
        }
        dialog.close();
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn background_colour_is_last_display_row_with_one_swatch() {
        fn find_label(widget: &gtk::Widget, text: &str) -> Option<gtk::Widget> {
            if widget
                .downcast_ref::<gtk::Label>()
                .is_some_and(|label| label.text() == text)
            {
                return Some(widget.clone());
            }
            let mut child = widget.first_child();
            while let Some(current) = child {
                if let Some(found) = find_label(&current, text) {
                    return Some(found);
                }
                child = current.next_sibling();
            }
            None
        }
        libadwaita::init().unwrap();
        let parent = adw::ApplicationWindow::builder().build();
        open(
            &parent,
            Rc::new(RefCell::new(Connection::open_in_memory().unwrap())),
            Vec::new(),
            false,
        );
        let dialog = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .find(|window| window.title().as_deref() == Some("PIC Screensaver"))
            .unwrap();
        let label = find_label(dialog.upcast_ref(), "Background colour").unwrap();
        let row = label.parent().unwrap();
        assert!(
            row.next_sibling().is_none(),
            "background must be the last display row"
        );
        let control = label.next_sibling().unwrap();
        assert!(
            control.is::<gtk::Button>(),
            "the colour swatch must be the only control"
        );
        assert!(control.next_sibling().is_none());
        let clock = find_label(dialog.upcast_ref(), "Clock")
            .unwrap()
            .next_sibling()
            .unwrap();
        for orientation in [gtk::Orientation::Horizontal, gtk::Orientation::Vertical] {
            assert_eq!(
                control.measure(orientation, -1).1,
                clock.measure(orientation, -1).1
            );
        }
        dialog.close();
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn reset_restores_dialog_defaults_without_saving() {
        fn find(
            widget: &gtk::Widget,
            matches: &dyn Fn(&gtk::Widget) -> bool,
        ) -> Option<gtk::Widget> {
            if matches(widget) {
                return Some(widget.clone());
            }
            let mut child = widget.first_child();
            while let Some(current) = child {
                if let Some(found) = find(&current, matches) {
                    return Some(found);
                }
                child = current.next_sibling();
            }
            None
        }
        libadwaita::init().unwrap();
        let connection = Rc::new(RefCell::new(Connection::open_in_memory().unwrap()));
        connection
            .borrow()
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        db::set_setting(&connection.borrow(), STYLE_KEY, "fade").unwrap();
        db::set_setting(&connection.borrow(), CLOCK_KEY, "true").unwrap();
        db::set_setting(&connection.borrow(), DURATION_KEY, "20").unwrap();
        let parent = adw::ApplicationWindow::builder().build();
        open(&parent, Rc::clone(&connection), vec![42], false);
        let dialog = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .find(|window| window.title().as_deref() == Some("PIC Screensaver"))
            .unwrap();
        let root = dialog.upcast_ref();
        let reset = find(root, &|widget| {
            widget
                .downcast_ref::<gtk::Button>()
                .is_some_and(|button| button.label().as_deref() == Some("Reset"))
        })
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
        assert_eq!(
            reset
                .prev_sibling()
                .unwrap()
                .downcast::<gtk::Button>()
                .unwrap()
                .label()
                .as_deref(),
            Some("Cancel")
        );
        assert_eq!(
            reset
                .next_sibling()
                .unwrap()
                .downcast::<gtk::Button>()
                .unwrap()
                .label()
                .as_deref(),
            Some("Start")
        );
        reset.emit_clicked();
        let label = |text: &str| {
            find(root, &|widget| {
                widget
                    .downcast_ref::<gtk::Label>()
                    .is_some_and(|label| label.text() == text)
            })
            .unwrap()
        };
        let clock = label("Clock")
            .next_sibling()
            .unwrap()
            .downcast::<gtk::Switch>()
            .unwrap();
        assert!(!clock.is_active());
        let interval = label("Change every")
            .next_sibling()
            .unwrap()
            .first_child()
            .unwrap()
            .downcast::<gtk::Scale>()
            .unwrap();
        assert_eq!(interval.value(), 3.0);
        let duration = label("Duration")
            .next_sibling()
            .unwrap()
            .first_child()
            .unwrap()
            .downcast::<gtk::Scale>()
            .unwrap();
        assert_eq!(duration.value(), 0.9);
        assert!(find(root, &|widget| widget
            .downcast_ref::<gtk::Label>()
            .is_some_and(|label| label.text() == Style::Mosaic.subtitle()))
        .is_some());
        let source = label("Photos")
            .next_sibling()
            .unwrap()
            .downcast::<gtk::DropDown>()
            .unwrap();
        assert_eq!(source.selected(), 0);
        for (style, expected) in [
            (Style::Flying, 30.0),
            (Style::PhotoDrift, 30.0),
            (Style::Floating, 12.0),
            (Style::PicturePile, 6.0),
            (Style::Grid, 6.0),
            (Style::Mosaic, 6.0),
        ] {
            let button = find(root, &|widget| {
                widget
                    .downcast_ref::<gtk::ToggleButton>()
                    .is_some_and(|button| {
                        button.tooltip_text().as_deref() == Some(style.subtitle())
                    })
            })
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap();
            button.emit_clicked();
            let tiles = label("Tiles")
                .next_sibling()
                .unwrap()
                .last_child()
                .unwrap()
                .downcast::<gtk::SpinButton>()
                .unwrap();
            assert_eq!(tiles.value(), expected, "{style:?}");
        }
        assert_eq!(
            db::setting(&connection.borrow(), STYLE_KEY)
                .unwrap()
                .as_deref(),
            Some("fade")
        );
        dialog.close();
    }

    #[test]
    fn matrix_rain_does_not_need_a_photo_source() {
        assert!(!Style::MatrixRain.uses_photos());
        assert!(Style::MatrixKenBurns.uses_photos());
    }

    #[test]
    fn matrix_styles_are_available_in_every_theme() {
        assert!(Style::CHOICES.contains(&Style::MatrixRain));
        assert!(Style::CHOICES.contains(&Style::MatrixKenBurns));
        for _ in 0..100 {
            assert!(Style::CHOICES.contains(&Style::Surprise.resolved()));
        }
    }

    #[test]
    fn surprise_includes_both_matrix_styles_in_every_theme() {
        let choices = Style::surprise_choices();
        assert!(choices.contains(&Style::MatrixRain));
        assert!(choices.contains(&Style::MatrixKenBurns));
        assert!(!choices.contains(&Style::Surprise));
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn style_picker_shows_both_matrix_thumbnails_in_every_theme() {
        libadwaita::init().unwrap();
        let (picker, selected) = style_picker(Style::Mosaic, |_| {});
        for (column, style) in [(1, Style::MatrixRain), (2, Style::MatrixKenBurns)] {
            let button = picker
                .child_at(column, 2)
                .unwrap()
                .downcast::<gtk::ToggleButton>()
                .unwrap();
            assert_eq!(button.tooltip_text().as_deref(), Some(style.subtitle()));
            let content = button.child().unwrap();
            assert!(content.first_child().unwrap().is::<gtk::DrawingArea>());
            button.emit_clicked();
            assert_eq!(selected.get(), style);
        }
    }

    #[test]
    fn matrix_style_keys_round_trip() {
        for key in ["matrix-rain", "matrix-ken-burns"] {
            let style = Style::from_saved(key);
            assert_eq!(style.key(), key);
            assert!(style.single_photo());
        }
    }

    #[test]
    fn slides_leave_out_portraits_and_trashed_photos() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        for (id, width, height, trashed) in [(1, 30, 20, 0), (2, 20, 30, 0), (3, 30, 20, 1)] {
            connection
                .execute(
                    "INSERT INTO photos(id,path,width,height,trashed) VALUES(?1,?2,?3,?4,?5)",
                    rusqlite::params![id, format!("/p/{id}.jpg"), width, height, trashed],
                )
                .unwrap();
        }
        let shown = |exclude_portraits| {
            let mut paths: Vec<String> = Source::All
                .slides(&connection, exclude_portraits, true)
                .unwrap()
                .into_iter()
                .map(|slide| slide.path)
                .collect();
            paths.sort();
            paths
        };
        assert_eq!(shown(false), ["/p/1.jpg", "/p/2.jpg"]);
        assert_eq!(shown(true), ["/p/1.jpg"]);
    }

    #[test]
    fn style_and_source_keys_are_stable() {
        assert_eq!(Style::from_saved("iphoto"), Style::IPhoto);
        assert_eq!(Style::from_saved("picasa"), Style::Mosaic);
        assert_eq!(Style::from_saved("pile"), Style::PicturePile);
        assert_eq!(Style::Surprise.key(), "surprise");
        for style in Style::CHOICES {
            assert_eq!(Style::from_saved(style.key()), style);
            assert!(Style::CHOICES.contains(&style.resolved()));
        }
        assert!(!Style::Surprise.resolved().eq(&Style::Surprise));
        assert_eq!(Source::Selected(vec![1, 2]).key(), "selected");
        assert_eq!(Source::Album(42).key(), "album:42");
        assert_eq!(Source::Folder(3).key(), "folder:3");
    }
    #[test]
    fn picasa_transition_persists_and_flip_has_edge_on_midpoint() {
        assert_eq!(PicasaTransition::from_saved("flip"), PicasaTransition::Flip);
        assert_eq!(
            PicasaTransition::from_saved("crossfade"),
            PicasaTransition::Crossfade
        );
        assert_eq!(PicasaTransition::from_saved("cut"), PicasaTransition::Cut);
        assert_eq!(
            PicasaTransition::from_saved("unknown"),
            PicasaTransition::Crossfade
        );
        for (index, mode) in [
            (0, PicasaTransition::Flip),
            (1, PicasaTransition::Crossfade),
            (2, PicasaTransition::Cut),
        ] {
            assert_eq!(PicasaTransition::from_dropdown(index), mode);
            assert_eq!(PicasaTransition::from_saved(mode.key()), mode);
            assert_eq!(mode.dropdown_index(), index);
        }
        let flip = PicasaTransition::Flip;
        assert_eq!(flip.flip_width(0.0), 1.0);
        assert!(flip.flip_width(0.5) <= 0.026);
        assert_eq!(flip.flip_width(1.0), 1.0);
        assert_eq!(PicasaTransition::Cut.flip_width(0.5), 1.0);
    }

    #[test]
    fn missing_cached_preview_does_not_mark_original_failed() {
        let mut player = Player::new(Style::Mosaic, 12, 6, false, 6);
        player.receive(ImageResult {
            index: 0,
            high_quality: false,
            pixels: None,
        });
        assert!(!player.failed.contains(&0));
        player.receive(ImageResult {
            index: 0,
            high_quality: true,
            pixels: None,
        });
        assert!(player.failed.contains(&0));
    }

    #[test]
    fn mosaic_loading_does_not_scan_ahead_while_previews_are_pending() {
        let mut player = Player::new(Style::Mosaic, 5400, 6, false, 10);
        let (tx, rx) = mpsc::channel();
        for _ in 0..200 {
            player.prefetch(&tx);
        }
        let queued: Vec<usize> = rx.try_iter().collect();
        assert_eq!(player.preload_cursor, 10);
        assert_eq!(player.backfill_cursor, 10);
        assert_eq!(queued.len(), 13);
        assert_eq!(queued, (0..13).collect::<Vec<_>>());
        assert!(player.backfill_pending.is_empty());
    }

    #[test]
    fn failed_mosaic_tiles_backfill_one_request_at_a_time() {
        let mut player = Player::new(Style::Mosaic, 5400, 6, false, 10);
        let (tx, rx) = mpsc::channel();
        player.prefetch(&tx);
        assert_eq!(rx.try_iter().count(), 13);
        // This tile is definitively unavailable (cache AND original failed).
        player.receive(ImageResult {
            index: 3,
            high_quality: true,
            pixels: None,
        });
        for _ in 0..120 {
            player.prefetch(&tx);
        }
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![13]);
        assert_eq!(player.backfill_pending.len(), 1);
        assert_eq!(player.backfill_cursor, 14);
        // Once candidate 13 finishes without a preview, allow precisely one
        // subsequent replacement request rather than a library-wide scan.
        player.receive(ImageResult {
            index: 13,
            high_quality: true,
            pixels: None,
        });
        player.prefetch(&tx);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![14]);
    }

    #[test]
    fn lookahead_photo_cannot_displace_pending_mosaic_tile() {
        let mut player = Player::new(Style::Mosaic, 250, 6, false, 100);
        // Initial tiles 0..99 have not completed loading, but are not failed.
        player.prefetch(&mpsc::channel().0);
        assert_eq!(player.failed_slot_for_backfill(100), None);
        assert_eq!(player.failed_slot_for_backfill(101), None);
        assert_eq!(player.failed_slot_for_backfill(102), None);
        assert_eq!(player.slots, (0..100).collect::<Vec<_>>());
    }

    #[test]
    fn replacement_requires_real_failure_and_explicit_backfill() {
        let mut player = Player::new(Style::Mosaic, 150, 6, false, 6);
        // A speculative decode of photo 6 is not permission to change a tile.
        player.failed.insert(2);
        assert_eq!(player.failed_slot_for_backfill(6), None);
        player.backfill_pending.insert(8);
        assert_eq!(player.failed_slot_for_backfill(8), Some(2));
        // A successful preview (if present) would protect the old tile.
        player.failed.remove(&2);
        assert_eq!(player.failed_slot_for_backfill(8), None);
    }

    #[test]
    fn original_upgrade_is_not_resubmitted_after_cache_phase() {
        let mut player = Player::new(Style::Mosaic, 200, 6, false, 10);
        let (tx, rx) = mpsc::channel();
        player.request(107, &tx);
        player.receive(ImageResult {
            index: 107,
            high_quality: false,
            pixels: None,
        });
        for _ in 0..100 {
            player.request(107, &tx);
        }
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![107]);
        assert!(player.requested.contains(&107));
        player.receive(ImageResult {
            index: 107,
            high_quality: true,
            pixels: None,
        });
        assert!(!player.requested.contains(&107));
        assert!(player.failed.contains(&107));
        player.request(107, &tx);
        assert_eq!(rx.try_iter().count(), 0);
    }

    #[test]
    fn picture_pile_waits_for_the_original_but_not_forever() {
        let mut pile = Player::new(Style::PicturePile, 20, 3, false, 6);
        let (tx, _rx) = mpsc::channel();
        pile.request(7, &tx);
        pile.receive(ImageResult {
            index: 7,
            high_quality: false,
            pixels: Some(Pixels {
                width: 1,
                height: 1,
                data: vec![0; 4],
            }),
        });
        assert!(
            pile.available(7) && !pile.ready(7),
            "preview only: still waiting for the original"
        );
        pile.switched_at -= Duration::from_secs(7);
        assert!(pile.ready(7), "slow original: fall back to the preview");
        pile.switched_at = Instant::now();
        pile.receive(ImageResult {
            index: 7,
            high_quality: false,
            pixels: None,
        });
        pile.receive(ImageResult {
            index: 7,
            high_quality: true,
            pixels: None,
        });
        assert!(
            pile.ready(7),
            "original failed for good: the preview is final"
        );
        let mosaic = {
            let mut m = Player::new(Style::Mosaic, 20, 3, false, 6);
            m.request(7, &tx);
            m.receive(ImageResult {
                index: 7,
                high_quality: false,
                pixels: Some(Pixels {
                    width: 1,
                    height: 1,
                    data: vec![0; 4],
                }),
            });
            m
        };
        assert!(!mosaic.ready(7), "walls wait for the original too");
    }

    #[test]
    fn shuffle_preserves_items() {
        let mut values: Vec<usize> = (0..100).collect();
        shuffle(&mut values);
        values.sort_unstable();
        assert_eq!(values, (0..100).collect::<Vec<_>>());
    }
    #[test]
    fn cinematic_motion_uses_pixel_scale_and_varied_directions() {
        for photo_index in 0..8 {
            let (first_scale, first_x, first_y) = cinematic_motion(photo_index, 0.0);
            let (last_scale, last_x, last_y) = cinematic_motion(photo_index, 1.0);
            assert!((first_scale - 1.08).abs() < 1e-8);
            assert!((last_scale - 1.16).abs() < 1e-8);
            assert!(first_x != last_x || first_y != last_y);
            for step in 0..100 {
                let (scale, x, y) = cinematic_motion(photo_index, step as f64 / 100.0);
                assert!((1.08..=1.16).contains(&scale));
                assert!(x.abs() <= 28.1 && y.abs() <= 20.1);
            }
        }
        assert_eq!(smootherstep(0.0), 0.0);
        assert_eq!(smootherstep(1.0), 1.0);
    }
    #[test]
    fn picture_pile_does_not_reorder_an_existing_photo_when_all_are_on_screen() {
        let mut pile = Player::new(Style::PicturePile, 4, 3, false, 10);
        let (tx, _rx) = mpsc::channel();
        pile.switched_at -= Duration::from_secs(5);
        pile.update(&tx);
        assert_eq!(pile.changes, 0);
        assert_eq!(pile.fading_slot, None);
        pile.switched_at -= Duration::from_secs(5);
        pile.update(&tx);
        assert_eq!(pile.changes, 0);
        assert_eq!(pile.fading_slot, None);
        assert_eq!(pile.slots, vec![0, 1, 2, 3, 0, 1, 2, 3, 0, 1]);
    }

    #[test]
    fn photo_interval_and_transition_timing_are_independent() {
        let mut player = Player::new(Style::Fade, 12, 15, false, 6);
        assert_eq!(player.interval, Duration::from_secs(15));
        player.transition = Duration::from_millis(2000);
        player.switched_at = Instant::now() - Duration::from_millis(1000);
        let progress = player.progress();
        assert!((0.45..0.55).contains(&progress));
        assert!(player.elapsed() < player.interval);
    }

    fn wave_player(count: usize) -> Player {
        let mut player = Player::new(Style::Honeycomb, count, 3, false, 4);
        player.turns = vec![1.0, 0.0, 1.0, 0.0];
        player
    }

    #[test]
    fn a_wave_waits_for_all_its_photos_and_then_changes_every_hexagon() {
        let (tx, _rx) = mpsc::channel();
        let mut player = wave_player(12);
        for index in 0..7 {
            load_cinema_test_frame(&mut player, index);
        }
        player.switched_at = Instant::now() - Duration::from_secs(4);
        player.update(&tx);
        assert_eq!(player.slots, [0, 1, 2, 3], "photo 7 is not loaded");
        load_cinema_test_frame(&mut player, 7);
        player.update(&tx);
        assert_eq!(player.slots, [0, 1, 2, 3], "only its preview is");
        player.receive(original(7, true));
        player.update(&tx);
        assert_eq!(player.slots, [4, 5, 6, 7]);
        assert_eq!(player.wave, [0, 1, 2, 3]);
        // The right side turns while the left still waits; then all is done.
        player.switched_at = Instant::now() - Duration::from_millis(700);
        assert!(player.turn(1) > 0.5 && player.turn(0) == 0.0);
        player.switched_at = Instant::now() - Duration::from_millis(2900);
        assert_eq!((player.turn(1), player.turn(0)), (1.0, 1.0));
        player.update(&tx);
        assert!(player.wave.is_empty());
        assert_eq!(player.changes, 1);
    }

    #[test]
    fn waves_go_on_when_bad_photos_leave_just_enough() {
        let (tx, _rx) = mpsc::channel();
        let mut player = wave_player(6);
        for index in 0..4 {
            load_cinema_test_frame(&mut player, index);
        }
        player.failed.extend([4, 5]);
        for shown in [[1, 2, 3, 0], [2, 3, 0, 1], [3, 0, 1, 2]] {
            player.switched_at = Instant::now() - Duration::from_secs(4);
            player.update(&tx);
            assert_eq!(player.slots, shown);
        }
    }

    #[test]
    fn the_opening_loads_before_the_first_wave() {
        let (tx, rx) = mpsc::channel();
        let mut player = Player::new(Style::Honeycomb, 200, 3, false, 60);
        player.turns = vec![0.0; 60];
        for _ in 0..4 {
            player.update(&tx);
        }
        assert!(rx.try_iter().eq(0..60), "nothing of the next wave yet");
        for index in (0..60).filter(|index| *index != 7) {
            player.receive(original(index, true));
        }
        // A bad photo: its stand-in also comes before the next wave.
        player.receive(original(7, false));
        player.update(&tx);
        assert!(rx.try_iter().eq([60]));
        player.receive(original(60, true));
        player.update(&tx);
        assert_eq!(player.slots[7], 60);
        assert!(rx.try_iter().eq(61..121));
    }

    fn original(index: usize, readable: bool) -> ImageResult {
        ImageResult {
            index,
            high_quality: true,
            pixels: readable.then(|| Pixels {
                width: 1,
                height: 1,
                data: vec![255; 4],
            }),
        }
    }

    #[test]
    fn a_wave_passes_over_bad_photos_and_moves_a_few_photos_on() {
        let (tx, _rx) = mpsc::channel();
        for (count, failed, shown) in [(12, Some(5), [4, 6, 7, 8]), (3, None, [1, 2, 0, 1])] {
            let mut player = wave_player(count);
            for index in (0..count).filter(|index| Some(*index) != failed) {
                load_cinema_test_frame(&mut player, index);
            }
            player.failed.extend(failed);
            player.switched_at = Instant::now() - Duration::from_secs(4);
            player.update(&tx);
            assert_eq!(player.slots, shown);
        }
    }

    /// With music the clock does not change photos, the beat does; the photo
    /// then stays and appears for as long as the music says.
    #[test]
    fn with_music_photos_change_on_the_beat_and_not_by_the_clock() {
        let (tx, _rx) = mpsc::channel();
        let mut player = Player::new(Style::IPhoto, 3, 3, false, 6);
        for index in 0..3 {
            load_cinema_test_frame(&mut player, index);
        }
        player.update(&tx);
        player.switched_at = Instant::now() - Duration::from_secs(20);
        let quiet = Moment {
            change: false,
            hold: 5.0,
            transition: 0.5,
            flow: 1.0,
        };
        player.beat = Some(quiet);
        player.update(&tx);
        assert_eq!(player.changes, 0);
        player.beat = Some(Moment {
            change: true,
            ..quiet
        });
        player.update(&tx);
        assert_eq!((player.changes, player.current), (1, 1));
        assert_eq!(player.hold, Duration::from_secs(5));
        assert_eq!(player.transition, Duration::from_millis(500));
        // Another beat while that photo is still appearing.
        player.update(&tx);
        assert_eq!(player.changes, 1);
        // The music is gone: the clock and the user's own transition again.
        player.beat = None;
        player.switched_at = Instant::now() - Duration::from_secs(4);
        player.update(&tx);
        assert_eq!((player.changes, player.hold), (2, player.interval));
        assert_eq!(
            player.transition,
            Duration::from_millis(DEFAULT_TRANSITION_MS as u64)
        );
    }

    #[test]
    fn pause_freezes_and_resume_restores_player_timing() {
        let mut player = Player::new(Style::IPhoto, 6, 6, false, 6);
        player.switched_at = Instant::now() - Duration::from_millis(450);
        assert!(player.pause_or_resume());
        let elapsed = player.elapsed();
        // Pretend the pause has lasted 5s. Presentation time should still
        // be near 450ms once playback resumes, rather than jumping slides.
        // Advance the simulated clock by five seconds for *both* instants.
        // In real playback Instant::now() advances while paused; moving
        // only paused_at backwards would make switched_at appear in future.
        player.switched_at -= Duration::from_secs(5);
        player.paused_at = Some(Instant::now() - Duration::from_secs(5));
        assert!(!player.pause_or_resume());
        let resumed = player.elapsed();
        assert!(resumed.abs_diff(elapsed) < Duration::from_millis(100));
        assert!(player.paused_at.is_none());
    }

    fn load_cinema_test_frame(player: &mut Player, index: usize) {
        player.receive(ImageResult {
            index,
            high_quality: false,
            pixels: Some(Pixels {
                width: 1,
                height: 1,
                data: vec![255; 4],
            }),
        });
    }

    #[test]
    fn cinema_starts_its_interval_when_the_first_image_arrives() {
        let mut player = Player::new(Style::IPhoto, 3, 6, false, 6);
        let (tx, _rx) = mpsc::channel();
        player.switched_at -= Duration::from_secs(20);
        player.update(&tx);
        assert!(!player.started);
        load_cinema_test_frame(&mut player, 0);
        load_cinema_test_frame(&mut player, 1);
        player.update(&tx);
        assert!(player.started);
        assert_eq!(player.current, 0);
        assert!(player.elapsed() < Duration::from_secs(1));
        player.switched_at -= Duration::from_secs(7);
        player.update(&tx);
        assert_eq!(player.current, 1);
    }

    #[test]
    fn cinema_does_not_restart_the_only_usable_photo() {
        for count in [1, 4] {
            let mut player = Player::new(Style::IPhoto, count, 6, false, 6);
            let (tx, _rx) = mpsc::channel();
            load_cinema_test_frame(&mut player, 0);
            player.failed.extend(1..count);
            player.update(&tx);
            player.switched_at -= Duration::from_secs(7);
            let before = player.switched_at;
            for _ in 0..5 {
                player.update(&tx);
            }
            assert_eq!(player.switched_at, before);
            assert_eq!(player.changes, 0);
            assert_eq!(player.previous, None);
        }
    }

    #[test]
    fn cinema_skips_failed_initial_photos_without_consuming_display_time() {
        let mut player = Player::new(Style::IPhoto, 4, 6, false, 6);
        let (tx, _rx) = mpsc::channel();
        player.failed.extend([0, 1]);
        player.switched_at -= Duration::from_secs(20);
        load_cinema_test_frame(&mut player, 2);
        player.update(&tx);
        assert!(player.started);
        assert_eq!(player.current, 2);
        assert!(player.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn player_paces_changes() {
        let player = Player::new(Style::IPhoto, 5, 6, true, DEFAULT_MOSAIC_TILES);
        assert_eq!(player.current, 0);
        assert_eq!(player.next, 1);
        assert_eq!(player.interval, Duration::from_secs(6));
        assert_eq!(
            Player::new(Style::Mosaic, 20, 3, true, DEFAULT_MOSAIC_TILES)
                .slots
                .len(),
            6
        );
        let ordered = Player::new(Style::Mosaic, 20, 3, false, DEFAULT_MOSAIC_TILES);
        assert_eq!(ordered.tile_order, (0..6).collect::<Vec<_>>());
        let shuffled = Player::new(Style::PicturePile, 20, 3, true, DEFAULT_MOSAIC_TILES);
        let mut positions = shuffled.tile_order.clone();
        positions.sort_unstable();
        assert_eq!(positions, (0..DEFAULT_MOSAIC_TILES).collect::<Vec<_>>());
    }

    #[test]
    fn outgoing_frames_are_released_when_the_transition_finishes() {
        let mut mosaic = Player::new(Style::Mosaic, 20, 12, false, 6);
        mosaic.fading_slot = Some((2, 0));
        mosaic.switched_at = Instant::now() - Duration::from_secs(3);
        let (tx, _rx) = mpsc::channel();
        mosaic.update(&tx);
        assert!(mosaic.fading_slot.is_none());

        let mut cinema = Player::new(Style::IPhoto, 8, 12, true, 6);
        cinema.previous = Some(0);
        cinema.current = 1;
        cinema.switched_at = Instant::now() - Duration::from_secs(3);
        cinema.update(&tx);
        assert!(cinema.previous.is_none());
    }

    #[test]
    fn mosaic_tile_count_affects_mosaic_not_picture_pile() {
        for n in [1, 6, 9, 12, 18, 24, 30, 60, 100, 250, 1000] {
            let mosaic = Player::new(Style::Mosaic, 2000, 5, true, n);
            assert_eq!(mosaic.slots.len(), n);
            assert_eq!(mosaic.next, n);
            assert_eq!(mosaic.tile_order.len(), n);
            let pile = Player::new(Style::PicturePile, 100, 5, true, n);
            assert_eq!(pile.slots.len(), n.clamp(1, PRINT_MAX_SLOTS));
        }
        let few = Player::new(Style::Mosaic, 3, 5, false, 30);
        assert_eq!(few.slots.len(), 30);
        assert_eq!(few.next, 3);
        assert_eq!(Player::new(Style::Mosaic, 100, 5, false, 1).slots.len(), 1);
        assert_eq!(Player::new(Style::Grid, 200, 5, false, 12).slots.len(), 12);
        assert_eq!(
            Player::new(Style::Floating, 200, 5, false, 12).slots.len(),
            12
        );
        assert_eq!(
            Player::new(Style::Floating, 200, 5, false, 5000)
                .slots
                .len(),
            PRINT_MAX_SLOTS
        );
        assert_eq!(
            Player::new(Style::PhotoDrift, 200, 5, false, 5000)
                .slots
                .len(),
            PRINT_MAX_SLOTS
        );
        assert!(Player::new(Style::Fade, 200, 5, false, 12).slots.is_empty());
        assert_eq!(
            Player::new(Style::PicturePile, 200, 5, false, 12)
                .slots
                .len(),
            12
        );
        assert_eq!(
            Player::new(Style::PicturePile, 3, 5, false, 12).slots.len(),
            12
        );
        assert_eq!(
            Player::new(Style::Mosaic, 2000, 5, false, 1500).slots.len(),
            1500
        );
        assert_eq!(
            Player::new(Style::Mosaic, 100, 5, false, usize::MAX)
                .slots
                .len(),
            MAX_WALL_TILES
        );
    }

    #[test]
    fn multi_photo_styles_repeat_small_collections_to_fill_slots() {
        for style in [
            Style::Mosaic,
            Style::Grid,
            Style::PicturePile,
            Style::Floating,
            Style::PhotoDrift,
            Style::Flying,
        ] {
            let player = Player::new(style, 3, 5, false, 12);
            assert_eq!(
                player.slots,
                vec![0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2],
                "{style:?}"
            );
        }
        assert_eq!(
            Player::new(Style::Mosaic, 1, 5, false, 10_000).slots.len(),
            10_000
        );
        assert!(Player::new(Style::Mosaic, 0, 5, false, 10_000)
            .slots
            .is_empty());
    }

    #[test]
    fn repeated_slots_replace_failed_photos_with_available_ones() {
        let mut player = Player::new(Style::Mosaic, 2, 5, false, 6);
        player.receive(ImageResult {
            index: 0,
            high_quality: true,
            pixels: None,
        });
        player.receive(ImageResult {
            index: 1,
            high_quality: true,
            pixels: Some(Pixels {
                width: 1,
                height: 1,
                data: vec![0, 0, 0, 255],
            }),
        });
        player.prefetch(&mpsc::channel().0);
        assert_eq!(player.slots, vec![1; 6]);
    }

    #[test]
    fn flying_photos_is_a_library_style_with_a_bounded_flight_field() {
        assert_eq!(Style::from_saved("flying"), Style::Flying);
        assert_eq!(Style::Flying.key(), "flying");
        assert_eq!(Style::Flying.label(), "Flying Photos");
        assert!(Style::Flying.uses_photos());
        assert!(!Style::Flying.single_photo());
        // Player slots are the prints in the air, capped so live textures stay
        // bounded, with repeated photos when the library is smaller.
        assert_eq!(
            Player::new(Style::Flying, 500, 6, false, 999).slots.len(),
            FLY_MAX_SLOTS
        );
        assert_eq!(Player::new(Style::Flying, 500, 6, false, 4).slots.len(), 4);
        assert_eq!(Player::new(Style::Flying, 3, 6, false, 6).slots.len(), 6);
        // Surprise Me must be able to pick the new style.
        let mut picked = false;
        for _ in 0..400 {
            if Style::Surprise.resolved() == Style::Flying {
                picked = true;
                break;
            }
        }
        assert!(picked, "Surprise Me ignores Flying Photos");
    }
}
