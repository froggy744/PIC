//! "Design your own" in Settings > Themes: the themes whose colours the user
//! picks (`accent: user`, `surfaces: user`), one at a time, beside a small
//! picture of PIC in those colours.
//!
//! A pick is saved for its theme at once and shown in the picture; PIC itself
//! changes only while that theme is in use.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gtk::gdk::RGBA;
use gtk::gdk_pixbuf::Pixbuf;
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::prelude::*;

use super::one_line::one_line;
use super::theme_preview::{self, PreviewColours};
use crate::css::accent::{parse, to_hex};
use crate::css::theme_discovery::DiscoveredTheme;
use crate::window::theme::{ThemeEngine, UserColour};

const COLUMNS: usize = 6;

/// The user's own photos in the picture, kept while Settings lives.
pub(super) type PreviewPhotos = Rc<RefCell<Vec<Pixbuf>>>;

/// The section for `themes`, each with a radio choice in `leader`'s group.
/// `selected` runs after one of them was put to use.
pub(super) fn section(
    engine: &Rc<ThemeEngine>,
    themes: &[DiscoveredTheme],
    leader: &mut Option<gtk::CheckButton>,
    photos: &PreviewPhotos,
    database: Option<PathBuf>,
    selected: &Rc<dyn Fn()>,
) -> gtk::Box {
    let section = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let title = gtk::Label::new(Some("Design your own"));
    title.set_xalign(0.0);
    title.add_css_class("settings-section-title");
    let switch = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    switch.add_css_class("theme-design-switch");
    let header = one_line(&title, &switch, 6);
    section.append(&header);

    let stack = gtk::Stack::new();
    stack.add_css_class("theme-design");
    let mut first: Option<gtk::ToggleButton> = None;
    let shown = themes
        .iter()
        .position(|theme| theme.id == engine.active_id())
        .unwrap_or(0);
    for (index, theme) in themes.iter().enumerate() {
        // The radio choice behind "Use": never shown, it ties this section
        // to the theme tiles, which turn off when it turns on.
        let check = gtk::CheckButton::new();
        check.set_visible(false);
        match leader.as_ref() {
            Some(leader) => check.set_group(Some(leader)),
            None => *leader = Some(check.clone()),
        }
        check.set_active(theme.id == engine.active_id());
        section.append(&check);

        let page = theme_page(engine, theme, &check, photos, selected);
        stack.add_child(&page);
        // "Studio Colours" is simply Studio here: the colours are the point.
        let name = theme.name.strip_suffix(" Colours").unwrap_or(&theme.name);
        let tab = gtk::ToggleButton::with_label(name);
        tab.set_group(first.as_ref());
        first.get_or_insert_with(|| tab.clone());
        {
            let (stack, page) = (stack.downgrade(), page.downgrade());
            tab.connect_toggled(move |tab| {
                if let (true, Some(stack), Some(page)) =
                    (tab.is_active(), stack.upgrade(), page.upgrade())
                {
                    stack.set_visible_child(&page);
                }
            });
        }
        switch.append(&tab);
        if index == shown {
            tab.set_active(true);
            stack.set_visible_child(&page);
        }
    }
    switch.set_visible(themes.len() > 1);
    section.append(&stack);

    // Only once the page is looked at: Settings opens on another one.
    let (photos, asked) = (photos.clone(), Cell::new(false));
    stack.connect_map(move |stack| {
        let Some(database) = database.clone().filter(|_| !asked.replace(true)) else {
            return;
        };
        let (photos, stack) = (photos.clone(), stack.downgrade());
        crate::background_job::run(
            move || theme_preview::library_photos(&database),
            move |found| {
                let found: Vec<Pixbuf> = match found {
                    Ok(found) => found.into_iter().map(theme_preview::pixbuf).collect(),
                    Err(error) => {
                        eprintln!("Theme preview: no photos: {error}");
                        return;
                    }
                };
                photos.replace(found);
                if let Some(stack) = stack.upgrade() {
                    let mut page = stack.first_child();
                    while let Some(shown) = page {
                        if let Some(picture) = shown.first_child() {
                            picture.queue_draw();
                        }
                        page = shown.next_sibling();
                    }
                }
            },
        );
    });
    section
}

