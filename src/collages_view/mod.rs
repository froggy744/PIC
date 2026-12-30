//! The Collages page: every saved collage as a card that opens it for
//! editing, exported or not (`db::collages`). The window decides what opening
//! does; this page lists, duplicates and deletes.
mod card;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::{gdk, gio, glib};
use libadwaita as adw;
use rusqlite::Connection;

use crate::collage::CollagePreview;
use crate::db::{self, CollageKey, SavedCollage};
use crate::right_click_menu::RightClickMenu;

const CARD_WIDTH: i32 = 240;
const PICTURE_HEIGHT: i32 = 180;
/// From a card's outside to its picture: its padding and the grid's own.
const CARD_INSET: i32 = 11;

pub struct CollageActions {
    pub open: Rc<dyn Fn(CollageKey)>,
    pub create: Rc<dyn Fn()>,
    /// A collage was added or deleted here: the sidebar's count changed.
    pub changed: Rc<dyn Fn()>,
}

pub struct CollagesPage {
    pub root: gtk::ScrolledWindow,
    stack: gtk::Stack,
    count: gtk::Label,
    cards: gtk::FlowBox,
    connection: Rc<RefCell<Connection>>,
    actions: CollageActions,
    /// Previews still loading for an older list stop when this moves on.
    listing: Cell<u64>,
}

impl CollagesPage {
    pub fn new(connection: Rc<RefCell<Connection>>, actions: CollageActions) -> Rc<Self> {
        let title = gtk::Label::new(Some("Collages"));
        title.add_css_class("collages-title");
        let count = gtk::Label::new(None);
        count.add_css_class("dim-label");
        count.set_hexpand(true);
        count.set_xalign(0.0);
        let create = gtk::Button::with_label("New Collage");
        create.add_css_class("suggested-action");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.append(&title);
        header.append(&count);
        header.append(&create);
        // In line with the pictures: a card has room around its own.
        header.set_margin_start(CARD_INSET);
        header.set_margin_end(CARD_INSET);

        let cards = gtk::FlowBox::new();
        cards.set_selection_mode(gtk::SelectionMode::None);
        cards.set_halign(gtk::Align::Start);
        cards.set_valign(gtk::Align::Start);
        cards.set_homogeneous(true);
        cards.set_max_children_per_line(12);
        cards.set_column_spacing(20);
        cards.set_row_spacing(24);

        let empty = adw::StatusPage::builder()
            .icon_name(crate::toolbar_action::icons::COLLAGE)
            .title("No Collages Yet")
            .description("Every collage you make is kept here, so you can change it later. You do not have to export it.")
            .vexpand(true)
            .build();
        let stack = gtk::Stack::new();
        stack.set_vhomogeneous(false);
        stack.add_named(&cards, Some("cards"));
        stack.add_named(&empty, Some("empty"));

        let content = gtk::Box::new(gtk::Orientation::Vertical, 22);
        content.add_css_class("collages-page");
        content.set_margin_top(28);
        content.set_margin_bottom(32);
        content.set_margin_start(32 - CARD_INSET);
        content.set_margin_end(32 - CARD_INSET);
        content.append(&header);
        content.append(&stack);
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&content)
            .build();

        let page = Rc::new(Self {
            root,
            stack,
            count,
            cards,
            connection,
            actions,
            listing: Cell::new(0),
        });
        let weak = Rc::downgrade(&page);
        page.root.connect_map(move |_| {
            if let Some(page) = weak.upgrade() {
                page.refresh();
            }
        });
        let weak = Rc::downgrade(&page);
        create.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                (page.actions.create)();
            }
        });
        page
    }

    /// List the collages again, when the page is on screen; it does so by
    /// itself every time it is shown.
    pub fn refresh(self: &Rc<Self>) {
        if !self.root.is_mapped() {
            return;
        }
        let listing = self.listing.get() + 1;
        self.listing.set(listing);
        let connection = self.connection.borrow();
        let collages = db::collages(&connection).unwrap_or_else(|error| {
            eprintln!("Could not list the collages: {error:#}");
            Vec::new()
        });
        self.count.set_text(&collages.len().to_string());
        let shown = if collages.is_empty() {
            "empty"
        } else {
            "cards"
        };
        self.stack.set_visible_child_name(shown);
        self.cards.remove_all();
        let mut previews = Vec::new();
        for collage in collages {
            let photos = crate::collage::draft_from_json(&collage.draft)
                .map_or(0, |draft| draft.items.len());
            let preview = CollagePreview::new(&connection, collage.key, &collage.draft);
            let (button, picture) = self.card(collage, photos);
            self.cards.append(&button);
            previews.extend(preview.map(|preview| (preview, picture)));
        }
        drop(connection);

        let page = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // One at a time: drawing one already uses every core.
            for (preview, picture) in previews {
                if !(page.upgrade()).is_some_and(|page| page.listing.get() == listing) {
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
        frame.set_size_request(CARD_WIDTH, PICTURE_HEIGHT);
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
            if let Some(page) = weak.upgrade() {
                (page.actions.open)(key);
            }
        });
        self.attach_menu(&button, collage);
        (button, picture)
    }

    /// Right click, the Menu key or Shift+F10.
    fn attach_menu(self: &Rc<Self>, button: &gtk::Button, collage: SavedCollage) {
        let (page, parent) = (Rc::downgrade(self), button.downgrade());
        let open = Rc::new(move |point: Option<(f64, f64)>| {
            let (Some(page), Some(parent)) = (page.upgrade(), parent.upgrade()) else {
                return;
            };
            let popover = gtk::Popover::new();
            popover.set_has_arrow(false);
            page.fill_menu(&popover, &collage);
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
        let page = Rc::downgrade(self);
        let item = |label: &str, action: fn(&Rc<CollagesPage>, &SavedCollage)| {
            let (page, collage) = (page.clone(), collage.clone());
            menu.item(label, move || {
                if let Some(page) = page.upgrade() {
                    action(&page, &collage);
                }
            });
        };
        item("Edit Collage", |page, collage| {
            (page.actions.open)(collage.key)
        });
        item("Duplicate", |page, collage| {
            let saved = db::save_collage(&page.connection.borrow(), None, &collage.draft);
            page.show_change(saved.map(|_| ()), "Could not duplicate the collage");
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
        let (page, key) = (Rc::downgrade(self), collage.key);
        dialog.choose(
            Some(&self.root),
            None::<&gio::Cancellable>,
            move |response| {
                let Some(page) = page.upgrade().filter(|_| response == "delete") else {
                    return;
                };
                let deleted = db::delete_collage(&page.connection.borrow(), key);
                page.show_change(deleted, "Could not delete the collage");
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
        self.refresh();
        (self.actions.changed)();
    }
}
