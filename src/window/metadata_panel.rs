//! Native, theme-inheriting metadata controls. All facet queries run off-thread.
use super::metadata_panel_presentation as presentation;
use super::*;
use db::filters::{Facet, Field, Filters};
use db::{BrowseScope, Destination};
use std::sync::{
    atomic::{AtomicBool, Ordering as AtomicOrdering},
    Arc,
};

const VISIBLE_FILTERS_SETTING: &str = "photo-metadata-visible-filters";
/// Window action behind the filter row's Save as Smart Album… button.
pub(super) const SAVE_FILTERS_AS_SMART_ALBUM_ACTION: &str = "win.save-filters-as-smart-album";
const EXPLORER_COLUMNS_SETTING: &str = "photo-metadata-explorer-columns";
const EXPLORER_WIDTHS_SETTING: &str = "photo-metadata-explorer-widths";
const DEFAULT_VISIBLE_FILTERS: &[Field] = &[
    Field::Camera,
    Field::CameraMake,
    Field::CaptureDate,
    Field::FileType,
    Field::Files,
    Field::Orientation,
    Field::Tags,
];

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct VisibleFilterSelection {
    fields: Vec<Field>,
    rating: bool,
    /// "Photos or videos" was added for a library with videos on. Once: the
    /// user may take it out again.
    #[serde(default)]
    kind_offered: bool,
}

impl VisibleFilterSelection {
    /// Whether this changed the selection.
    fn offer_kind(&mut self, videos: bool) -> bool {
        if !videos || self.kind_offered {
            return false;
        }
        self.kind_offered = true;
        if !self.fields.contains(&Field::Kind) {
            let file_type = self.fields.iter().position(|field| *field == Field::FileType);
            let place = file_type.map_or(self.fields.len(), |place| place + 1);
            self.fields.insert(place, Field::Kind);
        }
        true
    }
}

fn load_visible_filters(connection: &Connection) -> VisibleFilterSelection {
    db::setting(connection, VISIBLE_FILTERS_SETTING)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<VisibleFilterSelection>(&raw).ok())
        .map(|mut selection| {
            if selection.fields
                == [
                    Field::Camera,
                    Field::Lens,
                    Field::Iso,
                    Field::CaptureDate,
                    Field::FileType,
                ]
            {
                selection.fields = DEFAULT_VISIBLE_FILTERS.to_vec();
            }
            if selection.rating && !selection.fields.contains(&Field::Rating) {
                selection.fields.push(Field::Rating);
            }
            selection
        })
        .unwrap_or_else(|| VisibleFilterSelection {
            fields: DEFAULT_VISIBLE_FILTERS
                .iter()
                .copied()
                .chain([Field::Rating])
                .collect(),
            rating: true,
            kind_offered: false,
        })
}

fn load_explorer_fields(connection: &Connection) -> Vec<Field> {
    db::setting(connection, EXPLORER_COLUMNS_SETTING)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<Field>>(&raw).ok())
        .map(unique_explorer_fields)
        .map(|fields| {
            if fields == [Field::Camera, Field::Lens, Field::Iso, Field::FileType] {
                vec![Field::Camera, Field::Aperture, Field::Shutter]
            } else {
                fields
            }
        })
        .filter(|fields: &Vec<Field>| !fields.is_empty())
        .unwrap_or_else(|| vec![Field::Camera, Field::Aperture, Field::Shutter])
}

fn unique_explorer_fields(fields: Vec<Field>) -> Vec<Field> {
    let mut unique = Vec::new();
    for field in fields
        .into_iter()
        .filter(|field| Field::ALL.contains(field))
    {
        if unique.len() == 8 {
            break;
        }
        if !unique.contains(&field) {
            unique.push(field);
        }
    }
    unique
}

fn explorer_field_choices(selected: &[Field], current_index: usize) -> Vec<Field> {
    let mut choices: Vec<_> = Field::ALL
        .into_iter()
        .filter(|candidate| {
            !selected
                .iter()
                .enumerate()
                .any(|(index, field)| index != current_index && field == candidate)
        })
        .collect();
    choices.sort_by_key(|field| field.label().to_lowercase());
    choices
}

#[cfg(test)]
mod explorer_field_tests {
    use super::*;

