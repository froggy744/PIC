//! Empty-library presentation. Uses the same import and settings callbacks
//! as the main window; no independent scanner, database or import state.
use super::{gtk, set_brand_logo};
use gtk::prelude::*;
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
pub(crate) struct HomeSetupActions {
    pub add_folder: Rc<dyn Fn()>,
    pub import_photos: Rc<dyn Fn()>,
    pub open_library: Rc<dyn Fn()>,
    pub appearance: Rc<dyn Fn()>,
}

#[cfg(test)]
impl Default for HomeSetupActions {
    fn default() -> Self {
        Self {
            add_folder: Rc::new(|| {}),
            import_photos: Rc::new(|| {}),
            open_library: Rc::new(|| {}),
            appearance: Rc::new(|| {}),
        }
    }
}

const STEPS: [(&str, &str, &[u8]); 4] = [
    (
        "Welcome to PIC",
        "A personal workspace for your photographs. Add a folder to get started.",
        include_bytes!("../../images/onboarding/welcome-photos.png"),
    ),
    (
        "Bring your photos together",
        "Add existing folders without moving or changing your original photographs.",
        include_bytes!("../../images/onboarding/wiz-browse.jpg"),
    ),
    (
        "Organise your collection",
        "Create albums and mark favourites to find the photographs that matter.",
        include_bytes!("../../images/onboarding/wiz-albums.jpg"),
    ),
    (
        "Make every photograph yours",
        "Adjust your photos non-destructively, then export the results.",
        include_bytes!("../../images/onboarding/wiz-edit.jpg"),
    ),
];

pub(super) struct SetupHome {
    pub root: gtk::Box,
    pub(super) close: gtk::Button,
    active: Cell<bool>,
    render: Rc<dyn Fn(usize)>,
}