/// One theme: the picture, its colour choices, Reset and Use.
fn theme_page(
    engine: &Rc<ThemeEngine>,
    theme: &DiscoveredTheme,
    check: &gtk::CheckButton,
    photos: &PreviewPhotos,
    selected: &Rc<dyn Fn()>,
) -> gtk::Box {
    let read_colours = {
        let (engine, theme) = (engine.clone(), theme.clone());
        move || PreviewColours::of(&super::themed_css(&engine, &theme), &theme.manifest)
    };
    let colours = Rc::new(Cell::new(read_colours()));
    let picture = gtk::DrawingArea::new();
    picture.set_content_width(320);
    picture.set_content_height(236);
    picture.update_property(&[gtk::accessible::Property::Label(&format!(
        "Preview of {}",
        theme.name
    ))]);
    {
        let (colours, photos) = (colours.clone(), photos.clone());
        picture.set_draw_func(move |_, cr, width, height| {
            theme_preview::draw(cr, width, height, &colours.get(), &photos.borrow());
        });
    }

    let side = gtk::Box::new(gtk::Orientation::Vertical, 14);
    let reset = gtk::Button::with_label("Reset");
    reset.set_tooltip_text(Some("Use the theme's own colours"));
    let refresh_reset: Rc<dyn Fn()> = {
        let (engine, theme) = (engine.clone(), theme.clone());
        let (reset, side) = (reset.downgrade(), side.downgrade());
        Rc::new(move || {
            let Some(reset) = reset.upgrade() else {
                return;
            };
            let picked = UserColour::offered_by(&theme)
                .any(|which| engine.user_colour(&theme, which).is_some());
            // Keep the focus here when Reset turns itself off.
            if !picked && reset.has_focus() {
                if let Some(side) = side.upgrade() {
                    side.child_focus(gtk::DirectionType::TabForward);
                }
            }
            reset.set_sensitive(picked);
        })
    };
    let changed: Rc<dyn Fn()> = {
        let (picture, refresh_reset) = (picture.downgrade(), refresh_reset.clone());
        Rc::new(move || {
            colours.set(read_colours());
            refresh_reset();
            if let Some(picture) = picture.upgrade() {
                picture.queue_draw();
            }
        })
    };
    let refreshes: Vec<Rc<dyn Fn()>> = UserColour::offered_by(theme)
        .map(|which| {
            let (choice, refresh) = colour_choice(engine, theme, which, changed.clone());
            side.append(&choice);
            refresh
        })
        .collect();
    refresh_reset();
    {
        let (engine, theme) = (engine.clone(), theme.clone());
        reset.connect_clicked(move |_| {
            for which in UserColour::offered_by(&theme) {
                engine.set_user_colour(&theme, which, None);
            }
            refreshes.iter().for_each(|refresh| refresh());
            changed();
        });
    }

    let mark = gtk::Image::from_icon_name("object-select-symbolic");
    let word = gtk::Label::new(None);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    content.append(&mark);
    content.append(&word);
    let use_button = gtk::Button::new();
    use_button.set_child(Some(&content));
    use_button.add_css_class("suggested-action");
    use_button.set_hexpand(true);
    use_button.set_halign(gtk::Align::End);
    let show_use = {
        let button = use_button.downgrade();
        let (mark, word) = (mark.downgrade(), word.downgrade());
        let name = theme.name.clone();
        move |in_use: bool| {
            let (Some(button), Some(mark), Some(word)) =
                (button.upgrade(), mark.upgrade(), word.upgrade())
            else {
                return;
            };
            mark.set_visible(in_use);
            word.set_label(if in_use { "In use" } else { "Use" });
            let label = if in_use {
                format!("{name} is in use")
            } else {
                format!("Use {name}")
            };
            button.update_property(&[gtk::accessible::Property::Label(&label)]);
            // A statement rather than a button once in use, at full strength.
            button.set_can_target(!in_use);
        }
    };
    show_use(check.is_active());
    {
        let (engine, theme, selected) = (engine.clone(), theme.clone(), selected.clone());
        check.connect_toggled(move |check| {
            if check.is_active() {
                engine.select(&theme);
                selected();
            }
            show_use(check.is_active());
        });
    }
    {
        let check = check.downgrade();
        use_button.connect_clicked(move |_| {
            if let Some(check) = check.upgrade() {
                check.set_active(true);
            }
        });
    }
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    actions.set_vexpand(true);
    actions.set_valign(gtk::Align::End);
    actions.append(&reset);
    actions.append(&use_button);
    side.append(&actions);
    one_line(&picture, &side, 20)
}

