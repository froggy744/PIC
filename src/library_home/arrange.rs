//! How the parts of Library Home stand on the page (issue #327): blocks, with
//! the photos beside the text and the cards below, or a honeycomb beside or
//! under the text. The same widgets move from one to the other; `comb.rs` and
//! `hero.rs` say where the photos are.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

use super::comb::{self, Region};
use super::look::{self, IndexPage, Look};
use super::mosaic::{Mosaic, PhotoTile, Shape};
use super::{hero, set_brand_logo};

/// One "Explore your library" card.
pub(super) struct Card {
    pub tile: PhotoTile,
    /// Inside the tile, round the photo.
    pub frame: gtk::Overlay,
    pub caption: gtk::Label,
}

pub(super) struct Parts {
    pub content: gtk::Box,
    pub mosaic: Mosaic,
    /// Blocks only: the photos behind the text.
    pub hero_frame: gtk::Overlay,
    /// The logo, the title and the buttons.
    pub copy: gtk::Box,
    pub logos: Vec<(gtk::Picture, &'static [u8])>,
    pub actions: gtk::Box,
    pub buttons: Vec<gtk::Button>,
    /// The button without text, as wide as it is high.
    pub square: gtk::Button,
    pub heading: gtk::Label,
    pub row: gtk::Box,
    pub cards: Vec<Card>,
    pub summary: gtk::Label,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    Blocks,
    /// The comb beside the text.
    Beside,
    /// The comb between the text and the cards.
    Between,
}

/// Everything the measures depend on.
type Fitted = (Look, i32, i32, i32);

pub(super) struct Arrangement {
    parts: Parts,
    /// Honeycomb only: the comb with the column of text and cards over it.
    page: gtk::Overlay,
    column: gtk::Box,
    form: Cell<Option<Form>>,
    fitted: Cell<Option<Fitted>>,
    logo_width: Cell<i32>,
    /// How many blocks there are.
    count: Rc<Cell<usize>>,
    region: Rc<Cell<Region>>,
    spread: Rc<Cell<bool>>,
}

impl Arrangement {
    pub fn new(parts: Parts) -> Self {
        let page = gtk::Overlay::new();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.add_overlay(&column);
        page.set_measure_overlay(&column, true);
        page.set_hexpand(true);
        let this = Self {
            parts,
            page,
            column,
            form: Cell::default(),
            fitted: Cell::default(),
            logo_width: Cell::new(180),
            count: Rc::default(),
            region: Rc::new(Cell::new(Region::Side { left: 0.0 })),
            spread: Rc::default(),
        };
        this.set_form(match look::now().page {
            IndexPage::Honeycomb => Form::Beside,
            IndexPage::Blocks => Form::Blocks,
        });
        this
    }

    /// How many photos there are, and whether one goes across all hexagons.
    pub fn set_photos(&self, count: usize, spread: bool) {
        self.count.set(count);
        self.spread.set(spread);
        self.parts.mosaic.set_spread(spread);
        self.parts.mosaic.queue_allocate();
    }

