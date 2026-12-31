use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use anyhow::Context;
use gtk::prelude::*;
use gtk4 as gtk;

use crate::{db, photo_object::PhotoObject, sidebar::SidebarFilter, thumbnail_display};

mod arrange;
mod comb;
mod hero;
pub(crate) mod look;
mod mosaic;
mod preview;
mod scrapbook;
mod setup;
use scrapbook::ScrapbookDashboard;
pub(crate) use setup::HomeSetupActions;
use setup::SetupHome;

type OpenPhoto = Rc<dyn Fn(Vec<PhotoObject>, usize, bool)>;
type PhotoCommand = Rc<dyn Fn(i64)>;
type Navigate = Rc<dyn Fn(SidebarFilter)>;

/// The normal Library is a single cinematic landing page.
const HOME_CSS: &str = r#"
.home-cinema-hero {
  border-radius: 16px;
  background: @pic_page_fill;
}
.home-cinema-title { font-size: 26px; font-weight: 400; }
.home-cinema-heading { font-size: 20px; font-weight: 700; }
.home-cinema-action { font-size: 13px; }
.home-cinema-summary { font-size: 12px; }
.home-cinema-medium .home-cinema-title { font-size: 36px; }
.home-cinema-medium .home-cinema-heading { font-size: 26px; }
.home-cinema-medium .home-cinema-action, .home-cinema-medium .home-cinema-caption { font-size: 15px; }
.home-cinema-medium .home-cinema-summary { font-size: 14px; }
.home-cinema-large .home-cinema-title { font-size: 46px; }
.home-cinema-large .home-cinema-heading { font-size: 32px; }
.home-cinema-large .home-cinema-action, .home-cinema-large .home-cinema-caption { font-size: 18px; }
.home-cinema-large .home-cinema-summary { font-size: 16px; }
.home-cinema-card { padding: 0; border-radius: 10px; }
.home-cinema-thumb { border-radius: 10px; background: @card_bg_color; }
.home-cinema-caption { font-size: 14px; font-weight: 600; }
.home-honeycomb .home-cinema-caption { font-size: 12px; }
.home-honeycomb.home-cinema-medium .home-cinema-caption { font-size: 14px; }
.home-honeycomb.home-cinema-large .home-cinema-caption { font-size: 17px; }
.home-honeycomb .home-cinema-card:hover, .home-honeycomb .home-cinema-card:active {
  background: none; box-shadow: none;
}
/* A hexagon without a photo. */
.home-honeycomb .home-cinema-thumb, .home-mosaic-photo { background: alpha(currentColor, 0.06); }
"#;

fn install_home_css(display: &gtk::gdk::Display) {
    use std::sync::OnceLock;
    static LOADED: OnceLock<()> = OnceLock::new();
    if LOADED.get().is_some() {
        return;
    }
    let provider = gtk::CssProvider::new();
    provider.load_from_string(HOME_CSS);
    gtk::style_context_add_provider_for_display(
        display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 5,
    );
    let _ = LOADED.set(());
}

struct PreviewImage {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
    /// A RAW edit whose develop is still to come.
    stand_in: bool,
}

struct Snapshot {
    data: db::LibraryHomeData,
    images: HashMap<i64, Arc<PreviewImage>>,
}

struct CinematicHome {
    photos: Rc<HomePhotos>,
    hero_menu: gtk::Button,
    #[cfg(test)]
    cards: Vec<gtk::Picture>,
    summary: gtk::Label,
    resume: gtk::Button,
    latest_edit: Rc<Cell<Option<i64>>>,
}

/// The photos on the page: which ones, and where.
struct HomePhotos {
    arrangement: arrange::Arrangement,
    previews: preview::Previews,
    hero_state: Rc<HeroState>,
    shown: Rc<arrange::Shown>,
}

/// The cards' previews come after those of the large photos.
const CARD_SPOTS: usize = comb::MOST_PHOTOS;

/// What the hero options menu needs from the last snapshot.
#[derive(Default)]
struct HeroState {
    pinned: Cell<bool>,
    shuffled: Cell<bool>,
    /// Shuffle Hero would change nothing.
    fixed: Cell<bool>,
}

/// A hero options command, carried out by the window with the library's
/// own connection; Home refreshes afterwards.
pub enum HeroCommand {
    Shuffle,
    /// Open the Library Hero album, creating it if needed.
    OpenAlbum,
    Reset,
}

pub type HeroCommandHandler = Rc<dyn Fn(HeroCommand) -> Result<(), String>>;

pub struct LibraryHome {
    pub root: gtk::ScrolledWindow,
    database: Rc<std::cell::RefCell<std::path::PathBuf>>,
    requests: mpsc::SyncSender<HomeRequest>,
    pending: Rc<Cell<bool>>,
    scrapbook: ScrapbookDashboard,
    setup: Rc<SetupHome>,
    presentations: gtk::Stack,
    manual_setup: Rc<Cell<bool>>,
    has_photos: Rc<Cell<Option<bool>>>,
    /// Where closing Help returns: the view Help was opened from.
    help_return: Rc<std::cell::RefCell<Option<Rc<dyn Fn()>>>>,
    hero_command: Rc<std::cell::RefCell<Option<HeroCommandHandler>>>,
}

struct HomeRequest {
    database: std::path::PathBuf,
    force: bool,
    scrapbook_album_id: Option<i64>,
}

#[cfg(test)]
#[path = "library_home_tests.rs"]
mod tests;