/// One colour of a theme: its name, the chosen colour's name, and a dot for
/// the theme's own colour, each ready-made one and a custom one (+). Returns
/// what shows the saved choice again; `changed` runs after a pick.
fn colour_choice(
    engine: &Rc<ThemeEngine>,
    theme: &DiscoveredTheme,
    which: UserColour,
    changed: Rc<dyn Fn()>,
) -> (gtk::Box, Rc<dyn Fn()>) {
    let (title, noun, dialog_title) = match which {
        UserColour::Accent => ("Accent", "accent", "Accent Colour"),
        UserColour::Panel => ("Panels", "panel", "Panel Colour"),
        UserColour::Page => ("Background", "background", "Background Colour"),
    };
    let own = which.own(theme).unwrap_or(RGBA::BLACK);
    let presets = which
        .presets()
        .iter()
        .map(|(name, hex)| (*name, parse(hex).expect("valid preset")));
    let palette: Rc<Vec<(&str, RGBA)>> =
        Rc::new(std::iter::once(("Default", own)).chain(presets).collect());
    let custom = palette.len();

    let choice = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let title = gtk::Label::new(Some(title));
    title.add_css_class("heading");
    title.set_xalign(0.0);
    title.set_hexpand(true);
    let chosen_name = gtk::Label::new(None);
    chosen_name.add_css_class("dim-label");
    header.append(&title);
    header.append(&chosen_name);
    choice.append(&header);

    let grid = gtk::Grid::new();
    grid.set_column_spacing(8);
    grid.set_row_spacing(2);
    let selected = Rc::new(Cell::new(0_usize));
    let custom_colour = Rc::new(Cell::new(None::<RGBA>));
    let mut buttons = Vec::new();
    for index in 0..=custom {
        let dot = gtk::DrawingArea::new();
        dot.set_content_width(32);
        dot.set_content_height(32);
        {
            let colour = palette.get(index).map(|(_, colour)| *colour);
            let (selected, custom_colour) = (selected.clone(), custom_colour.clone());
            dot.set_draw_func(move |area, cr, width, height| {
                let fill = colour.or_else(|| custom_colour.get());
                let plus = colour.is_none();
                draw_dot(
                    cr,
                    (width, height),
                    fill,
                    plus,
                    selected.get() == index,
                    &area.color(),
                );
            });
        }
        let button = gtk::Button::new();
        button.set_child(Some(&dot));
        button.add_css_class("flat");
        button.add_css_class("theme-design-swatch");
        let tip = match palette.get(index) {
            Some((name, _)) => (*name).to_owned(),
            None => format!("Choose any {noun} colour"),
        };
        button.set_tooltip_text(Some(&tip));
        grid.attach(
            &button,
            (index % COLUMNS) as i32,
            (index / COLUMNS) as i32,
            1,
            1,
        );
        buttons.push(button);
    }
    choice.append(&grid);

    let refresh: Rc<dyn Fn()> = {
        let (engine, theme, palette) = (engine.clone(), theme.clone(), palette.clone());
        // Weak: the buttons' own handlers hold this closure.
        let buttons: Vec<_> = buttons.iter().map(|button| button.downgrade()).collect();
        let chosen_name = chosen_name.downgrade();
        Rc::new(move || {
            let picked = engine.user_colour(&theme, which);
            let index = picked.map_or(0, |picked| {
                palette
                    .iter()
                    .position(|(_, preset)| to_hex(preset) == to_hex(&picked))
                    .unwrap_or(custom)
            });
            custom_colour.set(picked.filter(|_| index == custom));
            selected.set(index);
            let name = |index: usize| palette.get(index).map_or("Custom", |(name, _)| *name);
            if let Some(label) = chosen_name.upgrade() {
                label.set_label(name(index));
            }
            for (position, button) in buttons.iter().enumerate() {
                let Some(button) = button.upgrade() else {
                    continue;
                };
                let state = if position == index { ", selected" } else { "" };
                let label = format!("{} {noun}{state}", name(position));
                button.update_property(&[gtk::accessible::Property::Label(&label)]);
                if let Some(dot) = button.child() {
                    dot.queue_draw();
                }
            }
        })
    };
    refresh();

    let pick: Rc<dyn Fn(Option<RGBA>)> = {
        let (engine, theme, refresh) = (engine.clone(), theme.clone(), refresh.clone());
        Rc::new(move |colour| {
            engine.set_user_colour(&theme, which, colour.as_ref());
            refresh();
            changed();
        })
    };
    for (index, button) in buttons.iter().enumerate().take(custom) {
        let pick = pick.clone();
        let colour = (index > 0).then_some(palette[index].1);
        button.connect_clicked(move |_| pick(colour));
    }
    let (engine, theme) = (engine.clone(), theme.clone());
    buttons[custom].connect_clicked(move |button| {
        let dialog = gtk::ColorDialog::new();
        dialog.set_title(dialog_title);
        dialog.set_with_alpha(false);
        let parent = button
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok());
        let initial = engine
            .user_colour(&theme, which)
            .filter(|picked| picked.alpha() > 0.0)
            .unwrap_or(own);
        let pick = pick.clone();
        dialog.choose_rgba(
            parent.as_ref(),
            Some(&initial),
            None::<&gio::Cancellable>,
            move |result: Result<gdk::RGBA, glib::Error>| {
                if let Ok(colour) = result {
                    pick(Some(colour));
                }
            },
        );
    });
    (choice, refresh)
}

