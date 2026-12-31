//! The introduction: what an empty library shows, and Help. From [`NEWS_PAGE`]
//! on it tells what is new, with the choices that go with it; PIC opens it
//! there once after an update (`update_check.rs`, `take_news`). Uses the same
//! import and settings callbacks as the main window; no independent scanner,
//! database or import state.
use super::look::{self, IndexPage};
use super::mosaic::Mosaic;
use super::{comb, gtk, hero, set_brand_logo};
use gtk::prelude::*;
use rusqlite::Connection;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone)]
pub(crate) struct HomeSetupActions {
    pub add_folder: Rc<dyn Fn()>,
    pub import_photos: Rc<dyn Fn()>,
    pub open_library: Rc<dyn Fn()>,
    pub appearance: Rc<dyn Fn()>,
    /// The open library, which keeps the choices made here.
    pub connection: Rc<RefCell<Connection>>,
    /// One of them was changed: Settings has it too.
    pub choice_changed: Rc<dyn Fn()>,
    /// Show the saved thumbnail choices in the gallery.
    pub thumbnails_changed: Rc<dyn Fn()>,
}

#[cfg(test)]
impl Default for HomeSetupActions {
    fn default() -> Self {
        Self {
            add_folder: Rc::new(|| {}),
            import_photos: Rc::new(|| {}),
            open_library: Rc::new(|| {}),
            appearance: Rc::new(|| {}),
            connection: {
                let connection = Connection::open_in_memory().unwrap();
                connection
                    .execute_batch(
                        "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
                    )
                    .unwrap();
                Rc::new(RefCell::new(connection))
            },
            choice_changed: Rc::new(|| {}),
            thumbnails_changed: Rc::new(|| {}),
        }
    }
}