impl LibraryHome {
    pub fn new(
        database: std::path::PathBuf,
        navigate: Navigate,
        open: OpenPhoto,
        edit_photo: PhotoCommand,
        export_photo: PhotoCommand,
        setup_actions: HomeSetupActions,
    ) -> Self {
        if let Some(display) = gtk::gdk::Display::default() {
            install_home_css(&display);
        }
        let root = gtk::ScrolledWindow::new();
        root.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        root.set_hexpand(true);
        root.set_vexpand(true);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 16);
        content.set_margin_top(24);
        content.set_margin_bottom(24);
        content.set_margin_start(28);
        content.set_margin_end(28);
        let cinematic = CinematicHome::new(&root, &content, &navigate, &edit_photo, &open);
        let hero_menu = cinematic.hero_menu.clone();
        let hero_state = cinematic.photos.hero_state.clone();
        let status = gtk::Label::new(Some("Loading library…"));
        status.add_css_class("dim-label");
        content.append(&status);
        // Two real Library presentations, not a cream recolour of the same
        // GTK layout. ThemeEngine switches visibility without reconstructing
        // thumbnails or replacing the user's preferred photo views.
        content.add_css_class("scrapbook-standard-only");
        // Album clicks update the inline photo strip through the existing
        // background worker; they never navigate to the Albums page.
        let album_request: Rc<std::cell::RefCell<Option<Rc<dyn Fn(i64)>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let album_request_for_dashboard = album_request.clone();
        let on_album: Rc<dyn Fn(i64)> = Rc::new(move |album_id| {
            if let Some(request) = album_request_for_dashboard.borrow().as_ref() {
                request(album_id);
            }
        });
        let scrapbook = ScrapbookDashboard::new(
            &navigate,
            database.clone(),
            on_album,
            edit_photo,
            export_photo,
        );
        let pages = gtk::Box::new(gtk::Orientation::Vertical, 0);
        pages.append(&content);
        pages.append(&scrapbook.root);
        let setup = Rc::new(SetupHome::new(setup_actions));
        let presentations = gtk::Stack::new();
        presentations.set_hhomogeneous(false);
        presentations.set_vhomogeneous(false);
        presentations.add_named(&pages, Some("library"));
        presentations.add_named(&setup.root, Some("setup"));
        presentations.set_visible_child_name("library");
        root.set_child(Some(&presentations));
        let manual_setup = Rc::new(Cell::new(false));
        let has_photos = Rc::new(Cell::new(None::<bool>));
        let help_return: Rc<std::cell::RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
        {
            let stack = presentations.downgrade();
            let manual = manual_setup.clone();
            let populated = has_photos.clone();
            let help_return = help_return.clone();
            setup.close.connect_clicked(move |_| {
                manual.set(false);
                if populated.get() == Some(true) {
                    if let Some(stack) = stack.upgrade() {
                        stack.set_visible_child_name("library");
                    }
                }
                // Back to the view Help was opened from, if any.
                let back = help_return.borrow_mut().take();
                if let Some(back) = back {
                    back();
                }
            });
        }

