//! The Settings 2.0 window frame (issue #284): a permanent sidebar of
//! grouped pages beside a content pane whose header names the page.
//!
//! The page table (`PAGES`) is the one place that says which pages exist,
//! their order, group, icon and header text; `present` builds the pages and
//! hands them to [`build`]. Stack names are unchanged from Settings 1, so
//! `SettingsWindow::present(initial_page)` callers keep working.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use libadwaita::prelude::*;

use super::library_manager::COMMAND_LABELS;

/// One Settings page as listed in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PageSpec {
    /// The `gtk::Stack` child name (`present(initial_page)` uses it).
    pub name: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub icon: &'static str,
    pub group: &'static str,
    /// Its content is data (library names, counts), not settings: Settings
    /// search finds it by title and keywords only.
    pub data: bool,
}

pub(super) const PAGES: &[PageSpec] = &[
    PageSpec {
        name: "interface",
        title: "Interface",
        subtitle: "Thumbnails, startup and tooltips",
        icon: "preferences-desktop-display-symbolic",
        data: false,
        group: "General",
    },
    PageSpec {
        name: "menus",
        title: "Menus",
        subtitle: "Visible menu items",
        icon: "open-menu-symbolic",
        data: false,
        group: "General",
    },
    PageSpec {
        name: "sidebar",
        title: "Sidebar",
        subtitle: "Sidebar sections and layout",
        icon: "sidebar-show-symbolic",
        data: false,
        group: "General",
    },
    PageSpec {
        name: "shortcuts",
        title: "Keyboard shortcuts",
        subtitle: "Every key, grouped by where it works",
        icon: "input-keyboard-symbolic",
        data: false,
        group: "General",
    },
    PageSpec {
        name: "themes",
        title: "Themes",
        subtitle: "Colours, corners and album designs",
        icon: "preferences-desktop-appearance-symbolic",
        data: false,
        group: "Appearance",
    },
    PageSpec {
        name: "albums",
        title: "Albums",
        subtitle: "Album layout and covers",
        icon: "view-grid-symbolic",
        data: false,
        group: "Appearance",
    },
    PageSpec {
        name: "database",
        title: "Libraries",
        subtitle: "Libraries, backups and maintenance",
        icon: "x-office-address-book-symbolic",
        data: true,
        group: "Library",
    },
    PageSpec {
        name: "folders",
        title: "Folders",
        subtitle: "Watched folders, excluded folders and Delete",
        icon: "folder-pictures-symbolic",
        data: false,
        group: "Library",
    },
    PageSpec {
        name: "formats",
        title: "File formats",
        subtitle: "File types and RAW pairs",
        icon: "image-x-generic-symbolic",
        data: false,
        group: "Library",
    },
    PageSpec {
        name: "library",
        title: "Stats",
        subtitle: "Current library overview",
        icon: "document-properties-symbolic",
        data: true,
        group: "Library",
    },
    PageSpec {
        name: "maintenance",
        title: "Maintenance",
        subtitle: "Thumbnail cache, overlays and library cleanup",
        icon: "edit-clear-all-symbolic",
        data: false,
        group: "Library",
    },
    PageSpec {
        name: "about",
        title: "About",
        subtitle: "Version and package",
        icon: "help-about-symbolic",
        data: false,
        group: "PIC",
    },
];

pub(super) fn spec(name: &str) -> Option<&'static PageSpec> {
    PAGES.iter().find(|page| page.name == name)
}

/// The default window size: large enough for the Library Manager's three
/// panels, never larger than 92 % of the main window it belongs to.
/// The Settings window's size, saved in the open library's settings table
/// when the window is hidden or closed.
pub(super) const SIZE_WIDTH_SETTING_KEY: &str = "settings-window-width";
pub(super) const SIZE_HEIGHT_SETTING_KEY: &str = "settings-window-height";
/// The smallest size the window allows (its size request).
pub(super) const MIN_SIZE: (i32, i32) = (760, 520);

/// The size to open at: the saved one (never below the minimum), else the
/// default for the main window's size.
pub(super) fn window_size(
    saved: Option<(i32, i32)>,
    parent_width: i32,
    parent_height: i32,
) -> (i32, i32) {
    match saved {
        Some((width, height)) if width > 0 && height > 0 => {
            (width.max(MIN_SIZE.0), height.max(MIN_SIZE.1))
        }
        _ => default_size(parent_width, parent_height),
    }
}

