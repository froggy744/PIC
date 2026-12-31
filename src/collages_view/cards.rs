//! Collages as cards: a click opens one for editing, a right click its menu.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use rusqlite::Connection;

use super::menu::CollageMenu;
use super::{card, CollageActions};
use crate::collage::CollagePreview;
use crate::db::SavedCollage;

const PICTURE_SIZE: (i32, i32) = (240, 180);
const PER_LINE: u32 = 12;

pub(super) struct CollageCards {
    pub(super) root: gtk::FlowBox,
    connection: Rc<RefCell<Connection>>,
    actions: CollageActions,
    menu: CollageMenu,
    /// Previews still loading for an older list stop when this moves on.
    listing: Cell<u64>,
}

impl CollageCards {
    pub(super) fn new(connection: Rc<RefCell<Connection>>, actions: CollageActions) -> Rc<Self> {
        let root = gtk::FlowBox::new();
        root.set_selection_mode(gtk::SelectionMode::None);
        root.set_halign(gtk::Align::Start);
        root.set_valign(gtk::Align::Start);
        root.set_homogeneous(true);
        root.set_max_children_per_line(PER_LINE);
        root.set_column_spacing(20);
        root.set_row_spacing(24);
        Rc::new(Self {
            root,
            menu: CollageMenu::new(connection.clone(), actions.clone()),
            connection,
            actions,
            listing: Cell::new(0),
        })
    }

    /// What `list` finds in the open library.
    pub(super) fn read(
        &self,
        list: fn(&Connection) -> anyhow::Result<Vec<SavedCollage>>,
    ) -> Vec<SavedCollage> {
        list(&self.connection.borrow()).unwrap_or_else(|error| {
            eprintln!("Could not list the collages: {error:#}");
            Vec::new()
        })
    }

    pub(super) fn fill(self: &Rc<Self>, collages: Vec<SavedCollage>) {
        self.root.remove_all();
        let listing = self.listing.get() + 1;
        self.listing.set(listing);
        let connection = self.connection.borrow();
        let mut previews = Vec::new();
        for collage in collages {
            let photos = crate::collage::draft_from_json(&collage.draft)
                .map_or(0, |draft| draft.items.len());
            let preview = CollagePreview::new(&connection, collage.key, &collage.draft);
            let (button, picture) = self.card(collage, photos);
            self.root.append(&button);
            previews.extend(preview.map(|preview| (preview, picture)));
        }
        drop(connection);

        let cards = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // One at a time: drawing one already uses every core.
            for (preview, picture) in previews {
                if !(cards.upgrade()).is_some_and(|cards| cards.listing.get() == listing) {
                    return;
                }
                let texture = gio::spawn_blocking(move || {
                    let file = preview.file()?;
                    anyhow::Ok(gdk::Texture::from_filename(file)?)
                });
                match texture.await {
                    Ok(Ok(texture)) => picture.set_paintable(Some(&texture)),
                    Ok(Err(error)) => eprintln!("Could not draw a collage preview: {error:#}"),
                    Err(_) => eprintln!("Drawing a collage preview stopped unexpectedly"),
                }
            }
        });
    }

    fn card(self: &Rc<Self>, collage: SavedCollage, photos: usize) -> (gtk::Button, gtk::Picture) {
        let text = card::card_text(&collage, photos);
        let placeholder = gtk::Image::from_icon_name(crate::toolbar_action::icons::COLLAGE);
        placeholder.set_pixel_size(32);
        placeholder.add_css_class("dim-label");
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_can_shrink(true);
        let frame = gtk::Overlay::new();
        frame.add_css_class("collage-picture");
        frame.set_overflow(gtk::Overflow::Hidden);
        let (width, height) = PICTURE_SIZE;
        frame.set_size_request(width, height);
        frame.set_child(Some(&placeholder));
        frame.add_overlay(&picture);
        picture.connect_paintable_notify(move |picture| {
            placeholder.set_visible(picture.paintable().is_none());
        });

        let line = |text: &str, class: &str| {
            let label = gtk::Label::new(Some(text));
            label.add_css_class(class);
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_width_chars(1);
            label.set_max_width_chars(1);
            label.set_hexpand(true);
            label
        };
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 2);
        lines.append(&line(&text.title, "collage-name"));
        lines.append(&line(&text.details, "collage-details"));
        let content = gtk::Box::new(gtk::Orientation::Vertical, 9);
        content.append(&frame);
        content.append(&lines);
        let button = gtk::Button::new();
        button.add_css_class("flat");
        button.add_css_class("collage-card");
        button.set_child(Some(&content));
        button.set_valign(gtk::Align::Start);
        button.set_tooltip_text(Some(&match &collage.picture {
            Some(path) => format!("Edit this collage\n{}", path.display()),
            None => "Edit this collage".to_owned(),
        }));
        button.update_property(&[gtk::accessible::Property::Label(&format!(
            "{}, {}",
            text.title, text.details
        ))]);

        let weak = Rc::downgrade(self);
        let key = collage.key;
        button.connect_clicked(move |_| {
            if let Some(cards) = weak.upgrade() {
                (cards.actions.open)(key);
            }
        });
        self.attach_menu(&button, collage);
        (button, picture)
    }

    /// Right click, the Menu key or Shift+F10.
    fn attach_menu(self: &Rc<Self>, button: &gtk::Button, collage: SavedCollage) {
        let (cards, parent) = (Rc::downgrade(self), button.downgrade());
        let open = Rc::new(move |point: Option<(f64, f64)>| {
            let (Some(cards), Some(parent)) = (cards.upgrade(), parent.upgrade()) else {
                return;
            };
            cards.menu.popup(parent.upcast_ref(), point, &collage);
        });
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let at = open.clone();
        click.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            at(Some((x, y)));
        });
        button.add_controller(click);
        let keys = gtk::ShortcutController::new();
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("Menu|<Shift>F10"),
            Some(gtk::CallbackAction::new(move |_, _| {
                open(None);
                glib::Propagation::Stop
            })),
        ));
        button.add_controller(keys);
    }
}