        let database = Rc::new(std::cell::RefCell::new(database));
        let (requests, receiver) = mpsc::sync_channel::<HomeRequest>(1);
        let (sender, snapshots) = mpsc::channel();
        std::thread::spawn(move || worker(receiver, sender));
        let pending = Rc::new(Cell::new(false));
        album_request.replace(Some(Rc::new({
            let pending = pending.clone();
            let requests = requests.clone();
            let database = database.clone();
            move |album_id| {
                let request = HomeRequest {
                    database: database.borrow().clone(),
                    force: true,
                    scrapbook_album_id: Some(album_id),
                };
                // A pending snapshot is allowed to complete, but the selected
                // album stays in dashboard state until a matching one arrives.
                // Allow one album request to queue while an older refresh is
                // in flight. The dashboard rejects stale response snapshots.
                if requests.try_send(request).is_ok() {
                    pending.set(true);
                }
            }
        })));
        {
            let pending = pending.clone();
            let requests = requests.clone();
            let database = database.clone();
            let scrapbook_for_map = scrapbook.clone();
            root.connect_map(move |_| {
                let request = HomeRequest {
                    database: database.borrow().clone(),
                    force: true,
                    scrapbook_album_id: scrapbook_for_map.active_album(),
                };
                if !pending.replace(true) && requests.try_send(request).is_err() {
                    pending.set(false);
                }
            });
        }
        let hero_command: Rc<std::cell::RefCell<Option<HeroCommandHandler>>> = Rc::default();
        {
            let pending = pending.clone();
            let requests = requests.clone();
            let database = database.clone();
            let scrapbook = scrapbook.clone();
            let refresh: Rc<dyn Fn()> = Rc::new(move || {
                let request = HomeRequest {
                    database: database.borrow().clone(),
                    force: true,
                    scrapbook_album_id: scrapbook.active_album(),
                };
                if requests.try_send(request).is_ok() {
                    pending.set(true);
                }
            });
            install_hero_menu(&hero_menu, hero_state, hero_command.clone(), refresh);
        }
        let weak_root = root.downgrade();
        let database_for_tick = database.clone();
        let requests_for_tick = requests.clone();
        let pending_for_tick = pending.clone();
        let mut ticks = 0;
        let scrapbook_for_tick = scrapbook.clone();
        let setup_for_tick = setup.clone();
        let presentations_for_tick = presentations.clone();
        let manual_for_tick = manual_setup.clone();
        let has_photos_for_tick = has_photos.clone();
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let Some(root) = weak_root.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if let Ok((snapshot_database, result)) = snapshots.try_recv() {
                pending_for_tick.set(false);
                if snapshot_database != *database_for_tick.borrow() {
                    return glib::ControlFlow::Continue;
                }
                match result {
                    Ok(Some(snapshot)) => {
                        let snapshot = Rc::new(snapshot);
                        let populated = snapshot.data.photo_count > 0;
                        has_photos_for_tick.set(Some(populated));
                        setup_for_tick.close.set_visible(populated);
                        if !populated {
                            // Empty libraries always advance automatically when
                            // the first photos arrive, even if opened via Help.
                            manual_for_tick.set(false);
                            setup_for_tick.activate();
                            presentations_for_tick.set_visible_child_name("setup");
                        } else {
                            cinematic.populate(snapshot.clone());
                            if !manual_for_tick.get() {
                                presentations_for_tick.set_visible_child_name("library");
                            }
                        }
                        if scrapbook_for_tick.accepts_snapshot(&snapshot) {
                            scrapbook_for_tick.populate(&snapshot, &navigate, &open);
                        } else {
                            // A previous request finished during album switch:
                            // request the desired album immediately.
                            let selected = scrapbook_for_tick.active_album();
                            if !pending_for_tick.replace(true) {
                                let _ = requests_for_tick.try_send(HomeRequest {
                                    database: database_for_tick.borrow().clone(),
                                    force: true,
                                    scrapbook_album_id: selected,
                                });
                            }
                        }
                        status.set_visible(false);
                    }
                    Ok(None) => {
                        // A prior periodic no-op refresh may complete while
                        // the user changes albums. Force the new album query.
                        if scrapbook_for_tick.album_is_loading() {
                            let _ = requests_for_tick.try_send(HomeRequest {
                                database: database_for_tick.borrow().clone(),
                                force: true,
                                scrapbook_album_id: scrapbook_for_tick.active_album(),
                            });
                            pending_for_tick.set(true);
                        }
                    }
                    Err(error) => {
                        status.set_text(&format!("Could not load library: {error}"));
                        status.set_visible(true);
                    }
                }
            }
            ticks += 1;
            if ticks >= 20 {
                ticks = 0;
                let request = HomeRequest {
                    database: database_for_tick.borrow().clone(),
                    force: false,
                    scrapbook_album_id: scrapbook_for_tick.active_album(),
                };
                if root.is_mapped()
                    && !pending_for_tick.replace(true)
                    && requests_for_tick.try_send(request).is_err()
                {
                    pending_for_tick.set(false);
                }
            }
            glib::ControlFlow::Continue
        });
        Self {
            root,
            database,
            requests,
            pending,
            scrapbook,
            setup,
            presentations,
            manual_setup,
            help_return,
            has_photos,
            hero_command,
        }
    }

    /// Carries out the hero options menu (Shuffle, Open Hero Album, Reset);
    /// an error is shown and nothing changes.
    pub fn connect_hero_command(&self, handler: HeroCommandHandler) {
        self.hero_command.replace(Some(handler));
    }

    /// Reopen the same inline onboarding from the Getting Started action.
    pub fn setup_action(&self) -> Rc<dyn Fn()> {
        self.show_setup(SetupHome::restart)
    }

    /// The same, at the pages that tell what is new.
    pub fn news_action(&self) -> Rc<dyn Fn()> {
        self.show_setup(SetupHome::show_news)
    }

    fn show_setup(&self, show: fn(&SetupHome)) -> Rc<dyn Fn()> {
        let setup = self.setup.clone();
        let stack = self.presentations.downgrade();
        let manual = self.manual_setup.clone();
        let populated = self.has_photos.clone();
        Rc::new(move || {
            let Some(stack) = stack.upgrade() else {
                return;
            };
            manual.set(populated.get() != Some(false));
            setup.close.set_visible(populated.get() == Some(true));
            show(&setup);
            stack.set_visible_child_name("setup");
        })
    }

    /// Where closing Help returns (`None`: stay on the Library home). Set
    /// just before Help opens; the close button says which.
    pub fn help_return_setter(&self) -> Rc<dyn Fn(Option<Rc<dyn Fn()>>)> {
        let close = self.setup.close.downgrade();
        let help_return = self.help_return.clone();
        Rc::new(move |back| {
            if let Some(close) = close.upgrade() {
                close.set_label(if back.is_some() {
                    "Back"
                } else {
                    "Back to Library"
                });
            }
            help_return.replace(back);
        })
    }

    /// Whether Help (opened on a library with photos) is showing, so Escape
    /// can close it.
    pub fn help_open(&self) -> Rc<dyn Fn() -> bool> {
        let stack = self.presentations.downgrade();
        let manual = self.manual_setup.clone();
        let populated = self.has_photos.clone();
        Rc::new(move || {
            manual.get()
                && populated.get() == Some(true)
                && stack
                    .upgrade()
                    .is_some_and(|stack| stack.visible_child_name().as_deref() == Some("setup"))
        })
    }

    /// Close Help exactly as its Back button does.
    pub fn close_help_action(&self) -> Rc<dyn Fn()> {
        let close = self.setup.close.downgrade();
        Rc::new(move || {
            if let Some(close) = close.upgrade() {
                close.emit_clicked();
            }
        })
    }

    /// Explicit Index navigation dismisses Help, but never hides empty-library setup.
    pub fn index_action(&self) -> Rc<dyn Fn()> {
        let stack = self.presentations.downgrade();
        let manual = self.manual_setup.clone();
        let populated = self.has_photos.clone();
        let help_return = self.help_return.clone();
        Rc::new(move || {
            manual.set(false);
            help_return.replace(None);
            if populated.get() == Some(true) {
                if let Some(stack) = stack.upgrade() {
                    stack.set_visible_child_name("library");
                }
            }
        })
    }

    pub fn reload(&self, database: std::path::PathBuf) {
        self.scrapbook.reset_album();
        self.manual_setup.set(false);
        self.has_photos.set(None);
        self.setup.close.set_visible(false);
        self.presentations.set_visible_child_name("library");
        self.database.replace(database.clone());
        let request = HomeRequest {
            database,
            force: true,
            scrapbook_album_id: None,
        };
        self.pending.set(true);
        if self.requests.try_send(request).is_err() {
            self.pending.set(false);
        }
    }
}