pub(super) fn default_size(parent_width: i32, parent_height: i32) -> (i32, i32) {
    let fit = |parent: i32, preferred: i32, minimum: i32| {
        if parent <= 0 {
            preferred
        } else {
            preferred.min(parent * 92 / 100).max(minimum)
        }
    };
    (fit(parent_width, 1440, 860), fit(parent_height, 900, 560))
}

/// One searchable piece of text on a Settings page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SearchEntry {
    pub page: &'static str,
    pub text: String,
}

/// The hits for `query`, best first: page names, then settings whose text
/// starts with the query, then any setting with a word starting with each
/// query word (case-insensitive, in any order). Empty for an empty query.
pub(super) fn search(query: &str, entries: &[SearchEntry]) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut ranked: Vec<(u8, usize)> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let text = entry.text.to_lowercase();
        let page = spec(entry.page);
        let context = page
            .map(|page| format!("{} {}", page.title, page.group).to_lowercase())
            .unwrap_or_default();
        let in_text = |word: &str| word_starts(&text, word);
        if !words
            .iter()
            .all(|word| in_text(word) || word_starts(&context, word))
        {
            continue;
        }
        let is_page_title = page.is_some_and(|page| page.title == entry.text);
        let rank = if is_page_title {
            0
        } else if text.starts_with(&query) {
            1
        } else if words.iter().all(|word| in_text(word)) {
            2
        } else {
            3
        };
        ranked.push((rank, index));
    }
    ranked.sort_by_key(|&(rank, index)| (rank, index));
    let mut seen = std::collections::HashSet::new();
    ranked
        .into_iter()
        .map(|(_, index)| index)
        .filter(|&index| seen.insert((entries[index].page, entries[index].text.to_lowercase())))
        .take(60)
        .collect()
}

/// Whether some word of `text` (split at anything but letters and digits)
/// starts with `word`: "raw" finds "RAW" and ".raw" but not "Draw".
fn word_starts(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .any(|part| part.starts_with(word))
}

/// Fixed entries: every page title and subtitle, plus Libraries keywords.
fn fixed_entries() -> Vec<SearchEntry> {
    let mut entries = Vec::new();
    for page in PAGES {
        entries.push(SearchEntry {
            page: page.name,
            text: page.title.to_string(),
        });
        entries.push(SearchEntry {
            page: page.name,
            text: page.subtitle.to_string(),
        });
    }
    // The Libraries page's live table is not indexed; its commands are.
    entries.extend(COMMAND_LABELS.iter().map(|(_, label)| SearchEntry {
        page: "database",
        text: label.trim_end_matches('…').to_string(),
    }));
    entries
}

/// Index the visible text of every settings page, with the widget to show
/// for each hit. Built on the first search, when every page exists.
fn index_pages(stack: &gtk::Stack) -> Vec<(SearchEntry, Option<glib::WeakRef<gtk::Widget>>)> {
    fn walk(
        widget: &gtk::Widget,
        page: &'static str,
        out: &mut Vec<(SearchEntry, Option<glib::WeakRef<gtk::Widget>>)>,
    ) {
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            let text = label.text().trim().to_string();
            if text.chars().any(char::is_alphabetic) && text.chars().count() <= 200 {
                out.push((SearchEntry { page, text }, Some(widget.downgrade())));
            }
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            walk(&next, page, out);
            child = next.next_sibling();
        }
    }
    let mut out: Vec<_> = fixed_entries()
        .into_iter()
        .map(|entry| (entry, None))
        .collect();
    for page in PAGES {
        if page.data {
            continue;
        }
        if let Some(child) = stack.child_by_name(page.name) {
            walk(&child, page.name, &mut out);
        }
    }
    out
}

/// Show a search hit: scroll its row into view and highlight it briefly.
fn reveal(target: &gtk::Widget) {
    // The row is the nearest list row; a heading or loose label stands for
    // itself (its parent is the whole page).
    let mut row = target.clone();
    let mut cursor = target.parent();
    while let Some(widget) = cursor {
        if widget.is::<gtk::ListBoxRow>() {
            row = widget;
            break;
        }
        cursor = widget.parent();
    }
    let mut ancestor = row.parent();
    while let Some(widget) = ancestor {
        if let Ok(scroller) = widget.clone().downcast::<gtk::ScrolledWindow>() {
            if let Some(content) = scroller.child() {
                if let Some(point) =
                    row.compute_point(&content, &gtk::graphene::Point::new(0.0, 0.0))
                {
                    let adjustment = scroller.vadjustment();
                    let wanted = f64::from(point.y()) - 48.0;
                    adjustment.set_value(wanted.clamp(
                        adjustment.lower(),
                        adjustment.upper() - adjustment.page_size(),
                    ));
                }
            }
            break;
        }
        ancestor = widget.parent();
    }
    row.add_css_class("settings-search-hit");
    let weak = row.downgrade();
    glib::timeout_add_local_once(std::time::Duration::from_millis(1800), move || {
        if let Some(row) = weak.upgrade() {
            row.remove_css_class("settings-search-hit");
        }
    });
}