    /// Fit the page to a viewport of this size, in the look chosen in
    /// Settings. Called every frame: it does nothing while nothing changed.
    pub fn fit(&self, width: i32, height: i32) {
        if width <= 0 || height <= 0 {
            return;
        }
        let parts = &self.parts;
        let look = look::now();
        let key = (look, width, height, self.text_width());
        if self.fitted.replace(Some(key)) == Some(key) {
            return;
        }
        parts.mosaic.set_roundness(look.roundness);
        for card in &parts.cards {
            card.tile.set_roundness(look.roundness);
        }
        let scale = (f64::from(width) / 1100.0)
            .min(f64::from(height) / 650.0)
            .clamp(0.75, 1.85);
        let px = |base: f64| (base * scale).round() as i32;
        self.fit_text(scale);
        match look.page {
            IndexPage::Blocks => {
                self.set_form(Form::Blocks);
                let margin = px(24.0);
                set_margins(&parts.content, margin);
                parts.content.set_spacing(px(16.0));
                parts.copy.set_margin_start(px(32.0));
                parts.row.set_spacing(px(14.0));
                for card in &parts.cards {
                    card.frame.set_size_request(1, px(145.0));
                }
                parts.hero_frame.set_size_request(-1, px(340.0));
            }
            IndexPage::Honeycomb => {
                let page = comb::page(f64::from(width), scale, f64::from(key.3));
                self.region.set(page.region);
                let left = page.left as i32;
                parts.copy.set_margin_start(left);
                parts.heading.set_margin_start(left);
                parts.row.set_margin_start(left);
                parts.summary.set_margin_start(left);
                parts.row.set_spacing(page.gap as i32);
                for card in &parts.cards {
                    let tall = comb::card_height(page.card) as i32;
                    card.tile.set_size_request(page.card as i32, tall);
                }
                parts.row.set_margin_top(px(12.0));
                parts.summary.set_margin_top(px(18.0));
                match page.region {
                    Region::Side { .. } => {
                        self.set_form(Form::Beside);
                        self.column.set_size_request(left + page.column as i32, -1);
                        parts.heading.set_margin_top(px(44.0));
                        // Exactly the viewport: the page only scrolls when the
                        // text and cards need more.
                        parts.mosaic.set_size_request(-1, height);
                        set_ends(&self.column, px(24.0));
                    }
                    Region::Band { height } => {
                        self.set_form(Form::Between);
                        self.column.set_size_request(-1, -1);
                        parts.heading.set_margin_top(px(30.0));
                        parts.mosaic.set_size_request(-1, height as i32);
                        parts.mosaic.set_margin_top(px(28.0));
                        set_ends(&self.column, px(32.0));
                    }
                }
            }
        }
        parts.mosaic.queue_allocate();
    }

    /// What the logo, title and buttons ask for, without their margins.
    fn text_width(&self) -> i32 {
        text_width(&self.parts.copy)
    }

    fn fit_text(&self, scale: f64) {
        let parts = &self.parts;
        let px = |base: f64| (base * scale).round() as i32;
        parts.content.remove_css_class("home-cinema-medium");
        parts.content.remove_css_class("home-cinema-large");
        if scale >= 1.6 {
            parts.content.add_css_class("home-cinema-large");
        } else if scale >= 1.2 {
            parts.content.add_css_class("home-cinema-medium");
        }
        parts.copy.set_spacing(px(12.0));
        parts.actions.set_spacing(px(8.0));
        let logo = px(180.0).clamp(140, 320);
        if self.logo_width.replace(logo) != logo {
            for (picture, svg) in &parts.logos {
                set_brand_logo(picture, svg, logo);
            }
        }
        for button in &parts.buttons {
            button.set_size_request(-1, px(36.0));
        }
        parts.square.set_size_request(px(36.0), px(36.0));
    }