/// What stands beside the text of a page, and under it.
#[derive(Clone, Copy)]
enum Show {
    /// A picture, and the Add Folder button.
    Start(&'static [u8]),
    /// Photos laid out as Library Home does, with its choices.
    IndexPage,
    /// The same photos, to try the mouse on.
    MouseOver,
    /// A picture, and how thumbnails look.
    Thumbnails(&'static [u8]),
    /// A picture, and the way to the themes.
    Themes(&'static [u8]),
    /// A picture, and PIC's pages on the web.
    Links(&'static [u8]),
}

/// Two lines of text each, so the choices line up from page to page.
const STEPS: [(&str, &str, Show); 9] = [
    (
        "Welcome to PIC",
        "A personal workspace for your photographs. Add a folder to get started.",
        Show::Start(include_bytes!("../../images/onboarding/wiz-welcome.jpg")),
    ),
    (
        "Bring your photos together",
        "Add existing folders without moving or changing your original photographs.",
        Show::Start(include_bytes!("../../images/onboarding/wiz-browse.jpg")),
    ),
    (
        "Organise your collection",
        "Create albums and mark favourites to find the photographs that matter.",
        Show::Start(include_bytes!("../../images/onboarding/wiz-albums.jpg")),
    ),
    (
        "Make every photograph yours",
        "Adjust your photos non-destructively, then export the results.",
        Show::Start(include_bytes!("../../images/onboarding/wiz-edit.jpg")),
    ),
    (
        "A new index page",
        "Home now shows your photos in a honeycomb. Blocks is the look from before.",
        Show::IndexPage,
    ),
    (
        "Photos that come closer",
        "The photo under the mouse zooms inside its tile. Try it here and choose what you like.",
        Show::MouseOver,
    ),
    (
        "Thumbnails your way",
        "Show the filename below each photo. High quality is sharper and uses more disk space.",
        Show::Thumbnails(include_bytes!("../../images/onboarding/wiz-thumbnails.jpg")),
    ),
    (
        "More that is new",
        "Studio, a theme in your own colours. A Collages page. Perspective and Auto white balance.",
        Show::Themes(include_bytes!("../../images/onboarding/wiz-studio.jpg")),
    ),
    (
        "See PIC in action",
        "Short videos show what PIC can do. Questions and ideas are welcome on GitHub.",
        Show::Links(include_bytes!("../../images/onboarding/wiz-viewer.jpg")),
    ),
];
/// Where the pages about the newest release start.
const NEWS_PAGE: usize = 4;

const VIDEOS_URL: &str = "https://froggy744.github.io/PIC/#videos";
const YOUTUBE_URL: &str = "https://www.youtube.com/@picphotomanager";

/// Demo photos for the pages with choices, those for the blocks first.
const PHOTOS: [&[u8]; 12] = [
    include_bytes!("../../images/onboarding/photos/macaw.jpg"),
    include_bytes!("../../images/onboarding/photos/surfer.jpg"),
    include_bytes!("../../images/onboarding/photos/balloon.jpg"),
    include_bytes!("../../images/onboarding/photos/lily.jpg"),
    include_bytes!("../../images/onboarding/photos/lion.jpg"),
    include_bytes!("../../images/onboarding/photos/sunflower.jpg"),
    include_bytes!("../../images/onboarding/photos/kingfisher.jpg"),
    include_bytes!("../../images/onboarding/photos/aurora.jpg"),
    include_bytes!("../../images/onboarding/photos/dahlia.jpg"),
    include_bytes!("../../images/onboarding/photos/santorini.jpg"),
    include_bytes!("../../images/onboarding/photos/lavender.jpg"),
    include_bytes!("../../images/onboarding/photos/fireworks.jpg"),
];
const BLOCKS: usize = 3;
/// The text beside the picture keeps this width on every page.
const COPY_WIDTH: i32 = 350;

/// The demo photos in the look chosen now.
fn demo_photos() -> Mosaic {
    let mosaic = Mosaic::new(comb::MOST_PHOTOS, None);
    mosaic.arrange(|width, height| match look::now().page {
        IndexPage::Honeycomb => {
            comb::places(width, height, comb::Region::Side { left: 0.0 }, false)
        }
        IndexPage::Blocks => hero::places(width, height, BLOCKS, 0.0),
    });
    mosaic
}

/// Bundled artwork, decoded only on demand.
fn texture(bytes: &[u8]) -> Option<gtk::gdk::Texture> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = image.dimensions();
    let texture = gtk::gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(image.into_raw()),
        width as usize * 4,
    );
    Some(texture.upcast())
}

/// The words of a page, and the box under them for its choices.
fn page_text(step: usize) -> (gtk::Box, gtk::Box) {
    let (name, text, show) = STEPS[step];
    let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let label = |text: &str, class: &str, width: i32| {
        let label = gtk::Label::new(Some(text));
        label.add_css_class(class);
        label.set_wrap(true);
        label.set_max_width_chars(width);
        label.set_xalign(0.0);
        page.append(&label);
    };
    let part = match show {
        Show::Start(_) => "Getting started",
        Show::Links(_) => "More about PIC",
        _ => "New in PIC 1.10",
    };
    label(part, "heading", 28);
    label(name, "title-1", 28);
    label(text, "dim-label", 38);
    let choices = gtk::Box::new(gtk::Orientation::Vertical, 10);
    page.append(&choices);
    (page, choices)
}

/// The choices of a page, with what the library has saved by now.
fn choices(show: Show, actions: &HomeSetupActions, photos: &Mosaic) -> Vec<gtk::Widget> {
    let row = |name: &str, control: &gtk::Widget| {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let label = gtk::Label::new(Some(name));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        row.append(&label);
        control.set_valign(gtk::Align::Center);
        control.update_property(&[gtk::accessible::Property::Label(name)]);
        row.append(control);
        row.upcast::<gtk::Widget>()
    };
    let changed = |choice: &gtk::DropDown| {
        let (photos, changed) = (photos.downgrade(), actions.choice_changed.clone());
        choice.connect_selected_notify(move |_| {
            if let Some(photos) = photos.upgrade() {
                photos.queue_allocate();
            }
            changed();
        });
    };
    let button = |name: &str, clicked: Rc<dyn Fn(&gtk::Button)>| {
        let button = gtk::Button::with_label(name);
        button.set_halign(gtk::Align::Start);
        button.connect_clicked(move |button| clicked(button));
        button
    };
    let connection = &actions.connection;
    match show {
        Show::Start(_) => {
            let add = actions.add_folder.clone();
            let add = button("Add Folder", Rc::new(move |_| add()));
            add.add_css_class("suggested-action");
            vec![add.upcast()]
        }
        Show::IndexPage => {
            let page = crate::settings::index_page_choice(connection);
            changed(&page);
            let start = gtk::Switch::new();
            start.set_active(crate::db::start_on_home_enabled(&connection.borrow()));
            let (connection, changed) = (connection.clone(), actions.choice_changed.clone());
            start.connect_active_notify(move |start| {
                let saved = crate::db::set_start_on_home(&connection.borrow(), start.is_active());
                if let Err(error) = saved {
                    eprintln!("Could not save Start on Home: {error}");
                }
                changed();
            });
            vec![
                row("Index page", page.upcast_ref()),
                row("Start PIC on this page", start.upcast_ref()),
            ]
        }
        Show::MouseOver => {
            let (effect, size) = crate::settings::mouse_over::choices(connection);
            changed(&effect);
            changed(&size);
            vec![
                row("Photo effect", effect.upcast_ref()),
                row("Effect size", size.upcast_ref()),
            ]
        }
        Show::Thumbnails(_) => {
            let changed: Rc<dyn Fn()> = {
                let (shown, changed) = (
                    actions.thumbnails_changed.clone(),
                    actions.choice_changed.clone(),
                );
                Rc::new(move || {
                    shown();
                    changed();
                })
            };
            let names = crate::settings::file_names_switch(connection, &changed);
            let quality = crate::settings::quality_choice(connection, &changed);
            vec![
                row("Show filenames", names.upcast_ref()),
                row("Thumbnail quality", quality.upcast_ref()),
            ]
        }
        Show::Themes(_) => {
            let appearance = actions.appearance.clone();
            vec![button("Choose a theme", Rc::new(move |_| appearance())).upcast()]
        }
        Show::Links(_) => [
            ("Watch the videos", VIDEOS_URL),
            ("Website", crate::settings::WEBSITE_URL),
            ("YouTube", YOUTUBE_URL),
            ("GitHub", crate::settings::PROJECT_URL),
        ]
        .chunks(2)
        .map(|pair| {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            for &(name, url) in pair {
                let link = button(
                    name,
                    Rc::new(move |button| crate::settings::open_link(button, url)),
                );
                link.set_tooltip_text(Some(url));
                row.append(&link);
            }
            row.upcast()
        })
        .collect(),
    }
}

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
        // The honeycomb runs off its edges.
        hero.set_overflow(gtk::Overflow::Hidden);
        let copy = gtk::Box::new(gtk::Orientation::Vertical, 12);
        copy.set_valign(gtk::Align::Center);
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
        // Every page has the height of the tallest, so the logo above, the
        // titles and the arrows below stay where they are.
        let texts = gtk::Stack::new();
        texts.set_hhomogeneous(true);
        texts.set_vhomogeneous(true);
        let pages: Rc<Vec<(gtk::Box, gtk::Box)>> = Rc::new(
            (0..STEPS.len())
                .map(|step| {
                    let page = page_text(step);
                    texts.add_child(&page.0);
                    page
                })
                .collect(),
        );
        copy.append(&texts);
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
        // Neither long text nor a low window may widen it.
        let column = libadwaita::Clamp::new();
        column.set_maximum_size(COPY_WIDTH);
        column.set_tightening_threshold(COPY_WIDTH);
        column.set_size_request(COPY_WIDTH, -1);
        column.set_hexpand(false);
        column.set_margin_start(24);
        column.set_child(Some(&copy));
        hero.append(&column);

        let art = gtk::Picture::new();
        art.set_can_shrink(true);
        art.set_content_fit(gtk::ContentFit::Contain);
        art.set_margin_end(20);
        art.set_margin_top(20);
        art.set_margin_bottom(20);
        let photos = demo_photos();
        let beside = gtk::Stack::new();
        beside.set_size_request(1, 1);
        beside.set_hexpand(true);
        beside.set_vexpand(true);
        beside.add_child(&art);
        beside.add_child(&photos);
        hero.append(&beside);
        root.append(&hero);

        let heading = gtk::Label::new(Some("Get started"));
        heading.add_css_class("title-2");
        heading.set_xalign(0.0);
        root.append(&heading);
        let shortcuts = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        shortcuts.set_homogeneous(true);
        let page_actions = actions.clone();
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
        let photos_shown = Cell::new(false);
        let render: Rc<dyn Fn(usize)> = {
            let index = index.clone();
            let previous = previous.downgrade();
            let next = next.downgrade();
            Rc::new(move |step| {
                let step = step.min(STEPS.len() - 1);
                index.set(step);
                let (_, _, show) = STEPS[step];
                texts.set_visible_child(&pages[step].0);
                position.set_text(&format!("{} / {}", step + 1, STEPS.len()));
                if let Some(button) = previous.upgrade() {
                    button.set_sensitive(step > 0);
                }
                if let Some(button) = next.upgrade() {
                    button.set_sensitive(step + 1 < STEPS.len());
                }
                // All of them, as each counts for the height; and again each
                // time, as Settings may have changed one.
                for ((_, page), (_, _, show)) in pages.iter().zip(STEPS) {
                    while let Some(old) = page.first_child() {
                        page.remove(&old);
                    }
                    for choice in choices(show, &page_actions, &photos) {
                        page.append(&choice);
                    }
                }
                match show {
                    Show::Start(bytes)
                    | Show::Thumbnails(bytes)
                    | Show::Themes(bytes)
                    | Show::Links(bytes) => {
                        art.set_paintable(texture(bytes).as_ref());
                        beside.set_visible_child(&art);
                    }
                    Show::IndexPage | Show::MouseOver => {
                        if !photos_shown.replace(true) {
                            let demo = PHOTOS.map(texture);
                            for index in 0..comb::MOST_PHOTOS {
                                photos.show(index, demo[index % demo.len()].clone());
                            }
                        }
                        photos.set_roundness(look::now().roundness);
                        photos.queue_allocate();
                        beside.set_visible_child(&photos);
                    }
                }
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
        self.show(0);
    }

    pub fn show_news(&self) {
        self.show(NEWS_PAGE);
    }

    fn show(&self, step: usize) {
        self.active.set(true);
        (self.render)(step);
    }

    pub fn activate(&self) {
        if !self.active.replace(true) {
            (self.render)(0);
        }
    }
}