fn worker(
    requests: mpsc::Receiver<HomeRequest>,
    sender: mpsc::Sender<(std::path::PathBuf, Result<Option<Snapshot>, String>)>,
) {
    let mut connection = None;
    let mut active_database = None;
    let mut version = None;
    let mut cache = HashMap::<String, Arc<PreviewImage>>::new();
    let mut missing = false;
    while let Ok(request) = requests.recv() {
        let request_database = request.database.clone();
        let result = (|| -> anyhow::Result<Option<Snapshot>> {
            if active_database.as_ref() != Some(&request.database) {
                connection = Some(rusqlite::Connection::open_with_flags(
                    &request.database,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                ));
                active_database = Some(request.database.clone());
                version = None;
                cache.clear();
                missing = false;
            }
            let connection = connection
                .as_ref()
                .context("library home connection is not initialized")?
                .as_ref()
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            connection.busy_timeout(Duration::from_millis(750))?;
            let current: i64 = connection.query_row("PRAGMA data_version", [], |row| row.get(0))?;
            if !request.force && version == Some(current) && !missing {
                return Ok(None);
            }
            let data = db::library_home_data_for_album(connection, request.scrapbook_album_id)?;
            let mut images = HashMap::new();
            let mut used = std::collections::HashSet::new();
            let mut loaded = false;
            missing = false;
            for photo in data
                .added
                .iter()
                .chain(&data.edited)
                .chain(&data.favorites)
                .chain(data.albums.iter().filter_map(|(_, cover)| cover.as_ref()))
                .chain(
                    data.scrapbook_albums
                        .iter()
                        .filter_map(|(_, cover)| cover.as_ref()),
                )
                .chain(&data.scrapbook_photos)
                .chain(&data.hero_pinned)
                .chain(&data.hero_album)
            {
                let path =
                    crate::thumbnail::cache_path(&photo.path, photo.mtime, photo.size_bytes)?;
                let request = thumbnail_display::request_for(
                    path.to_string_lossy().into_owned(),
                    photo.path.clone(),
                    photo.mtime.unwrap_or_default(),
                    photo.size_bytes.unwrap_or_default(),
                    photo.rotation,
                    photo.edit_recipe.clone(),
                    photo.width.unwrap_or_default(),
                    photo.height.unwrap_or_default(),
                    false,
                );
                used.insert(request.key.clone());
                // Replace a RAW edit's stand-in once its develop is stored.
                if cache.get(&request.key).is_some_and(|image| image.stand_in)
                    && !thumbnail_display::awaits_develop(&request)
                {
                    cache.remove(&request.key);
                }
                if !cache.contains_key(&request.key) {
                    if let thumbnail_display::DisplayOutcome::Loaded {
                        width,
                        height,
                        pixels,
                        stand_in,
                    } = thumbnail_display::load_edited_display_thumbnail(
                        &request,
                        crate::thumbnail::DevelopMiss::MakeOrQueue,
                    ) {
                        cache.insert(
                            request.key.clone(),
                            Arc::new(PreviewImage {
                                width,
                                height,
                                pixels,
                                stand_in,
                            }),
                        );
                        loaded = true;
                    } else {
                        missing = true;
                    }
                }
                if let Some(image) = cache.get(&request.key) {
                    missing |= image.stand_in;
                    images.insert(photo.id, image.clone());
                }
            }
            cache.retain(|key, _| used.contains(key));
            let changed = request.force || version != Some(current) || loaded;
            version = Some(current);
            Ok(changed.then_some(Snapshot { data, images }))
        })()
        .map_err(|error| error.to_string());
        if sender.send((request_database, result)).is_err() {
            break;
        }
    }
}