impl SetupHome {
    pub fn new(actions: HomeSetupActions) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 18);
        root.add_css_class("home-setup");
        root.set_margin_start(24);
        root.set_margin_end(24);
        root.set_margin_top(24);
        root.set_margin_bottom(24);
        let hero = gtk::Box::new(gtk::Orientation::Horizontal, 24);
        hero.add_css_class("card");
        hero.set_size_request(-1, 350);
        hero.set_margin_bottom(4);
        let copy = gtk::Box::new(gtk::Orientation::Vertical, 12);
        copy.set_hexpand(true);
        copy.set_valign(gtk::Align::Center);
        copy.set_margin_start(24);
        copy.set_margin_top(20);
        copy.set_margin_bottom(20);
        let logo_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let manager = libadwaita::StyleManager::default();
        for (svg, dark) in [
            (
                include_bytes!("../../logo/logo-big-SVG.svg").as_slice(),
                true,
            ),
            (
                include_bytes!("../../logo/logo-big-PNG-dark.svg").as_slice(),
                false,
            ),
        ] {
            let logo = gtk::Picture::new();
            logo.set_can_shrink(true);
            logo.set_content_fit(gtk::ContentFit::Contain);
            set_brand_logo(&logo, svg, 160);
            logo.set_halign(gtk::Align::Start);
            logo_box.append(&logo);
            let binding = manager
                .bind_property("dark", &logo, "visible")
                .sync_create();
            if dark {
                binding.build();
            } else {
                binding.invert_boolean().build();
            }
        }
        copy.append(&logo_box);
        let title = gtk::Label::new(None);
        title.add_css_class("title-1");
        title.set_wrap(true);
        title.set_max_width_chars(28);
        title.set_xalign(0.0);
        copy.append(&title);
        let description = gtk::Label::new(None);
        description.set_wrap(true);
        description.set_max_width_chars(38);
        description.set_xalign(0.0);
        description.add_css_class("dim-label");
        copy.append(&description);
        let add = gtk::Button::with_label("Add Folder");
        add.add_css_class("suggested-action");
        add.set_halign(gtk::Align::Start);
        let callback = actions.add_folder.clone();
        add.connect_clicked(move |_| callback());
        copy.append(&add);
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let previous = gtk::Button::from_icon_name("go-previous-symbolic");
        previous.set_tooltip_text(Some("Previous introduction"));
        let next = gtk::Button::from_icon_name("go-next-symbolic");
        next.set_tooltip_text(Some("Next introduction"));
        let position = gtk::Label::new(None);
        position.add_css_class("dim-label");
        controls.append(&previous);
        controls.append(&position);
        controls.append(&next);
        let close = gtk::Button::with_label("Back to Library");
        close.add_css_class("flat");
        close.set_visible(false);
        controls.append(&close);
        copy.append(&controls);
        hero.append(&copy);

        let art = gtk::Picture::new();
        art.set_can_shrink(true);
        art.set_content_fit(gtk::ContentFit::Contain);
        art.set_size_request(1, 1);
        art.set_hexpand(true);
        art.set_vexpand(true);
        art.set_margin_end(20);
        art.set_margin_top(20);
        art.set_margin_bottom(20);
        hero.append(&art);
        root.append(&hero);

        let heading = gtk::Label::new(Some("Get started"));
        heading.add_css_class("title-2");
        heading.set_xalign(0.0);
        root.append(&heading);
        let shortcuts = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        shortcuts.set_homogeneous(true);
        for (name, description, icon, action) in [
            (
                "Add Folder",
                "Index existing photos",
                "folder-new-symbolic",
                actions.add_folder,
            ),
            (
                "Import Photos",
                "From camera or SD card",
                "camera-photo-symbolic",
                actions.import_photos,
            ),
            (
                "Open Library",
                "Manage your libraries",
                "folder-open-symbolic",
                actions.open_library,
            ),
            (
                "Appearance",
                "Choose your theme",
                "preferences-desktop-appearance-symbolic",
                actions.appearance,
            ),
        ] {
            let button = gtk::Button::new();
            button.add_css_class("card");
            button.set_tooltip_text(Some(name));
            let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
            body.set_margin_top(18);
            body.set_margin_bottom(18);
            let icon = gtk::Image::from_icon_name(icon);
            icon.set_pixel_size(32);
            body.append(&icon);
            let label = gtk::Label::new(Some(name));
            label.add_css_class("heading");
            label.set_wrap(true);
            body.append(&label);
            let caption = gtk::Label::new(Some(description));
            caption.add_css_class("dim-label");
            caption.set_wrap(true);
            body.append(&caption);
            button.set_child(Some(&body));
            button.connect_clicked(move |_| action());
            shortcuts.append(&button);
        }
        root.append(&shortcuts);

        let index = Rc::new(Cell::new(0usize));
        let render: Rc<dyn Fn(usize)> = {
            let index = index.clone();
            let previous = previous.downgrade();
            let next = next.downgrade();
            Rc::new(move |step| {
                let step = step.min(STEPS.len() - 1);
                index.set(step);
                let (name, text, bytes) = STEPS[step];
                title.set_text(name);
                description.set_text(text);
                position.set_text(&format!("{} / {}", step + 1, STEPS.len()));
                if let Some(button) = previous.upgrade() {
                    button.set_sensitive(step > 0);
                }
                if let Some(button) = next.upgrade() {
                    button.set_sensitive(step + 1 < STEPS.len());
                }
                // Reuse bundled onboarding artwork, decoded only on demand.
                let texture = image::load_from_memory(bytes).ok().map(|image| {
                    let image = image.thumbnail(1000, 700).to_rgba8();
                    let (w, h) = image.dimensions();
                    gtk::gdk::MemoryTexture::new(
                        w as i32,
                        h as i32,
                        gtk::gdk::MemoryFormat::R8g8b8a8,
                        &glib::Bytes::from_owned(image.into_raw()),
                        w as usize * 4,
                    )
                });
                art.set_paintable(texture.as_ref());
            })
        };
        {
            let render = render.clone();
            let index = index.clone();
            previous.connect_clicked(move |_| render(index.get().saturating_sub(1)));
        }
        {
            let render = render.clone();
            next.connect_clicked(move |_| render(index.get() + 1));
        }
        Self {
            root,
            close,
            active: Cell::new(false),
            render,
        }
    }

    pub fn restart(&self) {
        self.active.set(true);
        (self.render)(0);
    }

    pub fn activate(&self) {
        if !self.active.replace(true) {
            (self.render)(0);
        }
    }
}