/// Build the window content: sidebar (grouped page list) and content pane
/// (page header plus `stack`). Returns the root widget.
pub(super) fn build(stack: &gtk::Stack) -> gtk::Widget {
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    list.add_css_class("settings-nav");
    list.set_selection_mode(gtk::SelectionMode::Single);
    for page in PAGES {
        let row = gtk::ListBoxRow::new();
        row.set_widget_name(page.name);
        row.set_tooltip_text(Some(page.subtitle));
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        line.append(&gtk::Image::from_icon_name(page.icon));
        let label = gtk::Label::new(Some(page.title));
        label.set_xalign(0.0);
        line.append(&label);
        row.set_child(Some(&line));
        row.update_property(&[gtk::accessible::Property::Label(page.title)]);
        list.append(&row);
    }
    list.set_header_func(|row, before| {
        let group = spec(&row.widget_name()).map(|page| page.group);
        let previous = before.and_then(|before| spec(&before.widget_name()).map(|page| page.group));
        if group == previous {
            row.set_header(None::<&gtk::Widget>);
            return;
        }
        let heading = gtk::Label::new(group);
        heading.set_xalign(0.0);
        heading.add_css_class("settings-nav-heading");
        heading.add_css_class("settings-section-title");
        heading.add_css_class("dim-label");
        row.set_header(Some(&heading));
    });

    let nav_scroll = gtk::ScrolledWindow::new();
    nav_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    nav_scroll.set_vexpand(true);
    nav_scroll.set_child(Some(&list));

    let search_button = gtk::ToggleButton::new();
    search_button.set_icon_name("system-search-symbolic");
    search_button.set_tooltip_text(Some("Search settings (Ctrl+F)"));
    search_button.update_property(&[gtk::accessible::Property::Label("Search settings")]);
    let nav_header = adw::HeaderBar::new();
    nav_header.set_show_end_title_buttons(false);
    nav_header.pack_start(&search_button);
    nav_header.set_title_widget(Some(&adw::WindowTitle::new("Settings", "")));

    let search_entry = gtk::SearchEntry::new();
    search_entry.set_placeholder_text(Some("Search settings"));
    search_entry.set_hexpand(true);
    let search_bar = gtk::SearchBar::new();
    search_bar.add_css_class("settings-search-bar");
    search_bar.set_child(Some(&search_entry));
    search_bar.connect_entry(&search_entry);
    search_bar.set_show_close_button(false);
    search_button
        .bind_property("active", &search_bar, "search-mode-enabled")
        .bidirectional()
        .sync_create()
        .build();

    let results = gtk::ListBox::new();
    results.add_css_class("navigation-sidebar");
    results.add_css_class("settings-nav");
    results.add_css_class("settings-search-results");
    results.set_selection_mode(gtk::SelectionMode::Browse);
    let results_scroll = gtk::ScrolledWindow::new();
    results_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    results_scroll.set_vexpand(true);
    results_scroll.set_child(Some(&results));
    let no_results = adw::StatusPage::new();
    no_results.set_icon_name(Some("system-search-symbolic"));
    no_results.set_title("No results");
    no_results.set_description(Some("Try a different word"));
    no_results.add_css_class("compact");
    let nav_stack = gtk::Stack::new();
    nav_stack.add_named(&nav_scroll, Some("pages"));
    nav_stack.add_named(&results_scroll, Some("results"));
    nav_stack.add_named(&no_results, Some("empty"));

    let sidebar_body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sidebar_body.append(&search_bar);
    sidebar_body.append(&nav_stack);
    let sidebar = adw::ToolbarView::new();
    sidebar.add_css_class("settings-sidebar");
    sidebar.add_top_bar(&nav_header);
    sidebar.set_content(Some(&sidebar_body));

    let index: Rc<RefCell<Vec<(SearchEntry, Option<glib::WeakRef<gtk::Widget>>)>>> = Rc::default();
    let hits: Rc<RefCell<Vec<usize>>> = Rc::default();
    let refresh_now: Rc<dyn Fn(&gtk::SearchEntry)>;
    {
        let (stack, index, hits, results, nav_stack) = (
            stack.clone(),
            index.clone(),
            hits.clone(),
            results.clone(),
            nav_stack.clone(),
        );
        // Shared by search-changed (delayed while typing) and Enter, so Enter
        // never opens a result of the previous query.
        let refresh = move |entry: &gtk::SearchEntry| {
            let query = entry.text();
            if query.trim().is_empty() {
                hits.borrow_mut().clear();
                nav_stack.set_visible_child_name("pages");
                return;
            }
            if index.borrow().is_empty() {
                *index.borrow_mut() = index_pages(&stack);
            }
            let index = index.borrow();
            let entries: Vec<SearchEntry> = index.iter().map(|(entry, _)| entry.clone()).collect();
            let found = search(&query, &entries);
            while let Some(row) = results.row_at_index(0) {
                results.remove(&row);
            }
            for &position in &found {
                let entry = &entries[position];
                let Some(page) = spec(entry.page) else {
                    continue;
                };
                let line = gtk::Box::new(gtk::Orientation::Vertical, 2);
                let title = gtk::Label::new(Some(&entry.text));
                title.set_xalign(0.0);
                title.set_ellipsize(gtk::pango::EllipsizeMode::End);
                let place = gtk::Label::new(Some(&format!("{} › {}", page.group, page.title)));
                place.set_xalign(0.0);
                place.add_css_class("dim-label");
                place.add_css_class("dim-label");
                line.append(&title);
                line.append(&place);
                let row = gtk::ListBoxRow::new();
                row.set_tooltip_text(Some(&entry.text));
                row.set_child(Some(&line));
                results.append(&row);
            }
            *hits.borrow_mut() = found.clone();
            nav_stack.set_visible_child_name(if found.is_empty() { "empty" } else { "results" });
        };
        let refresh = Rc::new(refresh);
        {
            let refresh = refresh.clone();
            search_entry.connect_search_changed(move |entry| refresh(entry));
        }
        refresh_now = refresh;
    }
    let open_hit = {
        let (stack, index, hits) = (stack.clone(), index.clone(), hits.clone());
        move |position: usize| {
            let Some(&entry_index) = hits.borrow().get(position) else {
                return;
            };
            let index = index.borrow();
            let Some((entry, target)) = index.get(entry_index) else {
                return;
            };
            stack.set_visible_child_name(entry.page);
            if let Some(target) = target.as_ref().and_then(|weak| weak.upgrade()) {
                // Wait one frame so the newly shown page has its layout.
                glib::idle_add_local_once(move || reveal(&target));
            }
        }
    };
    {
        let open_hit = open_hit.clone();
        results.connect_row_activated(move |_, row| open_hit(row.index().max(0) as usize));
    }
    search_entry.connect_activate(move |entry| {
        refresh_now(entry);
        open_hit(0);
    });
    {
        let search_entry = search_entry.clone();
        let list = list.clone();
        search_bar.connect_search_mode_enabled_notify(move |bar| {
            if !bar.is_search_mode() {
                search_entry.set_text("");
                // Keep keyboard focus in the window: back on the page list.
                if let Some(row) = list.selected_row() {
                    row.grab_focus();
                }
            }
        });
    }

    let title = adw::WindowTitle::new("", "");
    let content_header = adw::HeaderBar::new();
    content_header.set_show_start_title_buttons(false);
    content_header.set_title_widget(Some(&title));
    let content = adw::ToolbarView::new();
    content.add_css_class("settings-content");
    content.add_top_bar(&content_header);
    content.set_content(Some(stack));

    let split = adw::OverlaySplitView::new();
    split.add_css_class("settings-split");
    split.set_sidebar(Some(&sidebar));
    split.set_content(Some(&content));
    // Permanent navigation: the sidebar never collapses into an overlay.
    split.set_collapsed(false);
    split.set_show_sidebar(true);
    split.set_min_sidebar_width(200.0);
    split.set_max_sidebar_width(240.0);
    split.set_sidebar_width_fraction(0.2);

    let sync_from_stack = {
        let list = list.clone();
        let title = title.clone();
        move |stack: &gtk::Stack| {
            let Some(name) = stack.visible_child_name() else {
                return;
            };
            if let Some(page) = spec(&name) {
                title.set_title(page.title);
                title.set_subtitle("");
            }
            let mut child = list.first_child();
            while let Some(widget) = child {
                if let Ok(row) = widget.clone().downcast::<gtk::ListBoxRow>() {
                    if row.widget_name() == name && !row.is_selected() {
                        list.select_row(Some(&row));
                    }
                }
                child = widget.next_sibling();
            }
        }
    };
    sync_from_stack(stack);
    stack.connect_visible_child_name_notify(sync_from_stack);
    {
        let stack = stack.clone();
        list.connect_row_selected(move |_, row| {
            if let Some(row) = row {
                let name = row.widget_name();
                if stack.visible_child_name().as_deref() != Some(name.as_str()) {
                    stack.set_visible_child_name(&name);
                }
            }
        });
    }
    // Ctrl+F searches Settings; the Library Manager's own Ctrl+F (deeper in
    // the tree) still searches libraries while it has focus.
    // Managed: the window runs it even when nothing has focus, after the
    // focused widget's own local shortcuts.
    let shortcuts = gtk::ShortcutController::new();
    shortcuts.set_scope(gtk::ShortcutScope::Managed);
    shortcuts.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>f"),
        Some(gtk::CallbackAction::new(move |_, _| {
            search_button.set_active(true);
            search_entry.grab_focus();
            glib::Propagation::Stop
        })),
    ));
    split.add_controller(shortcuts);
    split.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_settings_1_page_name_is_kept_once() {
        let mut names: Vec<&str> = PAGES.iter().map(|page| page.name).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "about",
                "albums",
                "database",
                "folders",
                "formats",
                "interface",
                "library",
                "maintenance",
                "menus",
                "shortcuts",
                "sidebar",
                "themes"
            ]
        );
    }

    #[test]
    fn only_the_libraries_table_and_stats_are_data_pages() {
        let data: Vec<&str> = PAGES
            .iter()
            .filter(|page| page.data)
            .map(|page| page.name)
            .collect();
        assert_eq!(data, ["database", "library"]);
    }

    #[test]
    fn pages_of_a_group_are_listed_together() {
        let mut seen: Vec<&str> = Vec::new();
        for page in PAGES {
            if seen.last() != Some(&page.group) {
                assert!(!seen.contains(&page.group), "{} is split", page.group);
                seen.push(page.group);
            }
        }
    }

    fn entries(items: &[(&'static str, &str)]) -> Vec<SearchEntry> {
        items
            .iter()
            .map(|(page, text)| SearchEntry {
                page,
                text: (*text).to_string(),
            })
            .collect()
    }

    #[test]
    fn search_finds_settings_by_any_words_and_ranks_page_names_first() {
        let index = entries(&[
            ("interface", "Show thumbnail captions"),
            ("themes", "Corner style"),
            ("interface", "Thumbnail size"),
            ("interface", "Interface"),
            ("formats", "Pair RAW and JPEG files"),
            ("menus", "Draw"),
        ]);
        assert_eq!(search("thumbnail", &index), [2, 0]);
        assert_eq!(search("SIZE thumb", &index), [2]);
        assert_eq!(search("jpeg raw", &index), [4]);
        // Words match from their start: "raw" is not inside "Draw".
        assert_eq!(search("raw", &index), [4]);
        // A page title beats settings that merely live on that page.
        assert_eq!(search("interface", &index), [3, 0, 2]);
        assert!(search("   ", &index).is_empty());
        assert!(search("wallpaper", &index).is_empty());
    }

    #[test]
    fn search_lists_a_setting_shown_twice_on_a_page_once() {
        let index = entries(&[
            ("menus", "Slideshow"),
            ("menus", "slideshow"),
            ("sidebar", "Slideshow"),
        ]);
        assert_eq!(search("slide", &index), [0, 2]);
    }

    #[test]
    fn library_actions_are_searchable_without_indexing_the_table() {
        let fixed = fixed_entries();
        let found = search("remove library", &fixed);
        assert!(found
            .iter()
            .any(|&i| fixed[i].page == "database" && fixed[i].text == "Remove library"));
    }

    #[test]
    fn a_saved_size_wins_but_never_below_the_minimum() {
        assert_eq!(window_size(Some((1500, 900)), 2560, 1440), (1500, 900));
        assert_eq!(window_size(Some((300, 200)), 2560, 1440), MIN_SIZE);
        assert_eq!(window_size(Some((0, 0)), 2560, 1440), (1440, 900));
        assert_eq!(window_size(None, 1366, 740), (1256, 680));
    }

    #[test]
    fn the_default_size_fits_the_main_window() {
        assert_eq!(default_size(2560, 1440), (1440, 900));
        assert_eq!(default_size(1366, 740), (1256, 680));
        assert_eq!(default_size(900, 600), (860, 560));
        assert_eq!(default_size(0, 0), (1440, 900));
    }
}