impl CinematicHome {
    fn new(
        root: &gtk::ScrolledWindow,
        content: &gtk::Box,
        navigate: &Navigate,
        edit_photo: &PhotoCommand,
        open: &OpenPhoto,
    ) -> Self {
        let hero_frame = gtk::Overlay::new();
        hero_frame.add_css_class("home-cinema-hero");
        hero_frame.set_overflow(gtk::Overflow::Hidden);
        hero_frame.set_size_request(-1, 360);
        hero_frame.set_hexpand(true);
        hero_frame.set_vexpand(false);

        // The large photos, in blocks or in a honeycomb. A click opens the
        // photo in the viewer, which goes on to the others.
        let shown = Rc::new(arrange::Shown::default());
        let mosaic = mosaic::Mosaic::new(comb::MOST_PHOTOS, {
            let (open, shown) = (open.clone(), shown.clone());
            Some(Rc::new(move |index| {
                let photos = shown.photos.borrow().clone();
                if index < photos.len() {
                    open(photos, index, false);
                }
            }))
        });

        // Draw the soft bottom shade across the actual hero allocation. A CSS
        // gradient on an empty overlay box did not reliably cover the photograph.
        let gradient = gtk::DrawingArea::new();
        gradient.set_halign(gtk::Align::Fill);
        gradient.set_valign(gtk::Align::Fill);
        gradient.set_hexpand(true);
        gradient.set_vexpand(true);
        gradient.set_can_target(false);
        gradient.set_draw_func(|area, cr, width, height| {
            // The left copy area is plain page colour; the photographs
            // start with a straight edge, no fade.
            let (r, g, b, a) = page_color(area.upcast_ref());
            let bottom = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, f64::from(height));
            bottom.add_color_stop_rgba(0.0, r, g, b, 0.0);
            bottom.add_color_stop_rgba(0.84, r, g, b, 0.0);
            bottom.add_color_stop_rgba(1.0, r, g, b, 0.10 * a);
            cr.rectangle(0.0, 0.0, f64::from(width), f64::from(height));
            if cr.set_source(&bottom).is_ok() {
                let _ = cr.fill();
            }
        });
        hero_frame.add_overlay(&gradient);

        let copy = gtk::Box::new(gtk::Orientation::Vertical, 12);
        copy.set_halign(gtk::Align::Start);
        copy.set_valign(gtk::Align::Center);
        copy.set_margin_start(32);
        copy.set_margin_end(16);
        let brand = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        brand.set_halign(gtk::Align::Start);
        // The logo sits on the page colour, not on the chrome: themes such
        // as Christmas have dark chrome (`dark: true`) over light pages.
        let mut logos = Vec::new();
        let dark_page = page_is_dark(content.upcast_ref());
        for (svg, white) in [
            (include_bytes!("../logo/logo-big-SVG.svg").as_slice(), true),
            (
                include_bytes!("../logo/logo-big-PNG-dark.svg").as_slice(),
                false,
            ),
        ] {
            let image = gtk::Picture::new();
            set_brand_logo(&image, svg, 180);
            image.set_halign(gtk::Align::Start);
            image.set_valign(gtk::Align::Center);
            image.set_content_fit(gtk::ContentFit::Contain);
            image.set_can_shrink(true);
            image.set_tooltip_text(Some("PIC — Personal Image Catalogue"));
            image.set_visible(white == dark_page);
            brand.append(&image);
            logos.push((image.clone(), svg));
        }
        copy.append(&brand);
        let title = gtk::Label::new(Some("Rediscover your photography."));
        title.set_wrap(true);
        title.set_max_width_chars(26);
        title.add_css_class("home-cinema-title");
        title.set_xalign(0.0);
        copy.append(&title);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let browse = gtk::Button::with_label("Browse Photos");
        browse.add_css_class("suggested-action");
        browse.add_css_class("home-cinema-action");
        {
            let navigate = navigate.clone();
            browse.connect_clicked(move |_| navigate(SidebarFilter::All));
        }
        actions.append(&browse);
        let resume = gtk::Button::with_label("Continue Editing");
        resume.set_sensitive(false);
        resume.add_css_class("home-cinema-action");
        let latest_edit = Rc::new(Cell::new(None));
        {
            let latest_edit = latest_edit.clone();
            let edit_photo = edit_photo.clone();
            resume.connect_clicked(move |_| {
                if let Some(id) = latest_edit.get() {
                    edit_photo(id);
                }
            });
        }
        actions.append(&resume);
        // Hero options: a plain button beside its siblings, opening a menu.
        // An image child, not an icon name, keeps GTK's icon-only
        // .image-button styling off it.
        let hero_menu = gtk::Button::new();
        hero_menu.set_child(Some(&gtk::Image::from_icon_name(
            "image-x-generic-symbolic",
        )));
        hero_menu.add_css_class("home-cinema-action");
        hero_menu.add_css_class("home-cinema-hero-menu");
        hero_menu.set_valign(gtk::Align::Center);
        hero_menu.set_tooltip_text(Some("Library Hero options"));
        hero_menu.update_property(&[gtk::accessible::Property::Label("Hero options")]);
        actions.append(&hero_menu);
        copy.append(&actions);

        let heading = gtk::Label::new(Some("Explore your library"));
        heading.add_css_class("home-cinema-heading");
        heading.set_xalign(0.0);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        row.set_homogeneous(true);
        let mut cards = Vec::new();
        let mut pictures = Vec::new();
        for (label, destination, icon) in [
            (
                "Recently Added",
                SidebarFilter::RecentlyAdded,
                "image-x-generic-symbolic",
            ),
            (
                "Recently Edited",
                SidebarFilter::History,
                "document-edit-symbolic",
            ),
            (
                "Favourites",
                SidebarFilter::Favorites,
                "emote-love-symbolic",
            ),
            ("Albums", SidebarFilter::Albums, "folder-symbolic"),
        ] {
            let button = gtk::Button::new();
            button.add_css_class("flat");
            button.add_css_class("home-cinema-card");
            button.set_hexpand(true);
            let body = gtk::Box::new(gtk::Orientation::Vertical, 7);
            let frame = gtk::Overlay::new();
            frame.add_css_class("home-cinema-thumb");
            frame.set_overflow(gtk::Overflow::Hidden);
            frame.set_size_request(1, 120);
            let picture = gtk::Picture::new();
            picture.set_can_shrink(true);
            picture.set_content_fit(gtk::ContentFit::Cover);
            picture.set_size_request(1, 1);
            let placeholder = gtk::Image::from_icon_name(icon);
            placeholder.set_pixel_size(24);
            placeholder.add_css_class("dim-label");
            frame.set_child(Some(&placeholder));
            frame.add_overlay(&picture);
            picture.set_halign(gtk::Align::Fill);
            picture.set_valign(gtk::Align::Fill);
            picture.set_can_target(false);
            let tile = mosaic::PhotoTile::new(&frame);
            body.append(&tile);
            let caption = gtk::Label::new(Some(label));
            caption.add_css_class("home-cinema-caption");
            caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
            caption.set_xalign(0.0);
            body.append(&caption);
            button.set_child(Some(&body));
            button.set_tooltip_text(Some(label));
            let navigate = navigate.clone();
            button.connect_clicked(move |_| navigate(destination));
            crate::photo_zoom::follow_pointer(&button, &picture);
            row.append(&button);
            pictures.push(picture);
            cards.push(arrange::Card {
                tile,
                frame,
                caption,
            });
        }
        let summary = gtk::Label::new(None);
        summary.add_css_class("dim-label");
        summary.add_css_class("home-cinema-summary");

