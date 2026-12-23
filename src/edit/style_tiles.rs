//! **Style tiles**: the open photo drawn in every style of the Filters tab,
//! built-in looks and presets alike.
//!
//! A tile is drawn again only when what it would show has changed: its style
//! put on the current edit, without layers, and the library rotation. Nothing
//! is drawn while the tab is away or the photo is still opening.

use super::model::EditRecipe;
use super::photo_proxy::ProxyFeed;
use super::recipe_parts::PAINTED;
use gtk4::prelude::*;
use gtk4::{self as gtk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

pub const TILE_WIDTH: i32 = 88;
pub const PREVIEW_EDGE: i32 = TILE_WIDTH - 4;
/// Pictures are this many times their size on screen, for sharp screens.
const SUPERSAMPLE: u32 = 2;
/// Tiles drawn at a time, so the first of many do not wait for the last.
const AT_ONCE: usize = 12;

pub fn grid() -> gtk::FlowBox {
    let grid = gtk::FlowBox::new();
    grid.set_row_spacing(10);
    grid.set_column_spacing(6);
    grid.set_homogeneous(true);
    grid.set_min_children_per_line(1);
    grid.set_max_children_per_line(5);
    grid.set_selection_mode(gtk::SelectionMode::None);
    grid.add_css_class("filter-grid");
    grid
}

/// A tile's button and the picture in it.
pub fn tile(name: &str) -> (gtk::ToggleButton, gtk::Picture) {
    let button = gtk::ToggleButton::new();
    button.add_css_class("filter-tile");
    button.set_tooltip_text(Some(name));
    button.set_size_request(TILE_WIDTH, -1);
    button.set_hexpand(false);
    button.set_halign(gtk::Align::Start);
    button.set_valign(gtk::Align::Start);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 5);
    content.set_hexpand(false);
    content.set_halign(gtk::Align::Fill);

    // A square, compact preview keeps filter tiles from forcing the sidebar
    // wider than the editing controls need.
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Cover);
    picture.set_can_shrink(true);
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    picture.set_halign(gtk::Align::Fill);
    picture.set_valign(gtk::Align::Fill);
    picture.set_size_request(PREVIEW_EDGE, PREVIEW_EDGE);
    picture.add_css_class("filter-tile-preview");
    picture.set_overflow(gtk::Overflow::Hidden);

    content.append(&picture);

    let label = gtk::Label::new(Some(name));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_justify(gtk::Justification::Center);
    label.set_max_width_chars(9);
    label.add_css_class("filter-tile-label");
    content.append(&label);
    button.set_child(Some(&content));
    (button, picture)
}

struct Tile {
    picture: gtk::Picture,
    style: Box<dyn Fn(&EditRecipe) -> EditRecipe>,
    /// What the picture shows: the edit and the rotation.
    shown: RefCell<Option<(EditRecipe, i32)>>,
}

pub struct StyleTiles {
    proxy: ProxyFeed,
    /// Nothing is drawn while this is off screen.
    seen_with: glib::WeakRef<gtk::Widget>,
    tiles: RefCell<Vec<Rc<Tile>>>,
    drawing: Cell<bool>,
    /// The edit changed while drawing: look at every tile once more.
    again: Cell<bool>,
    waiting: Cell<bool>,
}

impl StyleTiles {
    pub fn new(proxy: ProxyFeed, seen_with: &impl IsA<gtk::Widget>) -> Rc<Self> {
        let tiles = Rc::new(Self {
            proxy,
            seen_with: seen_with.upcast_ref::<gtk::Widget>().downgrade(),
            tiles: RefCell::default(),
            drawing: Cell::new(false),
            again: Cell::new(false),
            waiting: Cell::new(false),
        });
        let weak = Rc::downgrade(&tiles);
        seen_with.connect_map(move |_| {
            if let Some(tiles) = weak.upgrade() {
                tiles.draw();
            }
        });
        tiles
    }

    /// Show the photo in `picture` with its edit changed by `style`.
    pub fn add(&self, picture: gtk::Picture, style: impl Fn(&EditRecipe) -> EditRecipe + 'static) {
        self.tiles.borrow_mut().push(Rc::new(Tile {
            picture,
            style: Box::new(style),
            shown: RefCell::new(None),
        }));
    }

    pub fn clear(&self) {
        self.tiles.borrow_mut().clear();
    }

    /// Draw the tiles that are out of date. Call after every edit; a tile that
    /// failed is tried again.
    pub fn draw(self: &Rc<Self>) {
        if self.drawing.get() {
            self.again.set(true);
        } else {
            self.draw_from(0);
        }
    }