    /// Put the parts where this form has them.
    fn set_form(&self, form: Form) {
        let before = self.form.replace(Some(form));
        if before == Some(form) {
            return;
        }
        let Parts {
            content,
            mosaic,
            hero_frame,
            copy,
            heading,
            row,
            summary,
            ..
        } = &self.parts;
        match before {
            None => {}
            Some(Form::Blocks) => {
                hero_frame.set_child(None::<&gtk::Widget>);
                hero_frame.remove_overlay(copy);
                content.remove(hero_frame);
                content.remove(heading);
                content.remove(row);
                content.remove(summary);
            }
            Some(comb) => {
                if comb == Form::Beside {
                    self.page.set_child(None::<&gtk::Widget>);
                } else {
                    self.column.remove(mosaic);
                }
                self.column.remove(copy);
                self.column.remove(heading);
                self.column.remove(row);
                self.column.remove(summary);
                content.remove(&self.page);
            }
        }
        mosaic.set_margin_top(0);
        mosaic.set_size_request(-1, -1);
        let blocks = form == Form::Blocks;
        if blocks {
            content.remove_css_class("home-honeycomb");
            hero_frame.set_child(Some(mosaic));
            hero_frame.add_overlay(copy);
            // In front of what Home has below its page, the status line.
            content.prepend(summary);
            content.prepend(row);
            content.prepend(heading);
            content.prepend(hero_frame);
            for part in [heading.upcast_ref::<gtk::Widget>(), row.upcast_ref()] {
                part.set_margin_start(0);
                part.set_margin_top(0);
            }
            summary.set_margin_start(0);
            summary.set_margin_top(0);
        } else {
            content.add_css_class("home-honeycomb");
            set_margins(content, 0);
            content.set_spacing(0);
            self.column.append(copy);
            if form == Form::Between {
                self.column.append(mosaic);
                self.column.set_halign(gtk::Align::Fill);
                self.column.set_valign(gtk::Align::Start);
            } else {
                self.page.set_child(Some(mosaic));
                self.column.set_halign(gtk::Align::Start);
                self.column.set_valign(gtk::Align::Center);
            }
            self.column.append(heading);
            self.column.append(row);
            self.column.append(summary);
            content.prepend(&self.page);
        }
        copy.set_valign(if blocks {
            gtk::Align::Center
        } else {
            gtk::Align::Start
        });
        let start = |blocks_align| {
            if blocks {
                blocks_align
            } else {
                gtk::Align::Start
            }
        };
        row.set_halign(start(gtk::Align::Fill));
        summary.set_halign(start(gtk::Align::Fill));
        for card in &self.parts.cards {
            card.fit(blocks);
        }
        self.place_photos(blocks);
    }

    fn place_photos(&self, blocks: bool) {
        let mosaic = &self.parts.mosaic;
        if blocks {
            let count = self.count.clone();
            let copy = self.parts.copy.downgrade();
            mosaic.arrange(move |width, height| {
                // The photographs start clear of the text.
                let right = copy
                    .upgrade()
                    .map_or(0, |copy| copy.margin_start() + text_width(&copy));
                let start = hero::photo_start(width, f64::from(right));
                hero::places(width, height, count.get(), start)
            });
        } else {
            let (region, spread) = (self.region.clone(), self.spread.clone());
            mosaic.arrange(move |width, height| {
                comb::places(width, height, region.get(), spread.get())
            });
        }
    }
}

impl Card {
    /// A wide rectangle with its name at the left below it, or a hexagon with
    /// the name in the middle, in two lines if it must.
    fn fit(&self, blocks: bool) {
        let Self {
            tile,
            frame,
            caption,
        } = self;
        caption.set_wrap(!blocks);
        caption.set_max_width_chars(if blocks { -1 } else { 1 });
        if blocks {
            tile.set_shape(Shape::Whole);
            tile.set_size_request(-1, -1);
            tile.set_halign(gtk::Align::Fill);
            caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
            caption.set_xalign(0.0);
            caption.set_justify(gtk::Justification::Left);
        } else {
            tile.set_shape(Shape::Hexagon);
            tile.set_halign(gtk::Align::Center);
            frame.set_size_request(1, 1);
            caption.set_ellipsize(gtk::pango::EllipsizeMode::None);
            caption.set_xalign(0.5);
            caption.set_justify(gtk::Justification::Center);
        }
    }
}

fn text_width(copy: &gtk::Box) -> i32 {
    let (_, natural, _, _) = copy.measure(gtk::Orientation::Horizontal, -1);
    natural - copy.margin_start() - copy.margin_end()
}

fn set_margins(widget: &gtk::Box, margin: i32) {
    set_ends(widget, margin);
    widget.set_margin_start(margin);
    widget.set_margin_end(margin);
}

fn set_ends(widget: &gtk::Box, margin: i32) {
    widget.set_margin_top(margin);
    widget.set_margin_bottom(margin);
}

/// The photos chosen last, for a look that chooses others.
#[derive(Default)]
pub(super) struct Shown {
    pub snapshot: RefCell<Option<Rc<super::Snapshot>>>,
    pub page: Cell<Option<IndexPage>>,
    /// In the order of the tiles.
    pub photos: RefCell<Vec<crate::photo_object::PhotoObject>>,
}