        let previews = preview::Previews::new(spots(&mosaic, &pictures));
        let themed_logos: Vec<_> = logos.iter().map(|(logo, _)| logo.clone()).collect();
        let arrangement = arrange::Arrangement::new(arrange::Parts {
            content: content.clone(),
            mosaic,
            hero_frame,
            copy,
            logos,
            actions,
            buttons: vec![browse, resume.clone()],
            square: hero_menu.clone(),
            heading,
            row,
            cards,
            summary: summary.clone(),
        });
        let photos = Rc::new(HomePhotos {
            arrangement,
            previews,
            hero_state: Rc::default(),
            shown,
        });

        // Use the viewport allocation, not physical monitor pixels.
        let weak_content = content.downgrade();
        let weak_photos = Rc::downgrade(&photos);
        let previous_dark_page = Cell::new(dark_page);
        crate::frame_watch::watch(root, move |root, _| {
            let (Some(content), Some(photos)) = (weak_content.upgrade(), weak_photos.upgrade())
            else {
                return glib::ControlFlow::Break;
            };
            if !content.is_mapped() {
                return glib::ControlFlow::Continue;
            }
            // A theme switch restyles without a signal; follow the page colour.
            let dark_page = page_is_dark(content.upcast_ref());
            if previous_dark_page.replace(dark_page) != dark_page {
                // White for a dark page first, as made above.
                for (index, logo) in themed_logos.iter().enumerate() {
                    logo.set_visible((index == 0) == dark_page);
                }
            }
            // Blocks and the honeycomb show other photos.
            if photos.shown.page.get() != Some(look::now().page) {
                photos.choose();
            }
            photos.arrangement.fit(root.width(), root.height());
            photos.previews.tick();
            glib::ControlFlow::Continue
        });
        Self {
            photos,
            hero_menu,
            #[cfg(test)]
            cards: pictures,
            summary,
            resume,
            latest_edit,
        }
    }

    fn populate(&self, snapshot: Rc<Snapshot>) {
        let data = &snapshot.data;
        let latest = data
            .edited
            .iter()
            .find(|photo| {
                !photo
                    .history_caption
                    .as_deref()
                    .unwrap_or("")
                    .starts_with("Collage")
            })
            .map(|photo| photo.id);
        self.latest_edit.set(latest);
        self.resume.set_sensitive(latest.is_some());
        let cached = |photo: &&db::Photo| snapshot.images.contains_key(&photo.id);
        let covers = [
            data.added.iter().find(cached),
            data.edited.iter().find(cached),
            data.favorites.iter().find(cached),
            data.albums
                .iter()
                .filter_map(|(_, cover)| cover.as_ref())
                .find(cached),
        ];
        for (index, photo) in covers.into_iter().enumerate() {
            self.photos.previews.set(
                CARD_SPOTS + index,
                photo.map(|p| (p, snapshot.images[&p.id].as_ref())),
            );
        }
        self.summary.set_text(&format!(
            "{} photos   ·   {} favourites   ·   {} folders",
            data.photo_count, data.favorite_count, data.folder_count
        ));
        self.photos.shown.snapshot.replace(Some(snapshot));
        self.photos.choose();
    }
}

/// Where a preview goes: the large photos, then the cards.
fn spots(mosaic: &mosaic::Mosaic, cards: &[gtk::Picture]) -> Vec<preview::Spot> {
    let large = (0..comb::MOST_PHOTOS).map(|index| {
        let (sized, shown) = (mosaic.downgrade(), mosaic.downgrade());
        preview::Spot::new(
            move || {
                sized
                    .upgrade()
                    .map_or((0, 0), |mosaic| mosaic.photo_size(index))
            },
            move |photo| {
                if let Some(mosaic) = shown.upgrade() {
                    mosaic.show(index, photo);
                }
            },
        )
    });
    let cards = cards.iter().map(|card| {
        let (sized, shown) = (card.downgrade(), card.downgrade());
        preview::Spot::new(
            move || {
                sized.upgrade().map_or((0, 0), |card| {
                    let (width, height) = (f64::from(card.width()), f64::from(card.height()));
                    preview::physical(width, height, card.scale_factor())
                })
            },
            move |photo| match (shown.upgrade(), photo) {
                (Some(card), Some(photo)) => crate::photo_zoom::show(&card, photo.upcast_ref()),
                (Some(card), None) => card.set_paintable(gtk::gdk::Paintable::NONE),
                _ => {}
            },
        )
    });
    large.chain(cards).collect()
}

