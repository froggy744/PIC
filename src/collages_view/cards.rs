//! Collages as cards: a click opens one for editing, the menu duplicates,
//! shows or deletes it. The Collages page and History list them with this.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::{gdk, gio, glib};
use libadwaita as adw;
use rusqlite::Connection;

use super::{card, CollageActions};
use crate::collage::CollagePreview;
use crate::db::{self, CollageKey, SavedCollage};
use crate::right_click_menu::RightClickMenu;

const PICTURE_SIZE: (i32, i32) = (240, 180);
const ROW_PICTURE_SIZE: (i32, i32) = (160, 120);
const PER_LINE: u32 = 12;

pub(super) struct CollageCards {
    pub(super) root: gtk::FlowBox,
    connection: Rc<RefCell<Connection>>,
    actions: CollageActions,
    picture_size: Cell<(i32, i32)>,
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
            connection,
            actions,
            picture_size: Cell::new(PICTURE_SIZE),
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

    /// Smaller cards in one row, however many there are.
    pub(super) fn fill_row(self: &Rc<Self>, collages: Vec<SavedCollage>) {
        let count = collages.len().max(1) as u32;
        self.root.set_max_children_per_line(count);
        self.root.set_min_children_per_line(count);
        self.list(collages, ROW_PICTURE_SIZE);
    }

    pub(super) fn fill(self: &Rc<Self>, collages: Vec<SavedCollage>) {
        self.root.set_min_children_per_line(0);
        self.root.set_max_children_per_line(PER_LINE);
        self.list(collages, PICTURE_SIZE);
    }

    pub(super) fn clear(&self) {
        self.listing.set(self.listing.get() + 1);
        self.root.remove_all();
    }

    fn list(self: &Rc<Self>, collages: Vec<SavedCollage>, picture_size: (i32, i32)) {
        self.clear();
        self.picture_size.set(picture_size);
        let listing = self.listing.get();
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
        let (width, height) = self.picture_size.get();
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
            let popover = gtk::Popover::new();
            popover.set_has_arrow(false);
            cards.fill_menu(&popover, &collage);
            popover.set_parent(&parent);
            if let Some((x, y)) = point {
                popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            }
            popover.connect_closed(crate::closed_popover::free);
            popover.popup();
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

    fn fill_menu(self: &Rc<Self>, popover: &gtk::Popover, collage: &SavedCollage) {
        let menu = RightClickMenu::fill(popover);
        let key = collage.key;
        let cards = Rc::downgrade(self);
        let item = |label: &str, action: fn(&Rc<CollageCards>, &SavedCollage)| {
            let (cards, collage) = (cards.clone(), collage.clone());
            menu.item(label, move || {
                if let Some(cards) = cards.upgrade() {
                    action(&cards, &collage);
                }
            });
        };
        item("Edit Collage", |cards, collage| {
            (cards.actions.open)(collage.key)
        });
        item("Duplicate", |cards, collage| {
            let saved = db::save_collage(&cards.connection.borrow(), None, &collage.draft);
            cards.show_change(saved.map(|_| ()), "Could not duplicate the collage");
        });
        if matches!(key, CollageKey::Exported(_)) {
            item("Show in Folder", |_, collage| {
                if let Some(path) = &collage.picture {
                    crate::platform::reveal_file(&gio::File::for_path(path));
                }
            });
        }
        menu.separator();
        item("Delete Collage…", Self::confirm_delete);
    }

    fn confirm_delete(self: &Rc<Self>, collage: &SavedCollage) {
        let dialog = adw::AlertDialog::new(
            Some("Delete Collage?"),
            Some(match collage.key {
                CollageKey::Exported(_) => "You can no longer edit this collage. The exported picture and the photos in it stay in your library.",
                CollageKey::Draft(_) => "This collage was not exported. The photos in it stay in your library.",
            }),
        );
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("delete", "Delete Collage");
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let (cards, key) = (Rc::downgrade(self), collage.key);
        dialog.choose(
            Some(&self.root),
            None::<&gio::Cancellable>,
            move |response| {
                let Some(cards) = cards.upgrade().filter(|_| response == "delete") else {
                    return;
                };
                let deleted = db::delete_collage(&cards.connection.borrow(), key);
                cards.show_change(deleted, "Could not delete the collage");
            },
        );
    }

    fn show_change(self: &Rc<Self>, result: anyhow::Result<()>, failure: &str) {
        if let Err(error) = result {
            let dialog = adw::AlertDialog::new(Some(failure), Some(&error.to_string()));
            dialog.add_response("close", "Close");
            dialog.present(Some(&self.root));
            return;
        }
        (self.actions.changed)();
    }
}