    #[test]
    fn photos_or_videos_is_offered_once_when_videos_are_on() {
        // As saved before there were videos.
        let mut selection: VisibleFilterSelection =
            serde_json::from_str(r#"{"fields":["FileType","Tags"],"rating":false}"#).unwrap();
        assert!(!selection.offer_kind(false));
        assert!(selection.offer_kind(true));
        assert_eq!(selection.fields, [Field::FileType, Field::Kind, Field::Tags]);
        // The user takes it out: it stays out.
        selection.fields.retain(|field| *field != Field::Kind);
        assert!(!selection.offer_kind(true));
    }

    #[test]
    fn saved_explorer_columns_drop_duplicate_categories_and_keep_order() {
        assert_eq!(
            unique_explorer_fields(vec![
                Field::Camera,
                Field::FileType,
                Field::Camera,
                Field::Lens
            ]),
            vec![Field::Camera, Field::FileType, Field::Lens]
        );
    }

    #[test]
    fn dropdown_choices_hide_categories_used_by_other_columns() {
        let choices = explorer_field_choices(&[Field::Camera, Field::FileType, Field::Lens], 1);
        assert!(!choices.contains(&Field::Camera));
        assert!(!choices.contains(&Field::Lens));
        assert!(choices.contains(&Field::FileType));
        assert_eq!(choices.len(), Field::ALL.len() - 2);
    }

    #[test]
    fn dropdown_choices_are_sorted_by_label_ascending() {
        let choices = explorer_field_choices(&[Field::Camera], 0);
        assert!(choices
            .windows(2)
            .all(|pair| pair[0].label().to_lowercase() <= pair[1].label().to_lowercase()));
    }

    #[test]
    fn rating_is_available_as_an_all_view_column() {
        assert!(explorer_field_choices(&[Field::Camera], 0).contains(&Field::Rating));
    }

    #[test]
    fn files_is_available_as_an_all_view_column() {
        assert!(explorer_field_choices(&[Field::Camera], 0).contains(&Field::Files));
    }
}

struct ExplorerColumn {
    root: gtk::Box,
    choose: gtk::DropDown,
    search: gtk::SearchEntry,
    list: gtk::Box,
    width: Rc<Cell<i32>>,
    add: gtk::Button,
    remove: gtk::Button,
    field: Rc<Cell<Field>>,
    choices: Rc<RefCell<Vec<Field>>>,
    updating_choices: Rc<Cell<bool>>,
}

pub(super) struct MetadataPanel {
    pub button: gtk::ToggleButton,
    pub root: gtk::Box,
    explorer_revealer: gtk::Revealer,
    all_button: gtk::ToggleButton,
    filter_controls: gtk::Box,
    individual_controls: gtk::ScrolledWindow,
    /// The viewer is in front: the toggle and the panel are the viewer's.
    lightbox_open: Cell<bool>,
    /// The gallery's toggle while the viewer is in front.
    gallery_toggled: Cell<bool>,
    swapping: Cell<bool>,
    viewer_top: Cell<i32>,
    compare_open: Cell<bool>,
    immersive: Cell<bool>,
    navigation_view: RefCell<Option<(String, sidebar::SidebarFilter)>>,
    connection: Rc<RefCell<Connection>>,
    scope: Rc<dyn Fn() -> BrowseScope>,
    changed: Rc<dyn Fn()>,
    rating: Rc<dyn Fn(RatingFilter)>,
    state: RefCell<Filters>,
    chips: gtk::Box,
    chips_scroll: gtk::ScrolledWindow,
    indicator: gtk::Label,
    photo_count: gtk::Label,
    active_count: gtk::Label,
    status: gtk::Label,
    indexing: gtk::Box,
    operation_progress: RefCell<Option<Rc<super::OperationProgressUi>>>,
    index_button: gtk::Button,
    pin_button: gtk::ToggleButton,
    /// Save as Smart Album…: copies the active filters into a new album.
    save_smart_album: gtk::Button,
    cancel_button: gtk::Button,
    cancel: RefCell<Option<Arc<AtomicBool>>>,
    database: RefCell<Option<std::path::PathBuf>>,
    revision: Cell<u64>,
    request: Cell<u64>,
    count_request: Cell<u64>,
    filter_selection: RefCell<VisibleFilterSelection>,
    filter_options: RefCell<Vec<(Option<Field>, gtk::CheckButton)>>,
    filter_buttons: RefCell<Vec<(Field, gtk::MenuButton)>>,
    explorer_columns: gtk::Box,
    explorer: RefCell<Vec<ExplorerColumn>>,
}
impl MetadataPanel {
    pub fn new(
        connection: Rc<RefCell<Connection>>,
        scope: Rc<dyn Fn() -> BrowseScope>,
        changed: Rc<dyn Fn()>,
        rating: Rc<dyn Fn(RatingFilter)>,
    ) -> Rc<Self> {
        let button = gtk::ToggleButton::new();
        button.add_css_class("metadata-filter-toggle");
        button.add_css_class("metadata-header-toggle");
        button.set_tooltip_text(Some("Photo filters"));
        crate::toolbar_action::adopt(&button, "Filters");
        // Icon-only beside Sort and the existing rating button in the top bar.
        let title = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        title.set_halign(gtk::Align::Center);
        title.set_valign(gtk::Align::Center);
        title.append(&gtk::Image::from_icon_name(
            crate::toolbar_action::icons::FILTERS,
        ));
        let indicator = gtk::Label::new(None);
        indicator.add_css_class("caption");
        indicator.set_visible(false);
        title.append(&indicator);
        button.set_child(Some(&title));
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("metadata-filter-panel");
        // Metadata options never occupy photo-grid space until the header toggle is used.
        root.set_visible(false);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        // Its inset is CSS padding (metadata_filter_layout.css), so a theme
        // can paint the whole panel through this box: the shared compact-row
        // rule keeps the root itself transparent above every theme.
        body.add_css_class("metadata-filter-body");
        root.append(&body);

        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        toolbar.add_css_class("metadata-filter-toolbar");
        // ALL stays first; individual filters follow in their chosen order.
        let all_button = gtk::ToggleButton::with_label("ALL");
        all_button.add_css_class("metadata-filter-all");
        all_button.set_tooltip_text(Some("Show all metadata columns"));
        all_button.update_property(&[gtk::accessible::Property::Label(
            "Switch between individual filters and all metadata columns",
        )]);
        toolbar.append(&all_button);
        // Reserve the flexible space between ALL and the right-aligned summary.
        let middle = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        middle.add_css_class("metadata-filter-middle");
        middle.set_hexpand(true);
        let controls_scroll = gtk::ScrolledWindow::new();
        controls_scroll.set_min_content_width(1);
        controls_scroll.set_max_content_height(42);
        controls_scroll.set_hexpand(true);
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        controls.add_css_class("metadata-filter-controls");
        let filters_button = gtk::MenuButton::new();
        filters_button.add_css_class("metadata-filter-choice");
        filters_button.add_css_class("quick-filter-add");
        filters_button.set_icon_name("list-add-symbolic");
        filters_button
            .update_property(&[gtk::accessible::Property::Label("Choose filter categories")]);
        filters_button.set_tooltip_text(Some("Choose filter categories"));
        let filters_popover = gtk::Popover::new();
        let filters_list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        filters_list.add_css_class("metadata-filter-options");
        filters_list.set_margin_start(10);
        filters_list.set_margin_end(10);
        filters_list.set_margin_top(8);
        filters_list.set_margin_bottom(8);
        let filters_scroll = gtk::ScrolledWindow::new();
        filters_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        filters_scroll.set_min_content_width(220);
        filters_scroll.set_min_content_height(240);
        filters_scroll.set_max_content_height(300);
        filters_scroll.set_propagate_natural_width(true);
        filters_scroll.set_propagate_natural_height(true);
        filters_scroll.set_child(Some(&filters_list));
        filters_popover.set_child(Some(&filters_scroll));
        filters_button.set_popover(Some(&filters_popover));
        controls_scroll.set_child(Some(&controls));
        filter_strip_scrolling(&controls_scroll);
        middle.append(&controls_scroll);
        let chips = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        chips.add_css_class("metadata-selected-chips");
        let chips_scroll = gtk::ScrolledWindow::new();
        chips_scroll.add_css_class("metadata-chips-scroll");
        chips_scroll.set_min_content_width(1);
        chips_scroll.set_max_content_height(42);
        chips_scroll.set_hexpand(true);
        chips_scroll.set_child(Some(&chips));
        chips_scroll.set_visible(false);
        filter_strip_scrolling(&chips_scroll);
        middle.append(&chips_scroll);
        toolbar.append(&middle);

        let summary = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        summary.add_css_class("metadata-filter-summary");
        let photo_count = gtk::Label::new(Some("— photos"));
        photo_count.add_css_class("dim-label");
        summary.append(&photo_count);
        let active_count = gtk::Label::new(None);
        active_count.add_css_class("metadata-filter-active-count");
        summary.append(&active_count);
        let clear = gtk::Button::with_label("Clear");
        clear.add_css_class("metadata-filter-clear");
        clear.set_tooltip_text(Some("Clear all filters"));
        clear.update_property(&[gtk::accessible::Property::Label("Clear all filters")]);
        summary.append(&clear);
        let save_smart_album = gtk::Button::from_icon_name("pic-smart-album-symbolic");
        save_smart_album.add_css_class("metadata-filter-utility");
        save_smart_album.add_css_class("metadata-filter-save-smart-album");
        save_smart_album.set_tooltip_text(Some("Save as Smart Album…"));
        save_smart_album
            .update_property(&[gtk::accessible::Property::Label("Save as Smart Album…")]);
        // Activated by hand rather than as an actionable widget, so its
        // sensitivity follows the active filters, not just the action.
        save_smart_album.connect_clicked(|button| {
            if let Err(error) = button.activate_action(SAVE_FILTERS_AS_SMART_ALBUM_ACTION, None) {
                eprintln!("Could not open Save as Smart Album: {error}");
            }
        });
        save_smart_album.set_sensitive(false);
        summary.append(&save_smart_album);
        let index_button = gtk::Button::from_icon_name("network-transmit-receive-symbolic");
        index_button.add_css_class("metadata-filter-utility");
        index_button.set_tooltip_text(Some("Index missing metadata"));
        index_button.update_property(&[gtk::accessible::Property::Label("Index missing metadata")]);
        summary.append(&index_button);
        let pin_button = gtk::ToggleButton::new();
        pin_button.set_child(Some(&gtk::Image::from_icon_name("view-pin-symbolic")));
        pin_button.add_css_class("metadata-filter-utility");
        pin_button.add_css_class("metadata-filter-pin");
        pin_button.set_tooltip_text(Some("Keep filters open"));
        pin_button.update_property(&[gtk::accessible::Property::Label(
            "Keep filters open",
        )]);
        pin_button.set_active(
            db::setting(&connection.borrow(), "metadata_filter_pinned")
                .ok()
                .flatten()
                .as_deref()
                == Some("1"),
        );
        summary.append(&pin_button);

        toolbar.append(&summary);
        body.append(&toolbar);
        let explorer_scroll = gtk::ScrolledWindow::new();
        explorer_scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        explorer_scroll.set_propagate_natural_width(false);
        explorer_scroll.set_min_content_width(1);
        explorer_scroll.set_hexpand(true);
        // Facet lists are replaced with a loading row whenever the scope
        // changes. Keep the explorer viewport fixed so that transient natural
        // height changes do not resize the gallery above/below it.
        explorer_scroll.set_min_content_height(220);
        explorer_scroll.set_max_content_height(220);
        explorer_scroll.set_propagate_natural_height(false);
        let columns = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        columns.set_hexpand(true);
        explorer_scroll.set_child(Some(&columns));
        explorer_scroll.add_css_class("metadata-explorer");
        let explorer_revealer = gtk::Revealer::new();
        explorer_revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        explorer_revealer.set_transition_duration(150);
        explorer_revealer.set_reveal_child(false);
        explorer_revealer.set_child(Some(&explorer_scroll));
        explorer_revealer.set_child_visible(false);
        body.append(&explorer_revealer);
        let indexing = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        indexing.set_visible(false);
        let cancel_button = gtk::Button::with_label("Cancel");
        cancel_button.set_visible(false);
        indexing.append(&cancel_button);
        let status = gtk::Label::new(None);
        status.set_visible(false);
        status.set_wrap(true);
        status.set_xalign(0.0);
        status.set_hexpand(true);
        status.add_css_class("dim-label");
        status.add_css_class("caption");
        indexing.append(&status);
        // Progress is shown in the shared search-area notification.
        let database = db::connection_path(&connection.borrow()).ok();
        let state = Filters::load(&connection.borrow());
        let visible_filters = load_visible_filters(&connection.borrow());
        let explorer_fields = load_explorer_fields(&connection.borrow());
        let panel = Rc::new(Self {
            button,
            root,
            explorer_revealer,
            all_button: all_button.clone(),
            filter_controls: controls.clone(),
            // Hide only the buttons when ALL is active, not their expanding
            // scroll host. That host reserves flexible width so counts and
            // Clear all never jump left next to ALL.
            individual_controls: controls_scroll,
            lightbox_open: Cell::new(false),
            gallery_toggled: Cell::new(false),
            swapping: Cell::new(false),
            viewer_top: Cell::new(0),
            compare_open: Cell::new(false),
            immersive: Cell::new(false),
            navigation_view: RefCell::new(None),
            connection,
            scope,
            changed,
            rating,
            state: RefCell::new(state),
            chips,
            chips_scroll,
            indicator,
            photo_count,
            active_count,
            status,
            indexing,
            operation_progress: RefCell::new(None),
            index_button,
            pin_button,
            save_smart_album,
            cancel_button,
            cancel: RefCell::new(None),
            database: RefCell::new(database),
            revision: Cell::new(0),
            request: Cell::new(0),
            count_request: Cell::new(0),
            filter_selection: RefCell::new(visible_filters),
            filter_options: RefCell::new(Vec::new()),
            filter_buttons: RefCell::new(Vec::new()),
            explorer_columns: columns,
            explorer: RefCell::new(Vec::new()),
        });
        for field in Field::ALL {
            if field == Field::Rating {
                continue;
            }
            let menu = gtk::MenuButton::new();
            menu.add_css_class("metadata-filter-choice");
            menu.set_label(if field == Field::CameraMake {
                "Manufacturer"
            } else {
                field.label()
            });
            menu.set_visible(panel.filter_selection.borrow().fields.contains(&field));
            let popover = gtk::Popover::new();
            let content = gtk::Box::new(gtk::Orientation::Vertical, 2);
            content.add_css_class("metadata-filter-value-choices");
            content.set_margin_start(2);
            content.set_margin_end(2);
            content.set_margin_top(8);
            content.set_margin_bottom(8);
            popover.set_child(Some(&content));
            menu.set_popover(Some(&popover));
            let weak = Rc::downgrade(&panel);
            popover.connect_show(move |_| {
                if let Some(panel) = weak.upgrade() {
                    panel.populate_editor(field, &content);
                }
            });
            controls.append(&menu);
            panel.filter_buttons.borrow_mut().push((field, menu));

            let option = gtk::CheckButton::with_label(field.label());
            option.set_active(panel.filter_selection.borrow().fields.contains(&field));
            filters_list.append(&option);
            let weak = Rc::downgrade(&panel);
            option.connect_toggled(move |check| {
                if let Some(panel) = weak.upgrade() {
                    let mut selection = panel.filter_selection.borrow_mut();
                    if check.is_active() {
                        if !selection.fields.contains(&field) {
                            selection.fields.push(field);
                        }
                    } else {
                        selection.fields.retain(|selected| *selected != field);
                    }
                    drop(selection);
                    panel.sync_filter_visibility();
                    panel.save_visible_filters();
                }
            });
            panel
                .filter_options
                .borrow_mut()
                .push((Some(field), option));
        }
        // Route to the existing rating state and controls, not a second rating model.
        let rating_button = gtk::MenuButton::new();
        rating_button.add_css_class("metadata-filter-choice");
        rating_button.set_label("Rating");
        let rating_popover = gtk::Popover::new();
        let ratings = gtk::Box::new(gtk::Orientation::Vertical, 2);
        for (label, choice) in [
            ("Any rating", RatingFilter::All),
            ("All Stars", RatingFilter::AllStars),
            ("Unrated", RatingFilter::Unrated),
            ("1 star", RatingFilter::One),
            ("2 stars", RatingFilter::Two),
            ("3 stars", RatingFilter::Three),
            ("4 stars", RatingFilter::Four),
            ("5 stars", RatingFilter::Five),
        ] {
            let b = gtk::Button::with_label(label);
            b.add_css_class("flat");
            let weak = Rc::downgrade(&panel);
            let popup = rating_popover.downgrade();
            b.connect_clicked(move |_| {
                if let Some(panel) = weak.upgrade() {
                    (panel.rating)(choice);
                    panel.sync();
                }
                if let Some(p) = popup.upgrade() {
                    p.popdown();
                }
            });
            ratings.append(&b);
        }
        rating_popover.set_child(Some(&ratings));
        rating_button.set_popover(Some(&rating_popover));
        controls.append(&rating_button);
        controls.append(&filters_button);
        // Indexing belongs with the toolbar utilities, not the filter chips.
        let rating_option = gtk::CheckButton::with_label("Rating");
        let rating_visible = panel.filter_selection.borrow().rating;
        rating_button.set_visible(rating_visible);
        rating_option.set_active(rating_visible);
        filters_list.append(&rating_option);
        panel
            .filter_buttons
            .borrow_mut()
            .push((Field::Rating, rating_button.clone()));
        let weak = Rc::downgrade(&panel);
        rating_option.connect_toggled(move |check| {
            if let Some(panel) = weak.upgrade() {
                let mut selection = panel.filter_selection.borrow_mut();
                selection.rating = check.is_active();
                selection.fields.retain(|field| *field != Field::Rating);
                if check.is_active() {
                    selection.fields.push(Field::Rating);
                }
                drop(selection);
                panel.sync_filter_visibility();
                panel.save_visible_filters();
            }
        });
        panel
            .filter_options
            .borrow_mut()
            .push((None, rating_option));
        panel.sync_filter_visibility();
        let weak = Rc::downgrade(&panel);
        let filters_list_for_sort = filters_list.clone();
        filters_popover.connect_show(move |_| {
            if let Some(panel) = weak.upgrade() {
                for (field, option) in panel.filter_options.borrow().iter() {
                    let active = match field {
                        Some(field) => panel.filter_selection.borrow().fields.contains(field),
                        None => panel.filter_selection.borrow().rating,
                    };
                    if option.is_active() != active {
                        option.set_active(active);
                    }
                }
                let mut options: Vec<_> = panel
                    .filter_options
                    .borrow()
                    .iter()
                    .map(|(_, option)| option.clone())
                    .collect();
                options.sort_by_key(|option| {
                    (
                        !option.is_active(),
                        option.label().unwrap_or_default().to_lowercase(),
                    )
                });
                let mut previous: Option<gtk::CheckButton> = None;
                for option in options {
                    filters_list_for_sort.reorder_child_after(&option, previous.as_ref());
                    previous = Some(option);
                }
            }
        });
        for field in explorer_fields {
            panel.add_explorer_column(field);
        }
        let weak = Rc::downgrade(&panel);
        panel.button.connect_toggled(move |button| {
            if let Some(panel) = weak.upgrade() {
                // Every new opening starts with the individual filter buttons.
                // Moving between the gallery and the viewer is no opening:
                // the current ALL/individual mode stays.
                if panel.swapping.get() {
                    return;
                }
                if !button.is_active() {
                    panel.all_button.set_active(false);
                }
                panel.sync_view();
                if button.is_active() {
                    panel.sync();
                }
            }
        });
        let weak = Rc::downgrade(&panel);
        panel.all_button.connect_toggled(move |button| {
            if let Some(panel) = weak.upgrade() {
                panel.sync_view();
                if button.is_active() && panel.root.is_visible() {
                    panel.refresh_explorer();
                }
            }
        });
        let weak = Rc::downgrade(&panel);
        clear.connect_clicked(move |_| {
            if let Some(panel) = weak.upgrade() {
                panel.state.replace(Filters::default());
                (panel.rating)(RatingFilter::All);
                panel.apply();
            }
        });
        let weak = Rc::downgrade(&panel);
        panel.pin_button.connect_toggled(move |pin| {
            if let Some(panel) = weak.upgrade() {
                panel.save_pin();
                // Only the pin keeps the panel in the viewer; unpinned there,
                // it does not come back in the gallery either.
                if panel.lightbox_open.get() && !pin.is_active() {
                    panel.gallery_toggled.set(false);
                    panel.button.set_active(false);
                }
            }
        });
        let weak = Rc::downgrade(&panel);
        panel.index_button.connect_clicked(move |_| {
            if let Some(panel) = weak.upgrade() {
                panel.start_index();
            }
        });
        let weak = Rc::downgrade(&panel);
        panel.cancel_button.connect_clicked(move |_| {
            if let Some(panel) = weak.upgrade() {
                panel.cancel_index();
                panel.status.set_text("Stopping after the current file…");
            }
        });
        let weak = Rc::downgrade(&panel);
        // The browse scope apart from the saved filters (this panel writes
        // those itself); `None` before the first poll.
        let mut previous: Option<BrowseScope> = None;
        glib::timeout_add_local(Duration::from_millis(300), move || {
            let Some(panel) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let path = db::connection_path(&panel.connection.borrow()).ok();
            let scope = (panel.scope)().with_filters(Filters::default());
            if path != *panel.database.borrow() {
                panel.cancel_index();
                panel.database.replace(path);
                panel
                    .state
                    .replace(Filters::load(&panel.connection.borrow()));
                panel
                    .filter_selection
                    .replace(load_visible_filters(&panel.connection.borrow()));
                panel.sync_filter_visibility();
                let fields = load_explorer_fields(&panel.connection.borrow());
                while let Some(column) = panel.explorer_columns.first_child() {
                    panel.explorer_columns.remove(&column);
                }
                panel.explorer.borrow_mut().clear();
                for field in fields {
                    panel.add_explorer_column(field);
                }
                panel.revision.set(panel.revision.get() + 1);
                panel.sync();
            }
            let videos = crate::clip::enabled(&panel.connection.borrow());
            if panel.filter_selection.borrow_mut().offer_kind(videos) {
                panel.sync_filter_visibility();
                panel.save_visible_filters();
            }
            if previous.as_ref() != Some(&scope) {
                // The original toolbar's rating control and this panel share state.
                // Refresh Bookshelf counts as well as the photo grid for either entry point.
                if scope.destination == Destination::Albums
                    && previous
                        .as_ref()
                        .is_some_and(|previous| previous.rating != scope.rating)
                {
                    (panel.changed)();
                }
                previous = Some(scope);
                panel.revision.set(panel.revision.get() + 1);
                panel.sync();
            }
            glib::ControlFlow::Continue
        });
        panel.sync();
        panel
    }
    pub fn set_operation_progress(self: &Rc<Self>, progress: Rc<super::OperationProgressUi>) {
        self.operation_progress.replace(Some(progress));
    }
    pub fn cancel_index(&self) {
        if let Some(cancel) = self.cancel.borrow().as_ref() {
            cancel.store(true, AtomicOrdering::Relaxed);
        }
    }
    /// Select Clear in the shared rating filter picker.
    pub fn clear_rating_filter(&self) {
        (self.rating)(RatingFilter::All);
    }
    /// The viewer opened or closed. A pinned panel is one panel for both: it
    /// stays as it is. Without the pin the viewer opens without it, so the
    /// photo has the whole space, and the gallery gets its own back.
    pub fn set_lightbox_open(&self, open: bool) {
        if self.lightbox_open.replace(open) == open {
            return;
        }
        let (shown, pinned) = (self.button.is_active(), self.pin_button.is_active());
        let next = if open {
            self.gallery_toggled.set(shown);
            pinned && shown
        } else if pinned {
            shown
        } else {
            self.gallery_toggled.get()
        };
        self.swapping.set(true);
        self.button.set_active(next);
        self.swapping.set(false);
        self.sync_view();
    }
    pub fn set_compare_open(&self, open: bool) {
        self.compare_open.set(open);
        self.sync_view();
    }
    /// The height the open panel takes above the viewer. It stays while the
    /// viewer fades out over the gallery's own layout.
    pub fn height_over_viewer(&self) -> i32 {
        if self.lightbox_open.get() {
            let shown = self.root.is_visible();
            self.viewer_top.set(if shown { self.root.height() } else { 0 });
        }
        self.viewer_top.get()
    }
    /// The library was switched: the pin is the user's, not the library's,
    /// so the opened library starts with it too (issue #314).
    pub fn library_opened(&self) {
        self.save_pin();
    }
    fn save_pin(&self) {
        let pinned = if self.pin_button.is_active() { "1" } else { "0" };
        if let Err(error) =
            db::set_setting(&self.connection.borrow(), "metadata_filter_pinned", pinned)
        {
            eprintln!("Could not save the filter panel's pin: {error}");
        }
    }
    /// Immersive Mode suspends the panel; leaving it shows the panel again
    /// only if its toggle is still on for the current view.
    pub fn set_immersive(&self, immersive: bool) {
        self.immersive.set(immersive);
        self.sync_view();
    }
    pub fn set_navigation_view(&self, page: &str, filter: sidebar::SidebarFilter) {
        if self
            .navigation_view
            .borrow()
            .as_ref()
            .is_some_and(|(previous_page, previous_filter)| {
                previous_page == page && *previous_filter == filter
            })
        {
            return;
        }
        self.navigation_view
            .replace(Some((page.to_owned(), filter)));
        // Close on entry, rather than forbidding the panel in these views:
        // the user can still explicitly open it after navigating.
        if presentation::closes_on_entry(page, filter, self.pin_button.is_active()) {
            if self.lightbox_open.get() {
                // The gallery behind the viewer moved; the viewer stays.
                self.gallery_toggled.set(false);
            } else {
                self.button.set_active(false);
            }
        }
        self.sync_view();
    }
    /// The only writer of the panel's visibility (candidate 24); the
    /// decision is `window::metadata_panel_presentation`.
    fn sync_view(&self) {
        let navigation_view = self.navigation_view.borrow();
        let page = navigation_view
            .as_ref()
            .map_or("", |(page, _)| page.as_str());
        self.button.set_visible(presentation::toggle_shown(page));
        let show_panel = presentation::panel_shown(&presentation::PanelInputs {
            page,
            toggled: self.button.is_active(),
            pinned: self.pin_button.is_active(),
            compare_open: self.compare_open.get(),
            immersive: self.immersive.get(),
        });
        drop(navigation_view);
        self.root.set_visible(show_panel);
        let show_all = self.all_button.is_active();
        self.individual_controls.set_visible(!show_all);
        self.chips_scroll
            .set_visible(show_all && self.chips.first_child().is_some());
        self.explorer_revealer.set_child_visible(show_all);
        self.explorer_revealer.set_reveal_child(show_all);
        self.all_button.set_tooltip_text(Some(if show_all {
            "Show individual filters"
        } else {
            "Show all metadata columns"
        }));
    }
    fn sync_filter_visibility(&self) {
        let selection = self.filter_selection.borrow().clone();
        let buttons = self.filter_buttons.borrow();
        let mut previous: Option<&gtk::MenuButton> = None;
        for field in &selection.fields {
            if let Some((_, button)) = buttons.iter().find(|(candidate, _)| candidate == field) {
                self.filter_controls.reorder_child_after(button, previous);
                previous = Some(button);
            }
        }
        for (field, button) in buttons.iter() {
            button.set_visible(if *field == Field::Rating {
                selection.rating
            } else {
                selection.fields.contains(field)
            });
        }
        for (field, option) in self.filter_options.borrow().iter() {
            let active = match field {
                Some(field) => selection.fields.contains(field),
                None => selection.rating,
            };
            if option.is_active() != active {
                option.set_active(active);
            }
        }
    }
    fn save_visible_filters(&self) {
        if let Ok(value) = serde_json::to_string(&*self.filter_selection.borrow()) {
            let _ = db::set_setting(&self.connection.borrow(), VISIBLE_FILTERS_SETTING, &value);
        }
    }
    fn save_explorer_columns(&self) {
        let fields = self
            .explorer
            .borrow()
            .iter()
            .map(|column| column.field.get())
            .collect::<Vec<_>>();
        if let Ok(value) = serde_json::to_string(&fields) {
            let _ = db::set_setting(&self.connection.borrow(), EXPLORER_COLUMNS_SETTING, &value);
        }
        for column in self.explorer.borrow().iter() {
            column.add.set_sensitive(fields.len() < 8);
            column.remove.set_sensitive(fields.len() > 1);
        }
        self.save_explorer_widths();
    }
    fn save_explorer_widths(&self) {
        let widths = self
            .explorer
            .borrow()
            .iter()
            .map(|column| column.width.get())
            .collect::<Vec<_>>();
        if let Ok(value) = serde_json::to_string(&widths) {
            let _ = db::set_setting(&self.connection.borrow(), EXPLORER_WIDTHS_SETTING, &value);
        }
    }
    fn add_explorer_column(self: &Rc<Self>, field: Field) {
        if self.explorer.borrow().len() >= 8 {
            return;
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.add_css_class("metadata-explorer-column");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.add_css_class("metadata-column-header");
        let width_index = self.explorer.borrow().len();
        let saved_widths = db::setting(&self.connection.borrow(), EXPLORER_WIDTHS_SETTING)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Vec<i32>>(&raw).ok())
            .unwrap_or_default();
        let initial_width = saved_widths
            .get(width_index)
            .copied()
            .unwrap_or(200)
            .clamp(165, 420);
        let width = Rc::new(Cell::new(initial_width));
        let names = Field::ALL
            .iter()
            .map(|item| item.label())
            .collect::<Vec<_>>();
        let choose = gtk::DropDown::from_strings(&names);
        let selected_field = Rc::new(Cell::new(field));
        let choices = Rc::new(RefCell::new(Field::ALL.to_vec()));
        let updating_choices = Rc::new(Cell::new(false));
        choose.add_css_class("metadata-column-choice");
        choose.set_hexpand(true);
        choose.set_selected(
            Field::ALL
                .iter()
                .position(|item| *item == field)
                .unwrap_or(0) as u32,
        );
        header.append(&choose);
        // Keep column management available without a row of floating + / - icons.
        let actions = gtk::MenuButton::new();
        actions.set_icon_name("view-more-symbolic");
        actions.add_css_class("metadata-column-menu");
        actions.set_tooltip_text(Some("Column options"));
        actions.update_property(&[gtk::accessible::Property::Label("Column options")]);
        let actions_popover = gtk::Popover::new();
        let actions_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        actions_box.add_css_class("metadata-column-actions-popover");
        actions_box.set_margin_start(8);
        actions_box.set_margin_end(8);
        actions_box.set_margin_top(8);
        actions_box.set_margin_bottom(8);
        let add = gtk::Button::with_label("Add column");
        add.add_css_class("metadata-column-action");
        let remove = gtk::Button::with_label("Remove column");
        remove.add_css_class("metadata-column-action");
        actions_box.append(&add);
        actions_box.append(&remove);
        actions_popover.set_child(Some(&actions_box));
        actions.set_popover(Some(&actions_popover));
        header.append(&actions);
        // The thin grab area preserves adjustable widths without a chevron.
        let resize = gtk::Box::new(gtk::Orientation::Vertical, 0);
        resize.add_css_class("metadata-column-resize");
        resize.set_width_request(8);
        resize.set_tooltip_text(Some("Drag to resize column"));
        resize.set_cursor_from_name(Some("col-resize"));
        header.append(&resize);
        root.append(&header);
        root.set_hexpand(true);
        root.set_size_request(initial_width, -1);
        let search = gtk::SearchEntry::new();
        search.add_css_class("metadata-column-search");
        search.set_placeholder_text(Some(&format!("Search {}…", field.label().to_lowercase())));
        root.append(&search);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_min_content_height(120);
        scroll.set_max_content_height(145);
        scroll.set_propagate_natural_height(true);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_child(Some(&list));
        root.append(&scroll);
        self.explorer_columns.append(&root);
        self.explorer.borrow_mut().push(ExplorerColumn {
            root: root.clone(),
            choose: choose.clone(),
            search: search.clone(),
            list: list.clone(),
            width: width.clone(),
            add: add.clone(),
            remove: remove.clone(),
            field: selected_field.clone(),
            choices: choices.clone(),
            updating_choices: updating_choices.clone(),
        });
        self.sync_explorer_dropdowns();

        let weak = Rc::downgrade(self);
        let content = list.clone();
        let search_for_choice = search.clone();
        let options_for_choice = choices.clone();
        let updating_for_choice = updating_choices.clone();
        choose.connect_selected_notify(move |choice| {
            if updating_for_choice.get() {
                return;
            }
            if let Some(panel) = weak.upgrade() {
                let Some(field) = options_for_choice
                    .borrow()
                    .get(choice.selected() as usize)
                    .copied()
                else {
                    return;
                };
                selected_field.set(field);
                let weak = Rc::downgrade(&panel);
                let search = search_for_choice.clone();
                let content = content.clone();
                let selected_field = selected_field.clone();
                glib::idle_add_local_once(move || {
                    let Some(panel) = weak.upgrade() else {
                        return;
                    };
                    if selected_field.get() != field {
                        return;
                    }
                    panel.sync_explorer_dropdowns();
                    panel.populate_column_choices(field, &search, &content);
                    search.set_text("");
                    search.set_placeholder_text(Some(&format!(
                        "Search {}…",
                        field.label().to_lowercase()
                    )));
                    panel.save_explorer_columns();
                });
            }
        });
        let content = list.clone();
        search.connect_search_changed(move |entry| {
            Self::filter_column_values(&content, &entry.text());
        });
        let weak = Rc::downgrade(self);
        let popover_for_add = actions_popover.clone();
        add.connect_clicked(move |_| {
            popover_for_add.popdown();
            if let Some(panel) = weak.upgrade() {
                let current = panel
                    .explorer
                    .borrow()
                    .iter()
                    .map(|column| column.field.get())
                    .collect::<Vec<_>>();
                let next = Field::ALL
                    .iter()
                    .copied()
                    .find(|field| !current.contains(field))
                    .unwrap_or(Field::Camera);
                panel.add_explorer_column(next);
            }
        });
        let drag = gtk::GestureDrag::new();
        resize.add_controller(drag.clone());
        let drag_start_width = Rc::new(Cell::new(initial_width));
        let start_width = drag_start_width.clone();
        let stored_width = width.clone();
        let root_for_drag = root.clone();
        drag.connect_drag_begin(move |_, _, _| {
            start_width.set(stored_width.get());
        });
        let weak = Rc::downgrade(self);
        let start_width = drag_start_width;
        let stored_width = width;
        drag.connect_drag_update(move |_, delta_x, _| {
            let new_width = (start_width.get() + delta_x as i32).clamp(165, 420);
            stored_width.set(new_width);
            root_for_drag.set_size_request(new_width, -1);
            if let Some(panel) = weak.upgrade() {
                panel.save_explorer_widths();
            }
        });
        let weak = Rc::downgrade(self);
        let popover_for_remove = actions_popover;
        remove.connect_clicked(move |_| {
            popover_for_remove.popdown();
            if let Some(panel) = weak.upgrade() {
                panel.explorer_columns.remove(&root);
                panel
                    .explorer
                    .borrow_mut()
                    .retain(|column| column.root != root);
                panel.sync_explorer_dropdowns();
                panel.save_explorer_columns();
            }
        });
        self.save_explorer_columns();
        if self.explorer_revealer.reveals_child() {
            self.populate_column_choices(field, &search, &list);
        }
    }
    fn sync_explorer_dropdowns(&self) {
        let selected = self
            .explorer
            .borrow()
            .iter()
            .map(|column| column.field.get())
            .collect::<Vec<_>>();
        for (index, column) in self.explorer.borrow().iter().enumerate() {
            let choices = explorer_field_choices(&selected, index);
            let names = choices
                .iter()
                .map(|field| field.label())
                .collect::<Vec<_>>();
            let model = gtk::StringList::new(&names);
            column.updating_choices.set(true);
            column.choose.set_model(Some(&model));
            column.choose.set_selected(
                choices
                    .iter()
                    .position(|field| *field == selected[index])
                    .unwrap_or(0) as u32,
            );
            column.choices.replace(choices);
            column.updating_choices.set(false);
        }
    }
    fn filter_column_values(list: &gtk::Box, query: &str) {
        let query = query.trim().to_lowercase();
        let mut child = list.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if let Some(check) = widget.downcast_ref::<gtk::CheckButton>() {
                let label = check.label().unwrap_or_default().to_lowercase();
                check.set_visible(query.is_empty() || label.contains(&query));
            } else if let Some(button) = widget.downcast_ref::<gtk::Button>() {
                let label = button.label().unwrap_or_default().to_lowercase();
                button.set_visible(
                    query.is_empty() || label.starts_with("show more") || label.contains(&query),
                );
            }
        }
    }
    fn refresh_explorer(self: &Rc<Self>) {
        for column in self.explorer.borrow().iter() {
            self.populate_column_choices_preserving(
                column.field.get(),
                &column.search,
                &column.list,
            );
        }
    }
    fn apply(self: &Rc<Self>) {
        match self.state.borrow().save(&self.connection.borrow()) {
            Ok(()) => {}
            Err(error) => {
                self.status
                    .set_text(&format!("Could not apply filters: {error}"));
                return;
            }
        }
        self.revision.set(self.revision.get() + 1);
        self.sync();
        (self.changed)();
    }
    fn sync(self: &Rc<Self>) {
        while let Some(child) = self.chips.first_child() {
            self.chips.remove(&child);
        }
        let state = self.state.borrow().clone();
        let rating = (self.scope)().toolbar_rating();
        let active = state.categories.len() + usize::from(rating != RatingFilter::All);
        self.save_smart_album.set_sensitive(active > 0);
        for (field, button) in self.filter_buttons.borrow().iter() {
            let selected = if *field == Field::Rating {
                rating != RatingFilter::All && rating.files_choice().is_none()
            } else if *field == Field::Files {
                rating.files_choice().is_some()
            } else {
                state.categories.contains_key(field)
            };
            if selected {
                button.add_css_class("quick-filter-active");
            } else {
                button.remove_css_class("quick-filter-active");
            }
        }

        self.indicator.set_text(if active == 0 { "" } else { "●" });
        self.indicator.set_visible(active != 0);
        if active == 0 {
            self.button.remove_css_class("metadata-filter-active");
        } else {
            self.button.add_css_class("metadata-filter-active");
        }
        if active == 0 {
            self.active_count.set_text("");
        } else {
            self.active_count
                .set_text(&format!("{active} filters active"));
        }
        self.button
            .set_tooltip_text(Some(&format!("Active filter categories: {active}")));
        for (field, selection) in state.categories {
            for value in selection.values {
                let chip = gtk::Button::with_label(&format!(
                    "{}: {} ×",
                    field.label(),
                    field.display(&value)
                ));
                chip.add_css_class("metadata-active-chip");
                chip.set_tooltip_text(Some(&format!(
                    "Remove {}: {}",
                    field.label(),
                    field.display(&value)
                )));
                if let Some(label) = chip.child().and_then(|w| w.downcast::<gtk::Label>().ok()) {
                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    label.set_max_width_chars(28);
                }
                let weak = Rc::downgrade(self);
                chip.connect_clicked(move |_| {
                    if let Some(panel) = weak.upgrade() {
                        panel.state.borrow_mut().toggle(field, value.clone(), false);
                        panel.apply();
                    }
                });
                self.chips.append(&chip);
            }
            if selection.min.is_some() || selection.max.is_some() {
                let chip = gtk::Button::with_label(&format!(
                    "{}: {} – {} ×",
                    field.label(),
                    selection.min.as_deref().unwrap_or("Any"),
                    selection.max.as_deref().unwrap_or("Any")
                ));
                chip.add_css_class("metadata-active-chip");
                let weak = Rc::downgrade(self);
                chip.connect_clicked(move |_| {
                    if let Some(panel) = weak.upgrade() {
                        let _ = panel.state.borrow_mut().range(field, "", "");
                        panel.apply();
                    }
                });
                self.chips.append(&chip);
            }
        }
        if rating != RatingFilter::All {
            let category = if rating.files_choice().is_some() {
                "Files"
            } else {
                "Rating"
            };
            let chip = gtk::Button::with_label(&format!("{category}: {} ×", rating.key()));
            chip.add_css_class("metadata-active-chip");
            let weak = Rc::downgrade(self);
            chip.connect_clicked(move |_| {
                if let Some(panel) = weak.upgrade() {
                    (panel.rating)(RatingFilter::All);
                    panel.sync();
                }
            });
            self.chips.append(&chip);
        }
        self.chips_scroll
            .set_visible(self.all_button.is_active() && active > 0);
        self.refresh_count();
        if self.explorer_revealer.reveals_child() {
            self.refresh_explorer();
        }
    }
    fn refresh_count(self: &Rc<Self>) {
        self.count_request
            .set(self.count_request.get().wrapping_add(1));
        let request = self.count_request.get();
        let Some(path) = db::connection_path(&self.connection.borrow()).ok() else {
            self.photo_count.set_text("— photos");
            return;
        };
        let scope = (self.scope)();
        // The panel's own filters, under what the grid browses.
        let scope_for_query = scope.with_filters(self.state.borrow().clone());
        let expected_path = path.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = db::open_existing(&path)
                .and_then(|connection| db::filters::count_matching(&connection, &scope_for_query));
            let _ = sender.send(result);
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(25), move || {
            let Some(panel) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            match receiver.try_recv() {
                Ok(Ok(count)) => {
                    if request == panel.count_request.get()
                        && (panel.scope)() == scope
                        && db::connection_path(&panel.connection.borrow())
                            .ok()
                            .as_ref()
                            == Some(&expected_path)
                    {
                        panel.photo_count.set_text(&format!("{count} photos"));
                    }
                    glib::ControlFlow::Break
                }
                Ok(Err(_)) => {
                    if request == panel.count_request.get() {
                        panel.photo_count.set_text("— photos");
                    }
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(_) => glib::ControlFlow::Break,
            }
        });
    }
    fn populate_editor(self: &Rc<Self>, field: Field, content: &gtk::Box) {
        while let Some(child) = content.first_child() {
            content.remove(&child);
        }
        if field.ranged() {
            let range = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            let min = gtk::Entry::new();
            let max = gtk::Entry::new();
            min.set_width_chars(10);
            max.set_width_chars(10);
            min.set_placeholder_text(Some("Minimum"));
            max.set_placeholder_text(Some("Maximum"));
            let tooltip = if field == Field::CaptureDate {
                "YYYY-MM-DD (inclusive)"
            } else if field == Field::CaptureTime {
                "HH:MM (inclusive). Overnight ranges allowed."
            } else if field == Field::Shutter {
                "Seconds (0.001 = 1/1000 s)"
            } else {
                "Inclusive numeric range"
            };
            min.set_tooltip_text(Some(tooltip));
            max.set_tooltip_text(Some(tooltip));
            if let Some(s) = self.state.borrow().categories.get(&field) {
                min.set_text(s.min.as_deref().unwrap_or(""));
                max.set_text(s.max.as_deref().unwrap_or(""));
            }
            let apply = gtk::Button::with_label("Apply range");
            range.append(&min);
            range.append(&max);
            range.append(&apply);
            content.append(&range);
            let error = gtk::Label::new(None);
            error.set_wrap(true);
            content.append(&error);
            let weak = Rc::downgrade(self);
            apply.connect_clicked(move |_| {
                if let Some(panel) = weak.upgrade() {
                    let result = panel
                        .state
                        .borrow_mut()
                        .range(field, &min.text(), &max.text());
                    match result {
                        Ok(()) => {
                            error.set_text("");
                            panel.apply();
                        }
                        Err(e) => error.set_text(&e.to_string()),
                    }
                }
            });
        }
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_min_content_width(250);
        scroll.set_min_content_height(120);
        scroll.set_max_content_height(260);
        scroll.set_propagate_natural_height(true);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_child(Some(&list));
        content.append(&scroll);
        self.populate_choices(field, &list);
    }
    fn populate_choices(self: &Rc<Self>, field: Field, list: &gtk::Box) {
        self.populate_choices_with_search(field, list, None);
    }
    fn populate_column_choices(
        self: &Rc<Self>,
        field: Field,
        search: &gtk::SearchEntry,
        list: &gtk::Box,
    ) {
        self.populate_choices_with_search(field, list, Some(search.clone()));
    }
    fn populate_column_choices_preserving(
        self: &Rc<Self>,
        field: Field,
        search: &gtk::SearchEntry,
        list: &gtk::Box,
    ) {
        self.populate_choices_with_search_mode(field, list, Some(search.clone()), true);
    }
    fn populate_choices_with_search(
        self: &Rc<Self>,
        field: Field,
        list: &gtk::Box,
        search: Option<gtk::SearchEntry>,
    ) {
        self.populate_choices_with_search_mode(field, list, search, false);
    }
    fn populate_choices_with_search_mode(
        self: &Rc<Self>,
        field: Field,
        list: &gtk::Box,
        search: Option<gtk::SearchEntry>,
        preserve_existing: bool,
    ) {
        if field == Field::Files {
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let current = (self.scope)().toolbar_rating().files_choice();
            for choice in db::FilesChoice::ALL {
                let check = gtk::CheckButton::with_label(choice.row().name);
                check.set_active(current == Some(choice));
                let weak = Rc::downgrade(self);
                check.connect_toggled(move |check| {
                    // One Files choice at a time: ticking one unticks the
                    // others; unticking the ticked one clears the choice.
                    let mut sibling = check.parent().and_then(|list| list.first_child());
                    let mut other_active = false;
                    while let Some(widget) = sibling {
                        sibling = widget.next_sibling();
                        let Ok(other) = widget.downcast::<gtk::CheckButton>() else {
                            continue;
                        };
                        if &other == check {
                            continue;
                        }
                        if check.is_active() {
                            other.set_active(false);
                        } else {
                            other_active |= other.is_active();
                        }
                    }
                    // Unticked because another was ticked: that one applies.
                    if other_active {
                        return;
                    }
                    if let Some(panel) = weak.upgrade() {
                        let value = if check.is_active() {
                            RatingFilter::Files(choice)
                        } else {
                            RatingFilter::All
                        };
                        let weak = Rc::downgrade(&panel);
                        glib::idle_add_local_once(move || {
                            if let Some(panel) = weak.upgrade() {
                                (panel.rating)(value);
                                panel.sync();
                            }
                        });
                    }
                });
                list.append(&check);
            }
            if let Some(search) = search.as_ref() {
                Self::filter_column_values(list, &search.text());
            }
            return;
        }
        let preserve_existing = preserve_existing && list.first_child().is_some();
        if !preserve_existing {
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            list.append(&gtk::Label::new(Some("Loading…")));
        }
        let Some(path) = db::connection_path(&self.connection.borrow()).ok() else {
            return;
        };
        let scope = (self.scope)();
        let query_scope = scope.with_filters(self.state.borrow().clone());
        let revision = self.revision.get();
        self.request.set(self.request.get().wrapping_add(1));
        let request = format!("metadata-request-{}", self.request.get());
        list.set_widget_name(&request);
        let expected_scope = scope.clone();
        let expected_path = path.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let start = Instant::now();
            let result =
                db::open_existing(&path).and_then(|c| db::filters::facets(&c, &query_scope, field));
            if std::env::var_os("PIC_METADATA_TRACE").is_some() {
                eprintln!(
                    "PIC_METADATA stage=facets field={field:?} elapsed_ms={}",
                    start.elapsed().as_millis()
                );
            }
            let _ = sender.send(result);
        });
        let weak = Rc::downgrade(self);
        let list = list.downgrade();
        glib::timeout_add_local(Duration::from_millis(25), move || {
            let (Some(panel), Some(list)) = (weak.upgrade(), list.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            match receiver.try_recv() {
                Ok(result) => {
                    if list.widget_name().as_str() != request {
                        return glib::ControlFlow::Break;
                    }
                    if revision != panel.revision.get()
                        || (panel.scope)() != expected_scope
                        || db::connection_path(&panel.connection.borrow())
                            .ok()
                            .as_ref()
                            != Some(&expected_path)
                    {
                        panel.populate_choices_with_search_mode(
                            field,
                            &list,
                            search.clone(),
                            preserve_existing,
                        );
                        return glib::ControlFlow::Break;
                    }
                    if preserve_existing && list.opacity() >= 0.995 {
                        list.set_opacity(0.0);
                    }
                    while let Some(child) = list.first_child() {
                        list.remove(&child);
                    }
                    match result {
                        Ok(rows) => panel.fill_choices(field, &list, rows, search.as_ref()),
                        Err(e) => list.append(&gtk::Label::new(Some(&format!(
                            "Could not load metadata: {e}"
                        )))),
                    };
                    if preserve_existing {
                        Self::reveal_refreshed_choices(&list);
                    }
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(_) => glib::ControlFlow::Break,
            }
        });
    }
    fn reveal_refreshed_choices(list: &gtk::Box) {
        if !list.settings().is_gtk_enable_animations() {
            list.set_opacity(1.0);
            return;
        }
        let from = list.opacity();
        if from >= 0.995 {
            list.set_opacity(1.0);
            return;
        }
        let request = list.widget_name();
        let started = Rc::new(Cell::new(None::<Instant>));
        list.add_tick_callback(move |list, _| {
            if list.widget_name() != request {
                return glib::ControlFlow::Break;
            }
            let start = match started.get() {
                Some(start) => start,
                None => {
                    let start = Instant::now();
                    started.set(Some(start));
                    start
                }
            };
            let progress = (start.elapsed().as_secs_f64() / 0.17).clamp(0.0, 1.0);
            let eased = progress * progress * (3.0 - 2.0 * progress);
            list.set_opacity(from + (1.0 - from) * eased);
            if progress >= 1.0 {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }
    fn fill_choices(
        self: &Rc<Self>,
        field: Field,
        list: &gtk::Box,
        mut rows: Vec<Facet>,
        search: Option<&gtk::SearchEntry>,
    ) {
        let selected = self.selected_values(field);
        for value in &selected {
            if !rows.iter().any(|r| &r.value == value) {
                rows.push(Facet {
                    value: value.clone(),
                    count: 0,
                });
            }
        }
        if rows.is_empty() {
            list.append(&gtk::Label::new(Some("No values in this collection")));
        }
        self.append_choice_page(field, list, rows, selected, search.cloned());
    }
    fn selected_values(&self, field: Field) -> Vec<String> {
        if field == Field::Rating {
            return (self.scope)()
                .toolbar_rating()
                .rating()
                .map(|stars| vec![stars.to_string()])
                .unwrap_or_default();
        }
        self.state
            .borrow()
            .categories
            .get(&field)
            .map(|selection| selection.values.clone())
            .unwrap_or_default()
    }
    // Reorder existing checkbox widgets immediately, including inside open
    // popovers, so selected items do not wait for a fresh database facet query.
    fn move_selected_choices_first(list: &gtk::Box) {
        let mut selected_widgets: Vec<gtk::Widget> = Vec::new();
        let mut child = list.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if widget
                .downcast_ref::<gtk::CheckButton>()
                .is_some_and(|check| check.is_active())
            {
                selected_widgets.push(widget);
            }
        }
        let mut previous: Option<gtk::Widget> = None;
        for widget in selected_widgets {
            list.reorder_child_after(&widget, previous.as_ref());
            previous = Some(widget);
        }
    }
    fn append_choice_page(
        self: &Rc<Self>,
        field: Field,
        list: &gtk::Box,
        mut rows: Vec<Facet>,
        selected: Vec<String>,
        search: Option<gtk::SearchEntry>,
    ) {
        let query = search
            .as_ref()
            .map(|entry| entry.text().to_string().to_lowercase())
            .unwrap_or_default();
        if !query.is_empty() {
            rows.retain(|row| field.display(&row.value).to_lowercase().contains(&query));
        }
        // Stable ordering keeps the original facet order within each group.
        // Apply before paging so selected values beyond the first 100 are visible.
        rows.sort_by_key(|row| !selected.contains(&row.value));
        let remaining = if rows.len() > 100 {
            rows.split_off(100)
        } else {
            Vec::new()
        };
        for row in rows {
            let check = gtk::CheckButton::with_label(&format!(
                "{} ({})",
                field.display(&row.value),
                row.count
            ));
            check.set_active(selected.contains(&row.value));
            check.set_visible(
                query.is_empty() || field.display(&row.value).to_lowercase().contains(&query),
            );
            // Long lens names must not force the application wider.
            if let Some(label) = check.child().and_then(|w| w.downcast::<gtk::Label>().ok()) {
                label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                label.set_max_width_chars(32);
            }
            check.set_tooltip_text(Some(&field.display(&row.value)));
            let weak = Rc::downgrade(self);
            let list_for_reorder = list.downgrade();
            let search_for_selection = search.clone();
            check.connect_toggled(move |b| {
                if let Some(panel) = weak.upgrade() {
                    // In the ALL explorer, selecting a searched value must
                    // return to the complete facet list. Otherwise the next
                    // refresh recreates only search-matching checkboxes and
                    // makes additional selections appear impossible.
                    if b.is_active() {
                        if let Some(entry) = search_for_selection.as_ref() {
                            if !entry.text().is_empty() {
                                entry.set_text("");
                            }
                        }
                    }
                    if let Some(list) = list_for_reorder.upgrade() {
                        Self::move_selected_choices_first(&list);
                    }
                    if field == Field::Rating {
                        // Facet values are stored stars; "0" reads as Unrated.
                        let value = if b.is_active() {
                            RatingFilter::from_key(&row.value)
                        } else {
                            RatingFilter::All
                        };
                        let weak = Rc::downgrade(&panel);
                        glib::idle_add_local_once(move || {
                            if let Some(panel) = weak.upgrade() {
                                (panel.rating)(value);
                                panel.sync();
                            }
                        });
                    } else {
                        panel
                            .state
                            .borrow_mut()
                            .toggle(field, row.value.clone(), b.is_active());
                        panel.apply();
                    }
                }
            });
            list.append(&check);
        }
        if !remaining.is_empty() {
            let more =
                gtk::Button::with_label(&format!("Show more ({} remaining)", remaining.len()));
            let weak = Rc::downgrade(self);
            let list_weak = list.downgrade();
            let search_weak = search.as_ref().map(gtk::SearchEntry::downgrade);
            let remaining = RefCell::new(Some(remaining));
            more.connect_clicked(move |button| {
                if let (Some(panel), Some(list), Some(rows)) = (
                    weak.upgrade(),
                    list_weak.upgrade(),
                    remaining.borrow_mut().take(),
                ) {
                    list.remove(button);
                    let selected = panel.selected_values(field);
                    let search = search_weak.as_ref().and_then(|entry| entry.upgrade());
                    panel.append_choice_page(field, &list, rows, selected, search);
                }
            });
            list.append(&more);
        }
    }
    fn start_index(self: &Rc<Self>) {
        if self.cancel.borrow().is_some() {
            return;
        }
        let Some(path) = self.database.borrow().clone() else {
            return;
        };
        let (cancel, receiver) = crate::metadata_index::start(path.clone());
        // Stop on this operation's Activity row sets only this index's flag.
        let mut operation = self.operation_progress.borrow().as_ref().map(|progress| {
            let operation = progress.activity().begin(
                super::activity::OperationKind::MetadataIndex,
                "Indexing metadata",
                None,
            );
            let stop = cancel.clone();
            operation.set_stop(
                None,
                Some(Rc::new(move || stop.store(true, AtomicOrdering::Relaxed))),
            );
            operation
        });
        self.cancel.replace(Some(cancel));
        self.index_button.set_sensitive(false);
        self.cancel_button.set_visible(true);
        self.status.set_visible(true);
        self.indexing.set_visible(true);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(150), move || {
            let Some(panel) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let mut latest = None;
            while let Ok(p) = receiver.try_recv() {
                if let Some(operation) = operation.as_ref() {
                    for (path, outcome, reason) in &p.outcomes {
                        operation.file(path.clone(), outcome.clone(), reason.clone());
                    }
                }
                latest = Some(p);
            }
            if let Some(p) = latest {
                if *panel.database.borrow() != Some(path.clone()) {
                    panel.cancel_index();
                    if let Some(operation) = operation.take() {
                        operation.finish("Metadata indexing stopped on library switch");
                    }
                    panel.cancel.take();
                    panel.index_button.set_sensitive(true);
                    panel.cancel_button.set_visible(false);
                    return glib::ControlFlow::Break;
                }
                panel.status.set_text(&format!(
                    "{} {} / {} · {} indexed · {} unavailable or changed",
                    if p.cancelled {
                        "Stopped"
                    } else if p.finished {
                        "Finished"
                    } else {
                        "Indexing"
                    },
                    p.examined,
                    p.total,
                    p.updated,
                    p.skipped
                ));
                if p.finished {
                    if let Some(operation) = operation.take() {
                        let summary = if let Some(error) = &p.error {
                            format!("Metadata indexing failed — {error}")
                        } else {
                            format!(
                                "{} {} / {} · {} indexed · {} unavailable or changed",
                                if p.cancelled { "Stopped" } else { "Finished" },
                                p.examined,
                                p.total,
                                p.updated,
                                p.skipped
                            )
                        };
                        operation.finish(&summary);
                    }
                } else if let Some(operation) = operation.as_ref() {
                    operation.progress(p.examined as u64, Some(p.total as u64), p.skipped as u64);
                }
                if p.finished {
                    panel.cancel.take();
                    panel.index_button.set_sensitive(true);
                    panel.cancel_button.set_visible(false);
                    if let Some(ref error) = p.error {
                        panel.status.set_text(error);
                    }
                    panel.revision.set(panel.revision.get() + 1);
                    panel.sync();
                    (panel.changed)();
                    // Newly indexed metadata can change Smart Album members.
                    let _ = panel
                        .root
                        .activate_action(REFRESH_SMART_ALBUM_COUNTS_ACTION, None);
                    if p.error.is_none() {
                        let status_text = panel.status.text();
                        let weak_panel = Rc::downgrade(&panel);
                        glib::timeout_add_local_once(Duration::from_secs(3), move || {
                            if let Some(panel) = weak_panel.upgrade() {
                                if panel.cancel.borrow().is_none()
                                    && panel.status.text() == status_text
                                {
                                    panel.indexing.set_visible(false);
                                    panel.status.set_visible(false);
                                }
                            }
                        });
                    }
                    return glib::ControlFlow::Break;
                }
            }
            glib::ControlFlow::Continue
        });
    }
}

/// The filter strips are one button tall, so any scrollbar (overlay or not)
/// lands on the buttons' labels and takes their clicks. They scroll without
/// one: touchpad swipes through the scrolled window itself (an `External`
/// policy still scrolls), and a vertical mouse wheel is turned into
/// horizontal movement here, only while the strip overflows.
fn filter_strip_scrolling(scroll: &gtk::ScrolledWindow) {
    scroll.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
    scroll.set_overlay_scrolling(false);
    scroll.set_propagate_natural_width(false);
    wheel_scrolls_sideways(scroll);
}

/// Turn a vertical mouse wheel over `scroll` into sideways movement while it
/// overflows.
fn wheel_scrolls_sideways(scroll: &gtk::ScrolledWindow) {
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = scroll.downgrade();
    wheel.connect_scroll(move |controller, dx, dy| {
        let Some(scroll) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let adjustment = scroll.hadjustment();
        let end = adjustment.upper() - adjustment.page_size();
        // Mostly horizontal input (a sideways swipe) is the scrolled
        // window's own; a strip that fits leaves the wheel to its parents.
        if dy == 0.0 || dx.abs() >= dy.abs() || end <= adjustment.lower() {
            return glib::Propagation::Proceed;
        }
        let step = if controller.unit() == gtk::gdk::ScrollUnit::Wheel {
            // GTK's own wheel step for a scrolled window.
            dy * adjustment.page_size().powf(2.0 / 3.0)
        } else {
            dy
        };
        adjustment.set_value((adjustment.value() + step).clamp(adjustment.lower(), end));
        glib::Propagation::Stop
    });
    scroll.add_controller(wheel);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn settle() {
        let start = Instant::now();
        let context = glib::MainContext::default();
        while start.elapsed() < Duration::from_millis(350) {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn save_snapshot(window: &gtk::Window, path: &std::path::Path) {
        let snapshot = gtk::Snapshot::new();
        gtk::WidgetPaintable::new(Some(window)).snapshot(
            &snapshot,
            f64::from(window.width()),
            f64::from(window.height()),
        );
        window
            .renderer()
            .unwrap()
            .render_texture(snapshot.to_node().unwrap(), None)
            .save_to_png(path)
            .unwrap();
    }
    fn descendants(widget: &gtk::Widget) -> Vec<gtk::Widget> {
        let mut result = vec![widget.clone()];
        let mut child = widget.first_child();
        while let Some(w) = child {
            result.extend(descendants(&w));
            child = w.next_sibling();
        }
        result
    }
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn metadata_panel_navigation_auto_closes_and_allows_manual_reopen() {
        adw::init().unwrap();
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(db::SCHEMA).unwrap();
        let panel = MetadataPanel::new(
            Rc::new(RefCell::new(c)),
            Rc::new(BrowseScope::default),
            Rc::new(|| {}),
            Rc::new(|_| {}),
        );
        for (page, filter) in [
            ("library", sidebar::SidebarFilter::Library),
            ("albums", sidebar::SidebarFilter::Albums),
            ("photos", sidebar::SidebarFilter::Album(1)),
            ("photos", sidebar::SidebarFilter::History),
            ("photos", sidebar::SidebarFilter::RecentlyAdded),
            ("photos", sidebar::SidebarFilter::Favorites),
        ] {
            panel.button.set_active(true);
            panel.set_navigation_view(page, filter);
            assert!(
                !panel.button.is_active(),
                "must close on entering {filter:?}"
            );
            assert!(!panel.root.is_visible());
            panel.button.set_active(true);
            panel.set_navigation_view(page, filter);
            assert!(
                panel.root.is_visible(),
                "manual opening must persist in {filter:?}"
            );
            panel.set_lightbox_open(true);
            assert!(!panel.root.is_visible());
            panel.set_lightbox_open(false);
            assert!(panel.root.is_visible());
        }
        for filter in [
            sidebar::SidebarFilter::All,
            sidebar::SidebarFilter::Folder(1),
            sidebar::SidebarFilter::Folder(2),
        ] {
            panel.set_navigation_view("photos", filter);
            assert!(
                panel.root.is_visible(),
                "keep open for photos and local/network folders"
            );
        }
        panel.button.set_active(false);
    }
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn save_as_smart_album_copies_the_active_filters() {
        adw::init().unwrap();
        crate::register_bundled_icons();
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(db::SCHEMA).unwrap();
        c.execute_batch(
            "INSERT INTO photos(id,path,favorite,rating) VALUES (1,'/a.jpg',1,4),(2,'/b.jpg',0,4),(3,'/c.jpg',1,0);",
        )
        .unwrap();
        let c = Rc::new(RefCell::new(c));
        let rating = Rc::new(RefCell::new(String::new()));
        let scope_rating = rating.clone();
        let panel = MetadataPanel::new(
            c.clone(),
            Rc::new(move || BrowseScope {
                rating: db::RatingFilter::from_key(&scope_rating.borrow()),
                ..BrowseScope::default()
            }),
            Rc::new(|| {}),
            Rc::new(|_| {}),
        );
        let window = gtk::Window::builder()
            .default_width(1200)
            .default_height(600)
            .build();
        let activations = Rc::new(Cell::new(0));
        let group = gio::SimpleActionGroup::new();
        let action = gio::SimpleAction::new(
            SAVE_FILTERS_AS_SMART_ALBUM_ACTION.trim_start_matches("win."),
            None,
        );
        let counted = activations.clone();
        action.connect_activate(move |_, _| counted.set(counted.get() + 1));
        group.add_action(&action);
        window.insert_action_group("win", Some(&group));
        window.set_child(Some(&panel.root));
        window.present();
        settle();
        // Nothing to save until a filter is active.
        assert!(!panel.save_smart_album.is_sensitive());
        panel
            .state
            .borrow_mut()
            .toggle(Field::Favorite, "1".into(), true);
        rating.replace("4".into());
        db::set_setting(&c.borrow(), "photo-rating-filter", "4").unwrap();
        panel.apply();
        settle();
        assert!(panel.save_smart_album.is_sensitive());
        panel.save_smart_album.emit_clicked();
        assert_eq!(activations.get(), 1);

        // What the action saves: the browsing filters including the rating.
        let browsing = BrowseScope::load(&c.borrow(), Destination::AllPhotos, "");
        let (rules, unsaved) = db::filters::AlbumRules::capture(&browsing);
        assert_eq!(unsaved, db::filters::Unsaved::default());
        let album = db::create_smart_album(&c.borrow(), "Loved", &rules).unwrap();
        assert_eq!(db::albums(&c.borrow()).unwrap()[0].id, album.id);
        // Later browsing changes leave the saved album alone.
        panel
            .state
            .borrow_mut()
            .toggle(Field::Favorite, "1".into(), false);
        panel.apply();
        db::set_setting(&c.borrow(), "photo-rating-filter", "").unwrap();
        assert_eq!(db::album_rules(&c.borrow(), album.id).unwrap(), Some(rules));
        assert_eq!(db::albums(&c.borrow()).unwrap()[0].photo_count, 1);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn metadata_panel_theme_layout_and_close_reopen() {
        adw::init().unwrap();
        crate::register_bundled_icons();
        gtk::IconTheme::for_display(&gtk::gdk::Display::default().unwrap())
            .add_resource_path("/picrs/icons");
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(db::SCHEMA).unwrap();
        let c = Rc::new(RefCell::new(c));
        let changes = Rc::new(Cell::new(0));
        let calls = changes.clone();
        let panel = MetadataPanel::new(
            c.clone(),
            Rc::new(BrowseScope::default),
            Rc::new(move || calls.set(calls.get() + 1)),
            Rc::new(|_| {}),
        );
        assert_eq!(panel.explorer.borrow().len(), 3);
        let window = gtk::Window::builder()
            .default_width(900)
            .default_height(550)
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let header = gtk::HeaderBar::new();
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let sort = gtk::MenuButton::new();
        sort.set_label("Sort");
        tools.append(&sort);
        header.pack_end(&tools);
        body.append(&header);
        body.append(&panel.root);
        let photos = gtk::Label::new(Some("Photo browsing area"));
        photos.set_vexpand(true);
        body.append(&photos);
        window.set_child(Some(&body));
        window.present();
        settle();
        assert!(panel.button.parent().is_some());
        panel.button.set_active(true);
        settle();
        assert!(panel.explorer_revealer.reveals_child());
        panel
            .state
            .borrow_mut()
            .toggle(Field::Camera, "nikon z 5".into(), true);
        panel.apply();
        assert_eq!(changes.get(), 1);
        panel.button.set_active(false);
        settle();
        assert!(!panel.explorer_revealer.reveals_child());
        assert!(!Filters::load(&c.borrow()).is_empty());
        panel.button.set_active(true);
        settle();
        assert!(!panel.state.borrow().is_empty());
        assert_eq!(panel.indicator.text(), "●");
        let clear = descendants(panel.root.upcast_ref())
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Button>().ok())
            .find(|b| b.has_css_class("metadata-filter-clear"))
            .unwrap();
        clear.emit_clicked();
        assert!(Filters::load(&c.borrow()).is_empty());
        let display = gtk::gdk::Display::default().unwrap();
        crate::css::install_foundation(&display);
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::Default);
        for width in [900, 420] {
            window.set_default_size(width, 550);
            settle();
            assert!(
                window.width() <= width + 20,
                "Standard GTK4 forces width {} at {width}",
                window.width()
            );
            assert!(
                panel.root.height() < 400,
                "Filter panel consumes photo viewport"
            );
            if let Some(path) =
                std::env::var_os("PIC_METADATA_SCREENSHOTS").map(std::path::PathBuf::from)
            {
                std::fs::create_dir_all(&path).unwrap();
                save_snapshot(&window, &path.join(format!("standard-gtk4-{width}.png")));
            }
        }
        window.close();
    }

    /// Real X11 clicks (xdotool) on every filter button at several widths:
    /// the strip has no scrollbar to take them, the wheel still scrolls it,
    /// and the summary (photo count, Clear) does not move with it.
    #[test]
    #[ignore = "requires an X11 GTK display (Xvfb) and xdotool; run with --ignored --test-threads=1"]
    fn every_filter_button_takes_a_real_click_at_any_width() {
        adw::init().unwrap();
        crate::css::install_foundation(&gtk::gdk::Display::default().unwrap());
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(db::SCHEMA).unwrap();
        let panel = MetadataPanel::new(
            Rc::new(RefCell::new(c)),
            Rc::new(BrowseScope::default),
            Rc::new(|| {}),
            Rc::new(|_| {}),
        );
        let title = format!("pic-filter-strip-{}", std::process::id());
        let window = gtk::Window::builder()
            .title(title.as_str())
            .default_width(1400)
            .default_height(300)
            .build();
        window.set_child(Some(&panel.root));
        window.present();
        panel.root.set_visible(true);
        settle();
        let output = std::process::Command::new("xdotool")
            .args(["search", "--sync", "--name", title.as_str()])
            .output()
            .expect("xdotool");
        let xid = String::from_utf8(output.stdout).unwrap();
        let xid = xid.lines().next().expect("test window id").to_string();
        let strip = &panel.individual_controls;
        let toolbar = strip.ancestor(gtk::Box::static_type()).unwrap();
        let toolbar = toolbar.parent().unwrap();
        let summary = descendants(&toolbar)
            .into_iter()
            .find(|w| w.has_css_class("metadata-filter-summary"))
            .unwrap();
        let wide_height = strip.height();
        // 1400: everything fits; 900 and 600: the middle left on a 1366 px
        // screen with the sidebars open (the bug report). Much narrower, the
        // strip is thinner than one button and nothing is clickable anyway.
        for width in [1400, 900, 600] {
            window.set_default_size(width, 300);
            settle();
            assert_eq!(strip.height(), wide_height, "row height changed at {width}");
            assert!(
                !strip.hscrollbar().is_child_visible() || !strip.hscrollbar().is_visible(),
                "a scrollbar is shown at {width}"
            );
            let adjustment = strip.hadjustment();
            let summary_x = summary.compute_bounds(&window).unwrap().x();
            let buttons: Vec<gtk::MenuButton> = descendants(&strip.child().unwrap())
                .into_iter()
                .filter_map(|w| w.downcast::<gtk::MenuButton>().ok())
                .filter(|b| b.is_visible())
                .collect();
            assert!(
                buttons.len() >= 9,
                "expected every filter button, got {}",
                buttons.len()
            );
            for button in &buttons {
                // Bring the button into view as a wheel or swipe would.
                let inner = button.compute_bounds(&strip.child().unwrap()).unwrap();
                let wanted = f64::from(inner.x()) + adjustment.value() - 8.0;
                adjustment.set_value(wanted.clamp(
                    adjustment.lower(),
                    adjustment.upper() - adjustment.page_size(),
                ));
                settle();
                let bounds = button.compute_bounds(&window).unwrap();
                let (x, y) = (
                    f64::from(bounds.x() + bounds.width() / 2.0),
                    f64::from(bounds.y() + bounds.height() / 2.0),
                );
                let picked = window.pick(x, y, gtk::PickFlags::DEFAULT).unwrap();
                assert!(
                    &picked == button.upcast_ref::<gtk::Widget>() || picked.is_ancestor(button),
                    "at {width} px GTK routes a click on {:?} to {}",
                    button.label(),
                    picked.css_name()
                );
                let status = std::process::Command::new("xdotool")
                    .args([
                        "mousemove",
                        "--window",
                        xid.as_str(),
                        &format!("{}", x.round() as i32),
                        &format!("{}", y.round() as i32),
                        "click",
                        "1",
                    ])
                    .status()
                    .unwrap();
                assert!(status.success());
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
                while !button.is_active() && std::time::Instant::now() < deadline {
                    settle();
                }
                assert!(
                    button.is_active(),
                    "a real click at {width} px did not open {:?}",
                    button.label()
                );
                button.set_active(false);
                settle();
                assert_eq!(
                    summary.compute_bounds(&window).unwrap().x(),
                    summary_x,
                    "photo count and Clear moved while the strip scrolled at {width}"
                );
            }
            if adjustment.upper() > adjustment.page_size() + 1.0 {
                // A vertical mouse wheel over the strip scrolls it sideways.
                adjustment.set_value(adjustment.lower());
                settle();
                let first = buttons[0].compute_bounds(&window).unwrap();
                std::process::Command::new("xdotool")
                    .args([
                        "mousemove",
                        "--window",
                        xid.as_str(),
                        &format!("{}", (first.x() + first.width() / 2.0) as i32),
                        &format!("{}", (first.y() + first.height() / 2.0) as i32),
                        "click",
                        "5",
                    ])
                    .status()
                    .unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
                while adjustment.value() <= adjustment.lower()
                    && std::time::Instant::now() < deadline
                {
                    settle();
                }
                assert!(
                    adjustment.value() > adjustment.lower(),
                    "wheel did not scroll at {width}"
                );
            }
        }
        window.close();
    }
}

#[cfg(test)]
mod app_tests {
    use super::*;
    fn walk(w: &gtk::Widget) -> Vec<gtk::Widget> {
        let mut out = vec![w.clone()];
        let mut child = w.first_child();
        while let Some(c) = child {
            out.extend(walk(&c));
            child = c.next_sibling();
        }
        out
    }
    fn wait_until(mut predicate: impl FnMut() -> bool) {
        let start = Instant::now();
        let context = glib::MainContext::default();
        loop {
            while context.pending() {
                context.iteration(false);
            }
            if predicate() {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "GTK condition timed out"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    #[ignore = "requires isolated GTK display; run individually with --ignored"]
    fn opening_flash_choices_loads_indexed_values() {
        adw::init().unwrap();
        let dir = std::env::temp_dir().join(format!("pic-flash-choices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let database_path = dir.join("library.db");
        let connection = if let Some(source) = std::env::var_os("PIC_TEST_METADATA_DB") {
            std::fs::copy(source, &database_path).unwrap();
            db::open_existing(&database_path).unwrap()
        } else {
            let connection = db::open(&database_path).unwrap();
            let folder = db::insert_folder(&connection, dir.to_str().unwrap()).unwrap();
            for (name, flash) in [("flash.jpg", true), ("no-flash.jpg", false)] {
                let path = dir.join(name);
                image::RgbImage::from_pixel(32, 24, image::Rgb([80, 140, 210]))
                    .save(&path)
                    .unwrap();
                db::upsert_photo(
                    &connection,
                    &path,
                    Some(folder),
                    &db::PhotoMetadata {
                        searchable: db::metadata::SearchMetadata {
                            flash: Some(flash),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                )
                .unwrap();
            }
            connection
        };
        let selected_rating = Rc::new(RefCell::new(String::from("all")));
        let scope_rating = selected_rating.clone();
        let callback_rating = selected_rating.clone();
        let panel = MetadataPanel::new(
            Rc::new(RefCell::new(connection)),
            Rc::new(move || BrowseScope {
                rating: db::RatingFilter::from_key(&scope_rating.borrow()),
                ..BrowseScope::default()
            }),
            Rc::new(|| {}),
            Rc::new(move |key| *callback_rating.borrow_mut() = key.key().to_owned()),
        );
        let app = adw::Application::builder()
            .application_id("io.pic.FlashChoicesTest")
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let window = adw::ApplicationWindow::new(&app);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&panel.button);
        content.append(&panel.root);
        window.set_content(Some(&content));
        window.present();
        panel.button.set_active(true);
        let option = panel
            .filter_options
            .borrow()
            .iter()
            .find(|(field, _)| *field == Some(Field::Flash))
            .unwrap()
            .1
            .clone();
        option.set_active(true);
        let menu = panel
            .filter_buttons
            .borrow()
            .iter()
            .find(|(field, _)| *field == Field::Flash)
            .unwrap()
            .1
            .clone();
        menu.popup();
        let popover = menu.popover().unwrap();
        wait_until(|| {
            let labels = walk(popover.upcast_ref())
                .iter()
                .filter_map(|widget| widget.downcast_ref::<gtk::CheckButton>())
                .filter_map(|button| button.label())
                .collect::<Vec<_>>();
            labels.iter().any(|label| label.starts_with("Yes ("))
                && labels.iter().any(|label| label.starts_with("No ("))
        });
        popover.popdown();
        panel.all_button.set_active(true);
        let (choose, list, choices) = {
            let explorer = panel.explorer.borrow();
            let column = &explorer[0];
            (
                column.choose.clone(),
                column.list.clone(),
                column.choices.clone(),
            )
        };
        let flash_index = choices
            .borrow()
            .iter()
            .position(|field| *field == Field::Flash)
            .unwrap();
        choose.set_selected(flash_index as u32);
        wait_until(|| {
            let labels = walk(list.upcast_ref())
                .iter()
                .filter_map(|widget| widget.downcast_ref::<gtk::CheckButton>())
                .filter_map(|button| button.label())
                .collect::<Vec<_>>();
            labels.iter().any(|label| label.starts_with("Yes ("))
                && labels.iter().any(|label| label.starts_with("No ("))
        });
        let rating_index = choices
            .borrow()
            .iter()
            .position(|field| *field == Field::Rating)
            .unwrap();
        choose.set_selected(rating_index as u32);
        wait_until(|| {
            walk(list.upcast_ref())
                .iter()
                .filter_map(|widget| widget.downcast_ref::<gtk::CheckButton>())
                .filter_map(|button| button.label())
                .any(|label| label.starts_with("Unrated ("))
        });
        let unrated = walk(list.upcast_ref())
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::CheckButton>().ok())
            .find(|button| {
                button
                    .label()
                    .is_some_and(|label| label.starts_with("Unrated ("))
            })
            .unwrap();
        unrated.set_active(true);
        wait_until(|| selected_rating.borrow().as_str() == "unrated");
        panel.all_button.set_active(false);
        let rating_option = panel
            .filter_options
            .borrow()
            .iter()
            .find(|(field, _)| field.is_none())
            .unwrap()
            .1
            .clone();
        let rating_menu = panel
            .filter_buttons
            .borrow()
            .iter()
            .find(|(field, _)| *field == Field::Rating)
            .unwrap()
            .1
            .clone();
        rating_option.set_active(false);
        assert!(!rating_menu.is_visible());
        rating_option.set_active(true);
        assert!(rating_menu.is_visible());
        window.close();
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    #[ignore = "requires isolated GTK display; run individually with --ignored"]
    fn metadata_filters_actual_window_folder_album_and_layouts() {
        adw::init().unwrap();
        crate::register_bundled_icons();
        gtk::IconTheme::for_display(&gtk::gdk::Display::default().unwrap())
            .add_resource_path("/picrs/icons");
        let dir = std::env::temp_dir().join(format!("pic-metadata-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let c = db::open(&dir.join("library.db")).unwrap();
        let folder = db::insert_folder(&c, dir.to_str().unwrap()).unwrap();
        for (name, camera, iso) in [
            ("nikon-low.jpg", "NIKON Z 5", 100),
            ("nikon-high.jpg", "NIKON Z 5", 800),
            ("canon.jpg", "Canon R5", 100),
        ] {
            let path = dir.join(name);
            image::RgbImage::from_pixel(64, 48, image::Rgb([80, 140, 210]))
                .save(&path)
                .unwrap();
            let id = db::upsert_photo(
                &c,
                &path,
                Some(folder),
                &db::PhotoMetadata {
                    camera: Some(camera.into()),
                    iso: Some(iso),
                    width: Some(64),
                    height: Some(48),
                    searchable: db::metadata::SearchMetadata {
                        camera_model: Some(camera.into()),
                        has_exif: Some(true),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )
            .unwrap();
            if iso == 100 {
                db::set_rating(&c, id, 3).unwrap();
            }
        }
        let album = db::create_album(&c, "Metadata test").unwrap();
        c.execute(
            "INSERT INTO album_photos SELECT ?1,id FROM photos",
            [album.id],
        )
        .unwrap();
        for (key, value) in [
            (LAST_VIEW_SETTING_KEY, format!("folder:{folder}")),
            ("thumbnail-file-names", "true".into()),
        ] {
            db::set_setting(&c, key, &value).unwrap();
        }
        let app = adw::Application::builder()
            .application_id("io.pic.MetadataFilterTest")
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let window = build(&app, c);
        window.present();
        let root = window.clone().upcast::<gtk::Widget>();
        let filter = walk(&root)
            .into_iter()
            .find(|w| w.has_css_class("metadata-filter-toggle"))
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap();
        filter.set_active(true);
        let explorer = walk(&root)
            .into_iter()
            .find(|w| w.has_css_class("metadata-explorer"))
            .unwrap();
        // The explorer columns show only in ALL mode; every opening starts
        // with the individual filter buttons.
        let all = walk(&root)
            .into_iter()
            .find(|w| w.has_css_class("metadata-filter-all"))
            .unwrap()
            .downcast::<gtk::ToggleButton>()
            .unwrap();
        all.set_active(true);
        wait_until(|| {
            walk(&explorer)
                .iter()
                .filter_map(|w| w.downcast_ref::<gtk::CheckButton>())
                .any(|b| b.label().as_deref() == Some("nikon z 5 (2)"))
        });
        all.set_active(false);
        let camera = walk(&root)
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::MenuButton>().ok())
            .find(|b| b.label().as_deref() == Some("Camera"))
            .unwrap();
        camera.popup();
        let popup = camera.popover().unwrap();
        wait_until(|| {
            walk(popup.upcast_ref())
                .iter()
                .filter_map(|w| w.downcast_ref::<gtk::CheckButton>())
                .any(|b| b.label().as_deref() == Some("nikon z 5 (2)"))
        });
        let choice = walk(popup.upcast_ref())
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::CheckButton>().ok())
            .find(|b| b.label().as_deref() == Some("nikon z 5 (2)"))
            .unwrap();
        choice.set_active(true);
        popup.popdown();
        let query = db::open_existing(&dir.join("library.db")).unwrap();
        let browsed = |destination| {
            db::browse_photos(&query, &BrowseScope::load(&query, destination, ""))
                .unwrap()
                .len()
        };
        wait_until(|| browsed(Destination::AllPhotos) == 2);
        filter.set_active(false);
        filter.set_active(true);
        assert!(!Filters::load(&query).is_empty());
        let iso = walk(&root)
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::MenuButton>().ok())
            .find(|b| b.label().as_deref() == Some("ISO"))
            .unwrap();
        iso.popup();
        let popup = iso.popover().unwrap();
        wait_until(|| {
            walk(popup.upcast_ref())
                .iter()
                .filter_map(|w| w.downcast_ref::<gtk::CheckButton>())
                .any(|b| b.label().as_deref() == Some("100 (1)"))
        });
        walk(popup.upcast_ref())
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::CheckButton>().ok())
            .find(|b| b.label().as_deref() == Some("100 (1)"))
            .unwrap()
            .set_active(true);
        popup.popdown();
        wait_until(|| browsed(Destination::AllPhotos) == 1);
        assert_eq!(browsed(Destination::Album(album.id)), 1);
        let home = BrowseScope::load(&query, Destination::Albums, "");
        assert_eq!(db::browse_albums(&query, &home).unwrap()[0].photo_count, 1);
        let gallery = Rc::new(crate::grid::Gallery::new(
            &[],
            640,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        ));
        let connection = Rc::new(RefCell::new(
            db::open_existing(&dir.join("library.db")).unwrap(),
        ));
        for layout in [
            crate::grid::PhotoLayout::Grid,
            crate::grid::PhotoLayout::PhotoWall,
            crate::grid::PhotoLayout::Masonry,
        ] {
            gallery.set_layout(layout);
            for scope in [
                sidebar::SidebarFilter::All,
                sidebar::SidebarFilter::Folder(folder),
                sidebar::SidebarFilter::Album(album.id),
            ] {
                refresh_grid_preserving_folder_viewport(
                    &connection,
                    scope,
                    "",
                    PhotoSort {
                        field: SortField::Name,
                        direction: SortDirection::Ascending,
                    },
                    &gallery,
                );
                wait_until(|| gallery.photo_objects().len() == 1);
                assert_eq!(
                    gallery.photo_objects()[0].camera().as_deref(),
                    Some("NIKON Z 5")
                );
            }
        }

        let clear = walk(&root)
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Button>().ok())
            .find(|b| b.has_css_class("metadata-filter-clear"))
            .unwrap();
        clear.emit_clicked();
        wait_until(|| browsed(Destination::AllPhotos) == 3);
        // Wait for the asynchronous gallery to settle before destroying its surface.
        let start = Instant::now();
        wait_until(|| start.elapsed() > Duration::from_millis(500));
        window.close();
        drop(query);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