impl HomePhotos {
    /// Choose the large photos from the last snapshot's cached previews, for
    /// the look of now: `hero` for blocks, `comb` for the honeycomb.
    fn choose(&self) {
        let page = look::now().page;
        self.shown.page.set(Some(page));
        let snapshot = self.shown.snapshot.borrow();
        let Some(snapshot) = &*snapshot else {
            return;
        };
        let data = &snapshot.data;
        let candidate = |photo: &db::Photo| {
            snapshot.images.get(&photo.id).map(|image| hero::Candidate {
                id: photo.id,
                aspect: f64::from(image.width) / f64::from(image.height.max(1)),
                favorite: photo.favorite,
                clean: !strong_magenta_cast(image),
                pixels: i64::from(image.width) * i64::from(image.height),
            })
        };
        let pinned: Vec<_> = data.hero_pinned.iter().filter_map(candidate).collect();
        let album: Vec<_> = data.hero_album.iter().filter_map(candidate).collect();
        let library: Vec<_> = data
            .favorites
            .iter()
            .chain(&data.added)
            .chain(&data.edited)
            .filter_map(candidate)
            .collect();
        let is_pinned = !data.hero_pinned.is_empty();
        let (ids, spread, fixed) = match page {
            look::IndexPage::Blocks => {
                let composition = hero::compose(&pinned, &album, &library, data.hero_shuffle);
                (composition.ids(), false, is_pinned)
            }
            look::IndexPage::Honeycomb => {
                let choice = comb::choose(&pinned, &album, &library, data.hero_shuffle);
                let spread = matches!(choice, comb::Choice::Spread(_));
                (choice.ids(), spread, spread)
            }
        };
        self.hero_state.pinned.set(is_pinned);
        self.hero_state.shuffled.set(data.hero_shuffle != 0);
        self.hero_state.fixed.set(fixed);
        let sources: Vec<&db::Photo> = ids
            .iter()
            .filter_map(|id| {
                data.hero_pinned
                    .iter()
                    .chain(&data.hero_album)
                    .chain(&data.favorites)
                    .chain(&data.added)
                    .chain(&data.edited)
                    .find(|photo| photo.id == *id)
            })
            .collect();
        self.arrangement.set_photos(sources.len(), spread);
        for index in 0..comb::MOST_PHOTOS {
            self.previews.set(
                index,
                sources
                    .get(index)
                    .map(|&p| (p, snapshot.images[&p.id].as_ref())),
            );
        }
        self.shown
            .photos
            .replace(sources.into_iter().map(PhotoObject::from_photo).collect());
    }
}

/// The hero options menu on its button. The labels and enabled actions
/// follow the last snapshot each time it opens.
fn install_hero_menu(
    button: &gtk::Button,
    state: Rc<HeroState>,
    handler: Rc<std::cell::RefCell<Option<HeroCommandHandler>>>,
    refresh: Rc<dyn Fn()>,
) {
    let actions = gtk::gio::SimpleActionGroup::new();
    let run: Rc<dyn Fn(&gtk::Button, HeroCommand)> = Rc::new(move |button, command| {
        let Some(handler) = handler.borrow().clone() else {
            return;
        };
        match handler(command) {
            Ok(()) => refresh(),
            Err(error) => {
                use libadwaita::prelude::{AdwDialogExt, AlertDialogExt};
                let dialog = libadwaita::AlertDialog::builder()
                    .heading("Could not change the Library Hero")
                    .body(error)
                    .build();
                dialog.add_response("close", "Close");
                dialog.present(Some(button));
            }
        }
    });
    let weak_button = button.downgrade();
    let add = |name: &str, command: Rc<dyn Fn(&HeroState) -> HeroCommand>| {
        let action = gtk::gio::SimpleAction::new(name, None);
        let state = state.clone();
        let run = run.clone();
        let weak_button = weak_button.clone();
        action.connect_activate(move |_, _| {
            if let Some(button) = weak_button.upgrade() {
                run(&button, command(&state));
            }
        });
        actions.add_action(&action);
        action
    };
    let shuffle = add("shuffle", Rc::new(|_| HeroCommand::Shuffle));
    add("open-album", Rc::new(|_| HeroCommand::OpenAlbum));
    let reset = add("reset", Rc::new(|_| HeroCommand::Reset));
    button.insert_action_group("hero", Some(&actions));

    let popover = gtk::PopoverMenu::from_model(None::<&gtk::gio::MenuModel>);
    popover.set_has_arrow(true);
    popover.set_parent(button);
    {
        let weak = popover.downgrade();
        button.connect_destroy(move |_| {
            if let Some(popover) = weak.upgrade() {
                popover.unparent();
            }
        });
    }
    button.connect_clicked(move |_| {
        let pinned = state.pinned.get();
        // Chosen photos (Set as Hero) stay put: Reset first to shuffle. A
        // honeycomb still has library photos round several of them.
        shuffle.set_enabled(!state.fixed.get());
        reset.set_enabled(pinned || state.shuffled.get());
        let menu = gtk::gio::Menu::new();
        let first = gtk::gio::Menu::new();
        first.append(Some("Shuffle Hero"), Some("hero.shuffle"));
        menu.append_section(None, &first);
        let second = gtk::gio::Menu::new();
        second.append(Some("Open Hero Album"), Some("hero.open-album"));
        second.append(Some("Reset to Automatic"), Some("hero.reset"));
        menu.append_section(None, &second);
        popover.set_menu_model(Some(&menu));
        popover.popup();
    });
}