/// A colour dot; `ink` is the text colour around it. A ring marks the choice,
/// so it does not rest on colour alone.
fn draw_dot(
    cr: &gtk::cairo::Context,
    (width, height): (i32, i32),
    fill: Option<RGBA>,
    plus: bool,
    chosen: bool,
    ink: &RGBA,
) {
    let (x, y) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
    let see_through = fill.is_some_and(|fill| fill.alpha() == 0.0);
    let fill = fill.filter(|_| !see_through);
    let source = |colour: &RGBA, alpha: f64| {
        let [r, g, b] = [colour.red(), colour.green(), colour.blue()].map(f64::from);
        cr.set_source_rgba(r, g, b, alpha);
    };
    cr.arc(x, y, 11.5, 0.0, std::f64::consts::TAU);
    if let Some(fill) = &fill {
        source(fill, 1.0);
        let _ = cr.fill_preserve();
    }
    // A thin edge, for a colour like the card under it.
    source(ink, if fill.is_some() { 0.35 } else { 0.7 });
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    // The usual sign for no colour: a struck-out empty circle.
    if see_through {
        source(ink, 0.7);
        cr.set_line_width(1.5);
        cr.move_to(x - 7.8, y + 7.8);
        cr.line_to(x + 7.8, y - 7.8);
        let _ = cr.stroke();
    }
    if plus {
        let on_light = |c: &RGBA| 0.2126 * c.red() + 0.7152 * c.green() + 0.0722 * c.blue() > 0.5;
        match &fill {
            Some(fill) if on_light(fill) => source(&RGBA::BLACK, 1.0),
            Some(_) => source(&RGBA::WHITE, 1.0),
            None => source(ink, 1.0),
        }
        cr.set_line_width(1.5);
        cr.move_to(x - 4.0, y);
        cr.line_to(x + 4.0, y);
        cr.move_to(x, y - 4.0);
        cr.line_to(x, y + 4.0);
        let _ = cr.stroke();
    }
    if chosen {
        source(ink, 1.0);
        cr.set_line_width(2.0);
        cr.arc(x, y, 14.5, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
    }
}