    fn draw_from(self: &Rc<Self>, first: usize) {
        if !self
            .seen_with
            .upgrade()
            .is_some_and(|seen| seen.is_mapped())
        {
            return;
        }
        let Some((edit, rotation)) = self.proxy.on_screen() else {
            self.draw_later();
            return;
        };
        let mut next = first;
        let mut due = Vec::new();
        for tile in self.tiles.borrow().iter().skip(first) {
            if due.len() == AT_ONCE {
                break;
            }
            next += 1;
            let mut styled = (tile.style)(&edit);
            styled.clear(&PAINTED);
            let wanted = Some((styled, rotation));
            if *tile.shown.borrow() != wanted {
                due.push((tile.clone(), wanted));
            }
        }
        if due.is_empty() {
            return;
        }
        let edits = due.iter().flat_map(|(_, wanted)| wanted.clone());
        let edits = edits.map(|(edit, _)| edit).collect();
        let weak = Rc::downgrade(self);
        let edge = PREVIEW_EDGE as u32 * SUPERSAMPLE;
        self.drawing.set(true);
        let started = self.proxy.styles(edits, edge, move |images| {
            let Some(tiles) = weak.upgrade() else {
                return;
            };
            for ((tile, wanted), image) in due.into_iter().zip(images) {
                if let Some(image) = image {
                    tile.picture.set_paintable(paintable(&image).as_ref());
                    tile.shown.replace(wanted);
                }
            }
            tiles.drawing.set(false);
            tiles.draw_from(if tiles.again.take() { 0 } else { next });
        });
        if !started {
            self.drawing.set(false);
            self.draw_later();
        }
    }

    /// The photo is still opening.
    fn draw_later(self: &Rc<Self>) {
        if self.waiting.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(150), move || {
            if let Some(tiles) = weak.upgrade() {
                tiles.waiting.set(false);
                tiles.draw();
            }
        });
    }
}

/// The middle square of `image`, at the tile's own size: at its pixel size the
/// sharper picture would widen the tile.
fn paintable(image: &image::RgbaImage) -> Option<gtk::gdk::Paintable> {
    let (width, height) = image.dimensions();
    let side = width.min(height);
    let (x, y) = ((width - side) / 2, (height - side) / 2);
    let square = image::imageops::crop_imm(image, x, y, side, side).to_image();
    let texture = gtk::gdk::MemoryTexture::new(
        side as i32,
        side as i32,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(square.into_raw()),
        side as usize * 4,
    );
    let edge = PREVIEW_EDGE as f32;
    let snapshot = gtk::Snapshot::new();
    snapshot.append_texture(&texture, &gtk::graphene::Rect::new(0.0, 0.0, edge, edge));
    snapshot.to_paintable(Some(&gtk::graphene::Size::new(edge, edge)))
}

#[cfg(test)]
mod tests {
    use super::super::photo_proxy::ProxyRequest;
    use super::*;

    #[test]
    #[ignore = "requires a GTK display; run under xvfb-run"]
    fn tiles_follow_the_edit_and_the_rotation_and_a_failed_one_is_tried_again() {
        gtk::init().unwrap();
        let path = std::env::temp_dir().join(format!("pic-tiles-{}.png", std::process::id()));
        let request = Rc::new(RefCell::new(None::<ProxyRequest>));
        let current = request.clone();
        let picture = gtk::Picture::new();
        let window = gtk::Window::new();
        window.set_child(Some(&picture));
        let tiles = StyleTiles::new(ProxyFeed::new(move || current.borrow().clone()), &picture);
        // A preset that keeps the photo's exposure and sets the contrast.
        tiles.add(picture.clone(), |edit| EditRecipe {
            contrast: 0.5,
            ..edit.clone()
        });
        window.present();
        let settle = || {
            for _ in 0..60 {
                while glib::MainContext::default().iteration(false) {}
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        settle();
        assert_eq!(picture.paintable(), None, "the photo is still opening");

        request.replace(Some(ProxyRequest {
            path: path.to_string_lossy().into_owned(),
            rotation: 0,
            recipe: EditRecipe::default(),
            raw: None,
            source_long_edge: 60,
        }));
        settle();
        assert_eq!(picture.paintable(), None, "the file is not there yet");

        let photo = image::RgbaImage::from_fn(60, 40, |x, y| {
            image::Rgba([(x * 4) as u8, (y * 6) as u8, 120, 255])
        });
        photo.save(&path).unwrap();
        let mut before = None;
        let mut draws_again = |what: &str, again: bool| {
            tiles.draw();
            settle();
            let now = picture.paintable();
            assert!(now.is_some());
            assert_eq!(now != before, again, "{what}");
            before = now;
        };
        draws_again("a failed tile is tried again", true);
        draws_again("nothing changed", false);
        request.borrow_mut().as_mut().unwrap().rotation = 90;
        draws_again("the photo was rotated", true);
        request.borrow_mut().as_mut().unwrap().recipe.contrast = -0.2;
        draws_again("the style replaces the contrast", false);
        request.borrow_mut().as_mut().unwrap().recipe.exposure = 0.5;
        draws_again("the style keeps the exposure", true);
        window.close();
        std::fs::remove_file(path).unwrap();
    }
}