/// The page colour Home is drawn on, as the hero's text block and collage gaps use it.
fn page_color(widget: &gtk::Widget) -> (f64, f64, f64, f64) {
    let color = crate::coverflow::lookup_theme_color(widget, "pic_page_fill")
        .or_else(|| crate::coverflow::lookup_theme_color(widget, "theme_bg_color"))
        .or_else(|| crate::coverflow::lookup_theme_color(widget, "window_bg_color"))
        .unwrap_or_else(|| {
            if libadwaita::StyleManager::default().is_dark() {
                gtk::gdk::RGBA::new(0.12, 0.12, 0.12, 1.0)
            } else {
                gtk::gdk::RGBA::new(0.97, 0.97, 0.97, 1.0)
            }
        });
    (
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()),
    )
}

// Conservative automatic-selection heuristic only: never alter image pixels,
// and never override a manually selected image. Sample a bounded number of
// RGBA pixels to avoid choosing strongly magenta-dominated previews.
fn strong_magenta_cast(image: &PreviewImage) -> bool {
    let pixels = image.pixels.chunks_exact(4);
    let stride = (pixels.len() / 512).max(1);
    let mut total = 0;
    let mut magenta = 0;
    for pixel in pixels.step_by(stride) {
        let (r, g, b) = (
            i32::from(pixel[0]),
            i32::from(pixel[1]),
            i32::from(pixel[2]),
        );
        if pixel[3] == 0 {
            continue;
        }
        total += 1;
        if r > 50 && b > 50 && r - g > 30 && b - g > 30 {
            magenta += 1;
        }
    }
    total > 0 && magenta * 2 > total
}

// Rasterise at the intended logical size, so the texture's natural
// size cannot override the requested layout geometry.
/// Whether the page colour Home is drawn on is dark, by its luminance; the
/// libadwaita scheme only when the theme names no page colour.
fn page_is_dark(widget: &gtk::Widget) -> bool {
    crate::coverflow::lookup_theme_color(widget, "theme_bg_color")
        .or_else(|| crate::coverflow::lookup_theme_color(widget, "window_bg_color"))
        .map(|color| 0.2126 * color.red() + 0.7152 * color.green() + 0.0722 * color.blue() < 0.5)
        .unwrap_or_else(|| libadwaita::StyleManager::default().is_dark())
}

const BRAND_LOGO_DATA: &str = "pic-brand-logo";

/// Draw the big PIC logo. A theme may recolour it with
/// `@define-color pic_brand_logo_fg` (the letters) and `pic_brand_logo_dot`
/// (Terminal); the logo is redrawn when it is shown and after every theme
/// switch.
pub(crate) fn set_brand_logo(picture: &gtk::Picture, svg: &[u8], width: i32) {
    // SAFETY: this key only ever holds `(Vec<u8>, i32)`.
    let first = unsafe { picture.data::<(Vec<u8>, i32)>(BRAND_LOGO_DATA).is_none() };
    unsafe { picture.set_data(BRAND_LOGO_DATA, (svg.to_vec(), width)) };
    if first {
        picture.connect_map(rerender_brand_logo);
        let weak = picture.downgrade();
        crate::window::theme::on_theme_applied(move || {
            let Some(picture) = weak.upgrade() else {
                return false;
            };
            rerender_brand_logo(&picture);
            true
        });
    }
    render_brand_logo(picture, svg, width);
}

fn rerender_brand_logo(picture: &gtk::Picture) {
    // SAFETY: as in `set_brand_logo`.
    let stored = unsafe {
        picture
            .data::<(Vec<u8>, i32)>(BRAND_LOGO_DATA)
            .map(|data| data.as_ref().clone())
    };
    if let Some((svg, width)) = stored {
        render_brand_logo(picture, &svg, width);
    }
}

fn render_brand_logo(picture: &gtk::Picture, svg: &[u8], width: i32) {
    let height = (f64::from(width) * 224.793 / 408.171).round() as i32;
    picture.set_size_request(width, height);
    #[allow(deprecated)] // Theme colour lookup has no GTK 4.12 replacement.
    let (letters, dot) = {
        let context = picture.style_context();
        (
            context.lookup_color("pic_brand_logo_fg"),
            context.lookup_color("pic_brand_logo_dot"),
        )
    };
    let hex = |c: gtk::gdk::RGBA| {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!(
            "#{:02x}{:02x}{:02x}",
            byte(c.red()),
            byte(c.green()),
            byte(c.blue())
        )
    };
    let themed;
    let svg = match (letters, dot, std::str::from_utf8(svg)) {
        (None, None, _) | (_, _, Err(_)) => svg,
        (letters, dot, Ok(text)) => {
            let mut text = text.to_owned();
            if let Some(letters) = letters {
                let letters = hex(letters);
                text = text
                    .replace("#ffffff", &letters)
                    .replace("#000000", &letters);
            }
            if let Some(dot) = dot {
                text = text.replace("#0c0eed", &hex(dot));
            }
            themed = text;
            themed.as_bytes()
        }
    };
    let pixbuf = gtk::gdk_pixbuf::PixbufLoader::with_type("svg")
        .ok()
        .and_then(|loader| {
            loader.set_size(width, height);
            loader.write(svg).ok()?;
            loader.close().ok()?;
            loader.pixbuf()
        });
    if let Some(pixbuf) = pixbuf {
        let texture = gtk::gdk::Texture::for_pixbuf(&pixbuf);
        picture.set_paintable(Some(&texture));
    }
}
