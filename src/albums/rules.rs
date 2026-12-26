//! Smart Album rules: the editable condition rows (pure) and the native rules
//! dialog that edits them. One condition per field, mapped one-to-one onto a
//! filter category, so a saved album keeps PIC's filter semantics: AND
//! between conditions, OR between the values chosen for one condition.
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use libadwaita::prelude::*;
use rusqlite::Connection;

use crate::db::filters::{self, AlbumRules, Field, Filters, Selection};
use crate::db::{self, Album};

/// Comparison a condition applies; only those the filter predicate supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleOp {
    AnyOf,
    Between,
    AtLeast,
    AtMost,
    /// Time blocks: which block length the values list.
    EveryHalfHour,
    EveryHour,
}

impl RuleOp {
    pub fn label(self, field: Field) -> &'static str {
        match self {
            Self::AnyOf if is_flag(field) => "is",
            Self::AnyOf if field == Field::Tags => "has any of",
            Self::AnyOf if field.makes_albums() => "one for each of",
            Self::AnyOf => "is any of",
            Self::Between => "between",
            Self::AtLeast if field == Field::CaptureDate => "on or after",
            Self::AtLeast if field == Field::CaptureTime => "at or after",
            Self::AtLeast => "at least",
            Self::AtMost if field == Field::CaptureDate => "on or before",
            Self::AtMost if field == Field::CaptureTime => "at or before",
            Self::AtMost => "at most",
            Self::EveryHalfHour => "every 30 minutes",
            Self::EveryHour => "every hour",
        }
    }
    fn ranged(self) -> bool {
        matches!(self, Self::Between | Self::AtLeast | Self::AtMost)
    }
    /// The block length of a Time blocks comparison.
    pub fn block_minutes(self) -> Option<u32> {
        match self {
            Self::EveryHalfHour => Some(30),
            Self::EveryHour => Some(60),
            _ => None,
        }
    }
}

fn is_flag(field: Field) -> bool {
    matches!(
        field,
        Field::Flash | Field::Gps | Field::Favorite | Field::Edited | Field::Metadata
    )
}

/// Fields a Smart Album can use: every metadata filter field except Files
/// (online, offline and corrupt are not stored metadata), Capture month and
/// Capture year after Capture date, and the conditions that make several
/// albums (`Field::makes_albums`) when the dialog makes new ones
/// (`time_blocks`).
pub fn rule_fields(time_blocks: bool) -> Vec<Field> {
    Field::ALL
        .into_iter()
        .filter(|field| *field != Field::Files)
        .flat_map(|field| match field {
            Field::CaptureDate if time_blocks => vec![
                field,
                Field::CaptureMonth,
                Field::CaptureYear,
                Field::YearAlbums,
                Field::MonthAlbums,
            ],
            Field::CaptureDate => vec![field, Field::CaptureMonth, Field::CaptureYear],
            _ => vec![field],
        })
        .chain(time_blocks.then_some(Field::TimeBlocks))
        .collect()
}

pub fn operators(field: Field) -> &'static [RuleOp] {
    if field == Field::TimeBlocks {
        &[RuleOp::EveryHour, RuleOp::EveryHalfHour]
    } else if field.ranged() {
        &[
            RuleOp::AnyOf,
            RuleOp::Between,
            RuleOp::AtLeast,
            RuleOp::AtMost,
        ]
    } else {
        &[RuleOp::AnyOf]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Condition {
    pub field: Field,
    pub op: RuleOp,
    pub values: Vec<String>,
    pub min: String,
    pub max: String,
}

impl Condition {
    pub fn new(field: Field) -> Self {
        Self {
            field,
            op: operators(field)[0],
            values: Vec::new(),
            min: String::new(),
            max: String::new(),
        }
    }
    /// Switching between a value list and a range drops what the new
    /// operator cannot show, so nothing hidden is saved.
    pub fn set_op(&mut self, op: RuleOp) {
        if op == self.op {
            return;
        }
        self.op = op;
        if op.ranged() || op.block_minutes().is_some() {
            self.values.clear();
        } else {
            self.min.clear();
            self.max.clear();
        }
        match op {
            RuleOp::AtLeast => self.max.clear(),
            RuleOp::AtMost => self.min.clear(),
            _ => {}
        }
    }
    fn selection(&self) -> Result<Selection> {
        let label = self.field.label();
        let (min, max) = (self.min.trim(), self.max.trim());
        match self.op {
            RuleOp::AnyOf | RuleOp::EveryHalfHour | RuleOp::EveryHour => {
                anyhow::ensure!(!self.values.is_empty(), "Choose at least one {label} value")
            }
            RuleOp::Between => anyhow::ensure!(
                !min.is_empty() && !max.is_empty(),
                "Enter both {label} bounds"
            ),
            RuleOp::AtLeast => anyhow::ensure!(!min.is_empty(), "Enter the lowest {label}"),
            RuleOp::AtMost => anyhow::ensure!(!max.is_empty(), "Enter the highest {label}"),
        }
        let mut selection = Selection::default();
        if !min.is_empty() || !max.is_empty() {
            let mut check = Filters::default();
            check.range(self.field, min, max)?;
            selection = check.categories.remove(&self.field).unwrap_or_default();
        }
        selection.values = self.values.clone();
        Ok(selection)
    }
}

/// Minutes from "HH:MM" `start` to inclusive `end`.
fn block_length(start: &str, end: &str) -> u32 {
    let minutes = |time: &str| {
        let (h, m) = time.split_once(':').unwrap_or(("0", "0"));
        h.parse::<u32>().unwrap_or(0) * 60 + m.parse::<u32>().unwrap_or(0)
    };
    minutes(end).saturating_sub(minutes(start)) + 1
}

fn rating_values(rating: &str) -> Option<Vec<String>> {
    match rating {
        "unrated" => Some(vec!["0".into()]),
        "stars" => Some((1..=5).map(|n| n.to_string()).collect()),
        "0" | "1" | "2" | "3" | "4" | "5" => Some(vec![rating.into()]),
        _ => None,
    }
}

/// Rows for saved rules. The toolbar rating choice becomes the Rating row's
/// values (intersected with Rating values chosen in the Explorer, which is
/// what the two together match).
pub fn conditions_from_rules(rules: &AlbumRules) -> Vec<Condition> {
    let rating = rating_values(&rules.rating);
    let mut conditions = Vec::new();
    for (field, selection) in &rules.categories {
        let op = match (
            selection.values.is_empty(),
            selection.min.is_some(),
            selection.max.is_some(),
        ) {
            (false, _, _) => RuleOp::AnyOf,
            (true, true, true) => RuleOp::Between,
            (true, true, false) => RuleOp::AtLeast,
            (true, false, true) => RuleOp::AtMost,
            (true, false, false) => RuleOp::AnyOf,
        };
        // Time blocks: the length of the first saved block.
        let op = match selection.values.first() {
            Some(value) if *field == Field::TimeBlocks => match filters::parse_time_block(value) {
                Ok((start, end)) if block_length(&start, &end) == 30 => RuleOp::EveryHalfHour,
                _ => RuleOp::EveryHour,
            },
            None if *field == Field::TimeBlocks => RuleOp::EveryHour,
            _ => op,
        };
        let mut condition = Condition {
            field: *field,
            op,
            values: selection.values.clone(),
            min: selection.min.clone().unwrap_or_default(),
            max: selection.max.clone().unwrap_or_default(),
        };
        if *field == Field::Rating {
            if let Some(rating) = &rating {
                condition.values.retain(|value| rating.contains(value));
            }
        }
        conditions.push(condition);
    }
    if let Some(values) = rating {
        if !rules.categories.contains_key(&Field::Rating) {
            conditions.push(Condition {
                values,
                ..Condition::new(Field::Rating)
            });
        }
    }
    conditions
}

pub fn rules_from_conditions(conditions: &[Condition]) -> Result<AlbumRules> {
    anyhow::ensure!(!conditions.is_empty(), "Add at least one condition");
    let mut rules = AlbumRules::default();
    for condition in conditions {
        anyhow::ensure!(
            !rules.categories.contains_key(&condition.field),
            "Use one {} condition",
            condition.field.label()
        );
        rules
            .categories
            .insert(condition.field, condition.selection()?);
    }
    rules.validate()?;
    Ok(rules)
}

/// What the rules dialog shows around the conditions.
pub struct RulesDialogSpec {
    pub title: String,
    pub subtitle: Option<String>,
    /// `Some` shows an editable album name, prefilled with this text.
    pub name: Option<String>,
    pub accept_label: &'static str,
    /// A banner above the conditions, e.g. filters that could not be saved.
    pub notice: Option<String>,
    /// Offer Time blocks, Album per year and Album per month, which make one
    /// Smart Album per chosen value (new Smart Albums, and sets of them).
    pub time_blocks: bool,
    /// The albums made together whose one rule this dialog edits.
    pub edited_set: Option<Arc<db::SavedAlbumSet>>,
}

/// Gets the album name, the validated rules and how a Time blocks
/// condition's albums are named.
type Accept = Rc<dyn Fn(&str, &AlbumRules, db::TimeBlockNames) -> Result<()>>;

struct Editor {
    connection: Rc<RefCell<Connection>>,
    conditions: RefCell<Vec<Condition>>,
    list: gtk::ListBox,
    status: gtk::Label,
    error: gtk::Label,
    /// Weak: the button's click handler holds the editor.
    accept: glib::WeakRef<gtk::Button>,
    name: Option<adw::EntryRow>,
    time_blocks: bool,
    /// Album names of a Time blocks condition; shown only with one.
    names_group: adw::PreferencesGroup,
    names: adw::ComboRow,
    edited_set: Option<Arc<db::SavedAlbumSet>>,
    pending_count: RefCell<Option<glib::SourceId>>,
    /// Which preview is current; a worker's older answer is dropped.
    asked: Cell<u64>,
}

/// Present the Smart Album rules dialog. `on_accept` gets the album name
/// (empty when the dialog has no name field) and validated rules; an error
/// it returns is shown in the dialog, which then stays open.
pub fn present_rules_dialog(
    parent: &gtk::Widget,
    connection: Rc<RefCell<Connection>>,
    spec: RulesDialogSpec,
    rules: Option<&AlbumRules>,
    on_accept: Accept,
) -> adw::Dialog {
    let dialog = adw::Dialog::builder()
        .title(&spec.title)
        .content_width(620)
        .content_height(520)
        .build();
    dialog.add_css_class("smart-album-rules-dialog");
    let header = adw::HeaderBar::new();
    header.set_show_start_title_buttons(false);
    header.set_show_end_title_buttons(false);
    if let Some(subtitle) = &spec.subtitle {
        header.set_title_widget(Some(&adw::WindowTitle::new(&spec.title, subtitle)));
    }
    let cancel = gtk::Button::with_label("Cancel");
    header.pack_start(&cancel);
    let accept = gtk::Button::with_label(spec.accept_label);
    accept.add_css_class("suggested-action");
    header.pack_end(&accept);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    if let Some(notice) = &spec.notice {
        let banner = adw::Banner::new(notice);
        banner.set_revealed(true);
        toolbar.add_top_bar(&banner);
    }

    let page = adw::PreferencesPage::new();
    let name = spec.name.as_ref().map(|text| {
        let group = adw::PreferencesGroup::new();
        let row = adw::EntryRow::builder()
            .title("Album name")
            .text(text)
            .build();
        group.add(&row);
        page.add(&group);
        row
    });

    let group = adw::PreferencesGroup::builder()
        .title("Conditions")
        .description("Photos must match every condition. Choosing several values for one condition matches any of them.")
        .build();
    let add = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("list-add-symbolic")
                .label("Add Condition")
                .build(),
        )
        .valign(gtk::Align::Center)
        .build();
    add.add_css_class("flat");
    add.add_css_class("smart-album-add-condition");
    group.set_header_suffix(Some(&add));
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    list.add_css_class("smart-album-conditions");
    group.add(&list);
    page.add(&group);

    let names_group = adw::PreferencesGroup::builder()
        .title("Album Names")
        .description("Each chosen time block becomes its own Smart Album.")
        .build();
    // Each choice is an example name, with the album's name.
    let examples = |name: &str| {
        db::TimeBlockNames::ALL
            .map(|names| names.example(name))
            .to_vec()
    };
    let name_labels = examples(spec.name.as_deref().unwrap_or_default());
    let name_labels: Vec<&str> = name_labels.iter().map(String::as_str).collect();
    let names = adw::ComboRow::builder()
        .title("Name albums")
        .model(&gtk::StringList::new(&name_labels))
        .build();
    names.add_css_class("smart-album-time-block-names");
    names.set_list_factory(Some(&untruncated_choices(&names)));
    if let Some(saved) = &spec.edited_set {
        let chosen = db::TimeBlockNames::ALL
            .iter()
            .position(|names| *names == saved.set.names);
        names.set_selected(chosen.unwrap_or(0) as u32);
    }
    names_group.add(&names);
    names_group.set_visible(false);
    page.add(&names_group);

    let footer = adw::PreferencesGroup::new();
    let status = gtk::Label::new(None);
    status.set_xalign(0.0);
    status.set_wrap(true);
    status.add_css_class("dim-label");
    status.add_css_class("smart-album-match-count");
    let error = gtk::Label::new(None);
    error.set_xalign(0.0);
    error.set_wrap(true);
    error.add_css_class("error");
    error.set_visible(false);
    let footer_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    footer_box.append(&status);
    footer_box.append(&error);
    footer.add(&footer_box);
    page.add(&footer);
    toolbar.set_content(Some(&page));
    dialog.set_child(Some(&toolbar));

    let editor = Rc::new(Editor {
        connection,
        conditions: RefCell::new(rules.map(conditions_from_rules).unwrap_or_default()),
        list,
        status,
        error,
        accept: accept.downgrade(),
        name: name.clone(),
        time_blocks: spec.time_blocks,
        names_group,
        names: names.clone(),
        edited_set: spec.edited_set.clone(),
        pending_count: RefCell::new(None),
        asked: Cell::new(0),
    });
    if editor.conditions.borrow().is_empty() {
        editor
            .conditions
            .borrow_mut()
            .push(Condition::new(Field::Rating));
    }
    editor.render();
    editor.refresh_status_now();

    let weak = Rc::downgrade(&editor);
    add.connect_clicked(move |_| {
        let Some(editor) = weak.upgrade() else { return };
        let Some(field) = editor.unused_fields(None).first().copied() else {
            return;
        };
        editor.conditions.borrow_mut().push(Condition::new(field));
        editor.render();
        editor.schedule_status();
    });
    if let Some(name) = &name {
        let weak = Rc::downgrade(&editor);
        name.connect_changed(move |name| {
            let Some(editor) = weak.upgrade() else { return };
            let chosen = editor.names.selected();
            let labels = examples(&name.text());
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            editor.names.set_model(Some(&gtk::StringList::new(&labels)));
            editor.names.set_selected(chosen);
            // After a short pause: counting a large library takes too long
            // to do for every key.
            editor.schedule_status();
        });
    }
    {
        let weak = Rc::downgrade(&editor);
        names.connect_selected_notify(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.refresh_status_now();
            }
        });
    }
    let dialog_for_cancel = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(dialog) = dialog_for_cancel.upgrade() {
            dialog.close();
        }
    });
    let dialog_for_accept = dialog.downgrade();
    let accept_editor = editor.clone();
    accept.connect_clicked(move |_| {
        let name = accept_editor
            .name
            .as_ref()
            .map(|row| row.text().to_string())
            .unwrap_or_default();
        let result = rules_from_conditions(&accept_editor.conditions.borrow())
            .and_then(|rules| on_accept(name.trim(), &rules, accept_editor.time_block_names()));
        match result {
            Ok(()) => {
                if let Some(dialog) = dialog_for_accept.upgrade() {
                    dialog.close();
                }
            }
            Err(error) => {
                accept_editor.error.set_text(&error.to_string());
                accept_editor.error.set_visible(true);
            }
        }
    });
    dialog.present(Some(parent));
    if let Some(name) = &name {
        name.grab_focus();
    }
    dialog
}

impl Editor {
    fn unused_fields(&self, keep: Option<Field>) -> Vec<Field> {
        let conditions = self.conditions.borrow();
        rule_fields(self.time_blocks)
            .into_iter()
            .filter(|field| Some(*field) == keep || !conditions.iter().any(|c| c.field == *field))
            .collect()
    }

    fn render(self: &Rc<Self>) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        let count = self.conditions.borrow().len();
        for index in 0..count {
            let row = self.condition_row(index);
            self.list.append(&row);
        }
    }

    /// Rebuild after the current signal handler returns, so a dropdown is
    /// never removed while it is still emitting.
    fn render_later(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(editor) = weak.upgrade() {
                editor.render();
                editor.schedule_status();
            }
        });
    }

    fn condition_row(self: &Rc<Self>, index: usize) -> gtk::ListBoxRow {
        let condition = self.conditions.borrow()[index].clone();
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        content.set_margin_top(8);
        content.set_margin_bottom(8);
        content.set_margin_start(10);
        content.set_margin_end(8);

        let fields = self.unused_fields(Some(condition.field));
        let labels = fields.iter().map(|field| field.label()).collect::<Vec<_>>();
        let field_choice = gtk::DropDown::from_strings(&labels);
        field_choice.set_tooltip_text(Some("Metadata field"));
        field_choice.set_valign(gtk::Align::Center);
        if let Some(position) = fields.iter().position(|field| *field == condition.field) {
            field_choice.set_selected(position as u32);
        }
        let weak = Rc::downgrade(self);
        field_choice.connect_selected_notify(move |choice| {
            let Some(editor) = weak.upgrade() else { return };
            let Some(field) = fields.get(choice.selected() as usize).copied() else {
                return;
            };
            editor.conditions.borrow_mut()[index] = Condition::new(field);
            editor.render_later();
        });
        content.append(&field_choice);

        let ops = operators(condition.field);
        if ops.len() == 1 {
            let label = gtk::Label::new(Some(ops[0].label(condition.field)));
            label.add_css_class("dim-label");
            content.append(&label);
        } else {
            let labels = ops
                .iter()
                .map(|op| op.label(condition.field))
                .collect::<Vec<_>>();
            let op_choice = gtk::DropDown::from_strings(&labels);
            op_choice.set_tooltip_text(Some("Comparison"));
            op_choice.set_valign(gtk::Align::Center);
            if let Some(position) = ops.iter().position(|op| *op == condition.op) {
                op_choice.set_selected(position as u32);
            }
            let weak = Rc::downgrade(self);
            op_choice.connect_selected_notify(move |choice| {
                let Some(editor) = weak.upgrade() else { return };
                if let Some(op) = ops.get(choice.selected() as usize) {
                    editor.conditions.borrow_mut()[index].set_op(*op);
                    editor.render_later();
                }
            });
            content.append(&op_choice);
        }

        let value = if condition.op.ranged() {
            self.range_widget(index, &condition)
        } else {
            self.values_widget(index, &condition)
        };
        value.set_hexpand(true);
        content.append(&value);

        let remove = gtk::Button::from_icon_name("list-remove-symbolic");
        remove.add_css_class("flat");
        remove.add_css_class("circular");
        remove.set_valign(gtk::Align::Center);
        remove.set_tooltip_text(Some("Remove condition"));
        remove.update_property(&[gtk::accessible::Property::Label("Remove condition")]);
        let weak = Rc::downgrade(self);
        remove.connect_clicked(move |_| {
            let Some(editor) = weak.upgrade() else { return };
            editor.conditions.borrow_mut().remove(index);
            editor.render_later();
        });
        content.append(&remove);

        let row = gtk::ListBoxRow::new();
        row.set_activatable(false);
        row.set_child(Some(&content));
        row
    }

    fn range_widget(self: &Rc<Self>, index: usize, condition: &Condition) -> gtk::Widget {
        let placeholder = match condition.field {
            Field::CaptureDate => "YYYY-MM-DD",
            Field::CaptureTime => "HH:MM",
            Field::Shutter => "Seconds",
            _ => "Value",
        };
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let entry = |min: bool| {
            let entry = gtk::Entry::new();
            entry.set_placeholder_text(Some(placeholder));
            entry.set_width_chars(10);
            entry.set_hexpand(true);
            entry.set_text(if min { &condition.min } else { &condition.max });
            let weak = Rc::downgrade(self);
            entry.connect_changed(move |entry| {
                let Some(editor) = weak.upgrade() else { return };
                let text = entry.text().to_string();
                let mut conditions = editor.conditions.borrow_mut();
                if min {
                    conditions[index].min = text;
                } else {
                    conditions[index].max = text;
                }
                drop(conditions);
                editor.schedule_status();
            });
            entry
        };
        match condition.op {
            RuleOp::Between => {
                content.append(&entry(true));
                content.append(&gtk::Label::new(Some("and")));
                content.append(&entry(false));
            }
            RuleOp::AtLeast => content.append(&entry(true)),
            _ => content.append(&entry(false)),
        }
        content.upcast()
    }

    fn values_widget(self: &Rc<Self>, index: usize, condition: &Condition) -> gtk::Widget {
        let button = gtk::MenuButton::new();
        button.add_css_class("smart-album-values");
        button.set_valign(gtk::Align::Center);
        button.set_label(&values_summary(condition));
        let weak = Rc::downgrade(self);
        let field = condition.field;
        button.set_create_popup_func(move |button| {
            let Some(editor) = weak.upgrade() else { return };
            button.set_popover(Some(&editor.values_popover(index, field, button)));
        });
        button.upcast()
    }

    fn values_popover(
        self: &Rc<Self>,
        index: usize,
        field: Field,
        button: &gtk::MenuButton,
    ) -> gtk::Popover {
        const SHOWN: usize = 300;
        let block = self.conditions.borrow()[index].op.block_minutes();
        let mut choices = match block {
            Some(minutes) => filters::time_block_facets(&self.connection.borrow(), minutes),
            None => filters::facets(
                &self.connection.borrow(),
                &db::BrowseScope::default(),
                field,
            ),
        }
        .unwrap_or_default()
        .into_iter()
        // Photos without a date have no year or month to make an album of.
        .filter(|facet| !field.makes_albums() || facet.value != filters::MISSING)
        .map(|facet| (facet.value, Some(facet.count)))
        .collect::<Vec<_>>();
        // Saved values the library no longer has stay visible and removable.
        for value in &self.conditions.borrow()[index].values {
            if !choices.iter().any(|(choice, _)| choice == value) {
                choices.push((value.clone(), None));
            }
        }
        let choices = Rc::new(choices);
        let popover = gtk::Popover::new();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.set_margin_top(6);
        content.set_margin_bottom(6);
        content.set_margin_start(6);
        content.set_margin_end(6);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some(&format!("Search {}", field.label().to_lowercase())));
        content.append(&search);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_propagate_natural_width(true);
        scroll.set_max_content_height(320);
        scroll.set_min_content_width(240);
        scroll.set_child(Some(&list));
        content.append(&scroll);
        let more = gtk::Label::new(Some("Refine the search to see more values."));
        more.add_css_class("dim-label");
        more.add_css_class("caption");
        content.append(&more);
        popover.set_child(Some(&content));

        let populate: Rc<dyn Fn(&str)> = {
            let editor = Rc::downgrade(self);
            let list = list.clone();
            let more = more.clone();
            let choices = choices.clone();
            let button = button.downgrade();
            Rc::new(move |query: &str| {
                let Some(editor) = editor.upgrade() else {
                    return;
                };
                while let Some(child) = list.first_child() {
                    list.remove(&child);
                }
                let query = query.trim().to_lowercase();
                let selected = editor.conditions.borrow()[index].values.clone();
                let matching = choices
                    .iter()
                    .filter(|(value, _)| {
                        query.is_empty() || field.display(value).to_lowercase().contains(&query)
                    })
                    .collect::<Vec<_>>();
                more.set_visible(matching.len() > SHOWN);
                if matching.is_empty() {
                    let empty = gtk::Label::new(Some("No values"));
                    empty.add_css_class("dim-label");
                    list.append(&empty);
                }
                for (value, count) in matching.into_iter().take(SHOWN) {
                    let label = match count {
                        Some(count) => format!("{} ({count})", field.display(value)),
                        None => field.display(value),
                    };
                    let check = gtk::CheckButton::with_label(&label);
                    check.set_active(selected.contains(value));
                    let weak = Rc::downgrade(&editor);
                    let value = value.clone();
                    let button = button.clone();
                    check.connect_toggled(move |check| {
                        let Some(editor) = weak.upgrade() else { return };
                        let summary = {
                            let mut conditions = editor.conditions.borrow_mut();
                            let condition = &mut conditions[index];
                            condition.values.retain(|v| v != &value);
                            if check.is_active() {
                                condition.values.push(value.clone());
                            }
                            values_summary(condition)
                        };
                        if let Some(button) = button.upgrade() {
                            button.set_label(&summary);
                        }
                        editor.schedule_status();
                    });
                    list.append(&check);
                }
            })
        };
        populate("");
        if field.makes_albums() {
            // Every block, year or month photos were taken in, one album each.
            let all = gtk::CheckButton::with_label(match field {
                Field::YearAlbums => "All years",
                Field::MonthAlbums => "All months",
                _ => "All times",
            });
            all.add_css_class("smart-album-all-values");
            let every: Vec<String> = choices
                .iter()
                .filter(|(_, count)| count.is_some())
                .map(|(value, _)| value.clone())
                .collect();
            all.set_active(
                !every.is_empty()
                    && every
                        .iter()
                        .all(|value| self.conditions.borrow()[index].values.contains(value)),
            );
            let editor = Rc::downgrade(self);
            let button = button.downgrade();
            let query = search.clone();
            let populate = populate.clone();
            all.connect_toggled(move |all| {
                let Some(editor) = editor.upgrade() else {
                    return;
                };
                let summary = {
                    let mut conditions = editor.conditions.borrow_mut();
                    let condition = &mut conditions[index];
                    condition.values = if all.is_active() {
                        every.clone()
                    } else {
                        Vec::new()
                    };
                    values_summary(condition)
                };
                if let Some(button) = button.upgrade() {
                    button.set_label(&summary);
                }
                populate(&query.text());
                editor.schedule_status();
            });
            content.insert_child_after(&all, Some(&search));
        }
        search.connect_search_changed(move |search| populate(&search.text()));
        popover
    }

    fn schedule_status(self: &Rc<Self>) {
        self.ask_again();
        if let Some(source) = self.pending_count.borrow_mut().take() {
            source.remove();
        }
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(Duration::from_millis(180), move || {
            if let Some(editor) = weak.upgrade() {
                editor.pending_count.borrow_mut().take();
                editor.refresh_status_now();
            }
        });
        self.pending_count.replace(Some(source));
    }

    fn time_block_names(&self) -> db::TimeBlockNames {
        db::TimeBlockNames::ALL
            .get(self.names.selected() as usize)
            .copied()
            .unwrap_or(db::TimeBlockNames::Time)
    }

    /// Validate the conditions, then ask a worker how many photos they match
    /// and what saving does ([`preview`]).
    fn refresh_status_now(self: &Rc<Self>) {
        self.ask_again();
        self.error.set_visible(false);
        self.names_group.set_visible(
            self.time_blocks
                && self
                    .conditions
                    .borrow()
                    .iter()
                    .any(|condition| condition.field == Field::TimeBlocks),
        );
        let several = self
            .conditions
            .borrow()
            .iter()
            .any(|condition| condition.field.makes_albums());
        if let Some(row) = &self.name {
            // Several albums can be named by their dates alone.
            row.set_title(if several {
                "Album name (optional)"
            } else {
                "Album name"
            });
        }
        let rules = match rules_from_conditions(&self.conditions.borrow()) {
            Ok(rules) => rules,
            Err(error) => {
                self.show_preview(Preview::refused(error.to_string()));
                return;
            }
        };
        let question = Question {
            rules,
            name: self.name.as_ref().map(|row| row.text().to_string()),
            names: self.time_block_names(),
            edited_set: self.edited_set.clone(),
        };
        let path = db::connection_path(&self.connection.borrow());
        let Ok(path) = path else {
            // No file behind the connection (tests): answered in place.
            let answer = preview(&self.connection.borrow(), &question);
            self.show_preview(answer);
            return;
        };
        if self.status.text().is_empty() {
            self.status.set_text("Counting photos…");
        }
        let asked = self.asked.get();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let answer = db::open_existing(&path)
                .map(|connection| preview(&connection, &question))
                .unwrap_or_else(|error| Preview::refused(error.to_string()));
            let _ = sender.send(answer);
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(25), move || {
            let Some(editor) = weak.upgrade().filter(|editor| editor.asked.get() == asked) else {
                return glib::ControlFlow::Break;
            };
            match receiver.try_recv() {
                Ok(answer) => editor.show_preview(answer),
                Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(_) => {}
            }
            glib::ControlFlow::Break
        });
    }

    /// The conditions, name or naming changed: older answers no longer count.
    /// Saving an edited set can delete albums, so it waits for the answer
    /// that says which; a new album's Create checks everything itself.
    fn ask_again(&self) {
        self.asked.set(self.asked.get().wrapping_add(1));
        if self.edited_set.is_some() {
            self.set_accept_sensitive(false);
        }
    }

    fn show_preview(&self, preview: Preview) {
        self.status.set_text(&preview.text);
        self.set_accept_sensitive(preview.accept);
    }

    fn set_accept_sensitive(&self, sensitive: bool) {
        if let Some(accept) = self.accept.upgrade() {
            accept.set_sensitive(sensitive);
        }
    }
}

/// What the rules dialog wants to know while it is edited.
struct Question {
    rules: AlbumRules,
    /// `None` when the dialog has no name field.
    name: Option<String>,
    names: db::TimeBlockNames,
    edited_set: Option<Arc<db::SavedAlbumSet>>,
}

/// The line under the conditions, and whether they can be saved.
#[derive(Debug, PartialEq, Eq)]
struct Preview {
    text: String,
    accept: bool,
}

impl Preview {
    fn refused(text: String) -> Self {
        Self {
            text,
            accept: false,
        }
    }
}

/// How many photos the rules match and which albums saving makes, changes or
/// deletes. Reads the whole library: call it off the GTK thread.
fn preview(connection: &Connection, question: &Question) -> Preview {
    let rules = &question.rules;
    let name = question.name.as_deref().unwrap_or_default();
    let photos = match filters::count_matching(connection, &rules.to_scope()) {
        Ok(1) => "1 matching photo".to_string(),
        Ok(count) => format!("{count} matching photos"),
        Err(_) => String::new(),
    };
    if let Some(saved) = &question.edited_set {
        let set = db::AlbumSet {
            name: name.to_owned(),
            rules: rules.clone(),
            names: question.names,
        };
        return match db::plan_album_set_change(connection, saved, &set) {
            Ok(change) => Preview {
                text: format!("{photos}. {}", set_change_text(&change)),
                accept: true,
            },
            Err(error) => Preview::refused(error.to_string()),
        };
    }
    let has = |field| rules.categories.contains_key(&field);
    let kind = if has(Field::MonthAlbums) {
        "monthly"
    } else if has(Field::YearAlbums) {
        "yearly"
    } else {
        "time"
    };
    let albums = match db::plan_albums(connection, name, rules, question.names) {
        Ok(None) => {
            let named = question.name.is_none() || !name.trim().is_empty();
            return Preview {
                text: if named {
                    photos
                } else {
                    format!("{photos}. Enter an album name.")
                },
                accept: named,
            };
        }
        Ok(Some(albums)) => albums,
        Err(error) => return Preview::refused(error.to_string()),
    };
    if albums.is_empty() {
        return Preview::refused(if kind == "time" {
            format!("{photos}, none with a capture time")
        } else {
            photos
        });
    }
    let new: Vec<_> = albums.iter().filter(|album| !album.exists).collect();
    let existing = albums.len() - new.len();
    let mut text = match new.as_slice() {
        [] => "These albums already exist.".to_string(),
        [only] => format!("{photos} in 1 {kind} album: “{}”", only.name),
        [first, ..] => format!(
            "{photos} in {} {kind} albums, such as “{}”",
            new.len(),
            first.name
        ),
    };
    if existing > 0 && !new.is_empty() {
        text.push_str(&format!(
            ". {existing} already exist{} and will be left alone.",
            if existing == 1 { "s" } else { "" }
        ));
    }
    Preview {
        text,
        accept: !new.is_empty(),
    }
}

/// What saving an edited rule does to its albums, e.g. "Changes 23 albums,
/// such as “Xmas 2002”. Adds 1. Deletes 1: “7 2001”."
fn set_change_text(change: &db::AlbumSetChange) -> String {
    let albums = |count: usize| format!("{count} album{}", if count == 1 { "" } else { "s" });
    let mut parts = Vec::new();
    if let Some(first) = change.keep.first() {
        parts.push(format!(
            "Changes {}, such as “{}”.",
            albums(change.keep.len()),
            first.name
        ));
    }
    if let Some(first) = change.add.first() {
        parts.push(format!(
            "Adds {}, such as “{}”.",
            albums(change.add.len()),
            first.name
        ));
    }
    if let Some((_, first)) = change.remove.first() {
        parts.push(format!(
            "Deletes {}, such as “{first}”; the photos stay.",
            albums(change.remove.len())
        ));
    }
    parts.join(" ")
}

/// A combo row's popup list that shows each choice in full (the default
/// one cuts long choices off), with a check on the current one.
fn untruncated_choices(row: &adw::ComboRow) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let checks: Rc<RefCell<Vec<(u32, gtk::Image)>>> = Rc::default();
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        content.append(&label);
        content.append(&gtk::Image::from_icon_name("object-select-symbolic"));
        item.set_child(Some(&content));
    });
    {
        let row = row.downgrade();
        let checks = checks.clone();
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(content) = item.child() else { return };
            let (Some(label), Some(check)) = (
                content.first_child().and_downcast::<gtk::Label>(),
                content.last_child().and_downcast::<gtk::Image>(),
            ) else {
                return;
            };
            if let Some(text) = item.item().and_downcast::<gtk::StringObject>() {
                label.set_text(&text.string());
            }
            let position = item.position();
            let selected = row.upgrade().map(|row| row.selected());
            check.set_opacity(if selected == Some(position) { 1.0 } else { 0.0 });
            let mut checks = checks.borrow_mut();
            checks.retain(|(_, image)| image != &check);
            checks.push((position, check));
        });
    }
    row.connect_selected_notify(move |row| {
        for (position, check) in checks.borrow().iter() {
            check.set_opacity(if *position == row.selected() {
                1.0
            } else {
                0.0
            });
        }
    });
    factory
}

fn values_summary(condition: &Condition) -> String {
    match condition.values.as_slice() {
        [] => "Choose…".to_string(),
        [value] => condition.field.display(value),
        values => format!("{} selected", values.len()),
    }
}

/// Edit a Smart Album's rules in place: its id, name, cover and presentation
/// settings are kept. For one of several albums made together, edit the rule
/// that made them, for all of them. Unreadable saved rules open as a fresh set to replace.
pub fn present_edit_rules(
    parent: &gtk::Widget,
    connection: Rc<RefCell<Connection>>,
    album: &Album,
    on_changed: Rc<dyn Fn()>,
) {
    let set = db::saved_album_set(&connection.borrow(), album.id)
        .ok()
        .flatten();
    if let Some(saved) = set.map(Arc::new) {
        let rules = saved.set.rules.clone();
        present_rules_dialog(
            parent,
            connection.clone(),
            RulesDialogSpec {
                title: "Edit Rules".into(),
                subtitle: None,
                name: Some(saved.set.name.clone()),
                accept_label: "Save",
                notice: Some(match saved.albums.len() {
                    1 => "This rule makes one album for each chosen value".into(),
                    count => format!("Changes all {count} albums made with this rule"),
                }),
                time_blocks: true,
                edited_set: Some(saved.clone()),
            },
            Some(&rules),
            Rc::new(move |name, rules, names| {
                let set = db::AlbumSet {
                    name: name.to_owned(),
                    rules: rules.clone(),
                    names,
                };
                db::change_album_set(&connection.borrow(), &saved, &set)?;
                on_changed();
                Ok(())
            }),
        );
        return;
    }
    let (rules, notice) = match db::album_rules(&connection.borrow(), album.id) {
        Ok(rules) => (rules, None),
        Err(_) => (
            None,
            Some("The saved rules could not be read. Choose new conditions.".to_string()),
        ),
    };
    let album_id = album.id;
    let save_connection = connection.clone();
    present_rules_dialog(
        parent,
        connection,
        RulesDialogSpec {
            title: "Edit Rules".into(),
            subtitle: Some(album.name.clone()),
            name: None,
            accept_label: "Save",
            notice,
            time_blocks: false,
            edited_set: None,
        },
        rules.as_ref(),
        Rc::new(move |_, rules, _| {
            db::set_album_rules(&save_connection.borrow(), album_id, rules)?;
            on_changed();
            Ok(())
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(field: Field, values: &[&str]) -> Condition {
        Condition {
            values: values.iter().map(|v| v.to_string()).collect(),
            ..Condition::new(field)
        }
    }

    #[test]
    fn operators_are_only_those_the_field_supports() {
        assert_eq!(operators(Field::Camera), &[RuleOp::AnyOf]);
        assert_eq!(operators(Field::Tags), &[RuleOp::AnyOf]);
        assert_eq!(operators(Field::Iso).len(), 4);
        assert_eq!(operators(Field::CaptureDate).len(), 4);
        assert_eq!(RuleOp::AnyOf.label(Field::Favorite), "is");
        assert_eq!(RuleOp::AtLeast.label(Field::CaptureDate), "on or after");
        assert!(!rule_fields(true).contains(&Field::Files));
        // Month and year are Smart Album conditions, not panel filters.
        assert!(rule_fields(false).contains(&Field::CaptureMonth));
        assert!(!Field::ALL.contains(&Field::CaptureMonth));
        // Time blocks only where new albums are made; hour blocks first.
        assert!(!rule_fields(false).contains(&Field::TimeBlocks));
        assert!(rule_fields(true).contains(&Field::TimeBlocks));
        assert!(!rule_fields(false).contains(&Field::YearAlbums));
        assert!(rule_fields(true).contains(&Field::YearAlbums));
        assert_eq!(
            Condition::new(Field::TimeBlocks).op.block_minutes(),
            Some(60)
        );
        let mut half = Condition::new(Field::TimeBlocks);
        half.set_op(RuleOp::EveryHalfHour);
        half.values = vec!["09:30-09:59".into()];
        let rules = rules_from_conditions(&[half.clone()]);
        // Rules round trip keeps the 30 minute length; switching clears.
        let back = conditions_from_rules(&rules.unwrap());
        assert_eq!(back[0].op, RuleOp::EveryHalfHour);
        half.set_op(RuleOp::EveryHour);
        assert!(half.values.is_empty());
    }

    #[test]
    fn conditions_round_trip_through_saved_rules() {
        let mut iso = Condition::new(Field::Iso);
        iso.set_op(RuleOp::Between);
        iso.min = "100".into();
        iso.max = "800".into();
        let mut date = Condition::new(Field::CaptureDate);
        date.set_op(RuleOp::AtLeast);
        date.min = "2024-01-01".into();
        let conditions = vec![
            values(Field::Camera, &["nikon z 5", "canon r5"]),
            values(Field::Favorite, &["1"]),
            iso,
            date,
        ];
        let rules = rules_from_conditions(&conditions).unwrap();
        assert_eq!(rules.categories[&Field::Iso].min.as_deref(), Some("100"));
        assert!(rules.rating.is_empty());
        let mut sorted = conditions.clone();
        sorted.sort_by_key(|condition| condition.field);
        assert_eq!(conditions_from_rules(&rules), sorted);
    }

    #[test]
    fn captured_rating_becomes_an_editable_rating_condition() {
        let rules = AlbumRules {
            rating: "stars".into(),
            ..Default::default()
        };
        let conditions = conditions_from_rules(&rules);
        assert_eq!(
            conditions,
            vec![values(Field::Rating, &["1", "2", "3", "4", "5"])]
        );
        // Saving it again matches the same photos through the Rating field.
        let saved = rules_from_conditions(&conditions).unwrap();
        assert!(saved.rating.is_empty());
        assert_eq!(saved.categories[&Field::Rating].values.len(), 5);

        let mut both = AlbumRules {
            rating: "stars".into(),
            ..Default::default()
        };
        both.categories.insert(
            Field::Rating,
            Selection {
                values: vec!["0".into(), "4".into()],
                ..Default::default()
            },
        );
        assert_eq!(
            conditions_from_rules(&both),
            vec![values(Field::Rating, &["4"])]
        );
    }

    #[test]
    fn incomplete_or_duplicate_conditions_are_rejected() {
        assert!(rules_from_conditions(&[]).is_err());
        assert!(rules_from_conditions(&[Condition::new(Field::Camera)]).is_err());
        let mut between = Condition::new(Field::Iso);
        between.set_op(RuleOp::Between);
        between.min = "100".into();
        assert!(rules_from_conditions(&[between.clone()]).is_err());
        between.max = "50".into();
        assert!(rules_from_conditions(&[between]).is_err());
        let mut date = Condition::new(Field::CaptureDate);
        date.set_op(RuleOp::AtMost);
        date.max = "2024-02-30".into();
        assert!(rules_from_conditions(&[date]).is_err());
        let camera = values(Field::Camera, &["a"]);
        assert!(rules_from_conditions(&[camera.clone(), camera]).is_err());
    }

    #[test]
    fn changing_operator_drops_what_it_cannot_show() {
        let mut condition = values(Field::Iso, &["100"]);
        condition.set_op(RuleOp::AtMost);
        assert!(condition.values.is_empty());
        condition.min = "1".into();
        condition.max = "200".into();
        condition.set_op(RuleOp::AtLeast);
        assert!(condition.max.is_empty());
        condition.set_op(RuleOp::AnyOf);
        assert!(condition.min.is_empty());
    }

    fn descendants<T: IsA<gtk::Widget>>(root: &gtk::Widget, out: &mut Vec<T>) {
        let mut child = root.first_child();
        while let Some(widget) = child {
            if let Ok(found) = widget.clone().downcast::<T>() {
                out.push(found);
            }
            descendants(&widget, out);
            child = widget.next_sibling();
        }
    }

    fn settle() {
        let context = glib::MainContext::default();
        let until = std::time::Instant::now() + Duration::from_millis(400);
        while std::time::Instant::now() < until {
            context.iteration(false);
        }
    }

    /// The preview comes from a worker (a library on disk), and closing the
    /// dialog lets go of it and of what its Save holds.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_closed_rules_dialog_is_freed_after_its_preview() {
        adw::init().unwrap();
        let directory =
            std::env::temp_dir().join(format!("pic-rules-dialog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let connection = db::open(&directory.join("library.db")).unwrap();
        connection
            .execute_batch("INSERT INTO photos(path,rating) VALUES ('/a.jpg',5),('/b.jpg',0)")
            .unwrap();
        let window = adw::ApplicationWindow::builder()
            .default_width(900)
            .default_height(700)
            .build();
        window.present();
        let held = Rc::new(());
        let still_held = Rc::downgrade(&held);
        let dialog = present_rules_dialog(
            window.upcast_ref(),
            Rc::new(RefCell::new(connection)),
            RulesDialogSpec {
                title: "New Smart Album".into(),
                subtitle: None,
                name: Some("Best".into()),
                accept_label: "Create",
                notice: None,
                time_blocks: true,
                edited_set: None,
            },
            Some(&AlbumRules {
                rating: "5".into(),
                ..Default::default()
            }),
            Rc::new(move |_, _, _| {
                let _held = &held;
                Ok(())
            }),
        );
        let status = {
            let mut labels = Vec::<gtk::Label>::new();
            descendants(dialog.upcast_ref(), &mut labels);
            labels
                .into_iter()
                .find(|label| label.has_css_class("smart-album-match-count"))
                .unwrap()
        };
        let wait = |done: &dyn Fn() -> bool| {
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while !done() && std::time::Instant::now() < until {
                glib::MainContext::default().iteration(false);
            }
            done()
        };
        assert_eq!(status.text(), "Counting photos…");
        assert!(
            wait(&|| status.text() == "1 matching photo"),
            "{}",
            status.text()
        );
        dialog.force_close();
        let dialog = {
            let weak = dialog.downgrade();
            drop((dialog, status));
            weak
        };
        assert!(
            wait(&|| dialog.upgrade().is_none() && still_held.upgrade().is_none()),
            "the closed dialog is kept"
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn rules_dialog_reviews_counts_and_saves_conditions() {
        adw::init().unwrap();
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO photos(id,path,rating) VALUES (1,'/a.jpg',5),(2,'/b.jpg',3),(3,'/c.jpg',0);",
            )
            .unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let window = adw::ApplicationWindow::builder()
            .default_width(900)
            .default_height(700)
            .build();
        window.present();
        let saved: Rc<RefCell<Option<(String, AlbumRules)>>> = Rc::default();
        let saved_in = saved.clone();
        let dialog = present_rules_dialog(
            window.upcast_ref(),
            connection,
            RulesDialogSpec {
                title: "Save as Smart Album".into(),
                subtitle: None,
                name: Some("Rated".into()),
                accept_label: "Save",
                notice: Some("Online, offline and corrupt photo filters cannot be saved.".into()),
                time_blocks: false,
                edited_set: None,
            },
            Some(&AlbumRules {
                rating: "stars".into(),
                ..Default::default()
            }),
            Rc::new(move |name, rules, _| {
                saved_in.replace(Some((name.to_string(), rules.clone())));
                Ok(())
            }),
        );
        settle();
        let root: gtk::Widget = dialog.clone().upcast();
        let mut labels = Vec::<gtk::Label>::new();
        descendants(&root, &mut labels);
        let status = labels
            .iter()
            .find(|label| label.has_css_class("smart-album-match-count"))
            .unwrap();
        assert_eq!(status.text(), "2 matching photos");
        let mut banners = Vec::<adw::Banner>::new();
        descendants(&root, &mut banners);
        assert!(banners[0].is_revealed());
        let mut buttons = Vec::<gtk::Button>::new();
        descendants(&root, &mut buttons);
        let remove = buttons
            .iter()
            .find(|button| button.tooltip_text().as_deref() == Some("Remove condition"))
            .unwrap();
        let save = buttons
            .iter()
            .find(|button| button.label().as_deref() == Some("Save"))
            .unwrap()
            .clone();
        assert!(save.is_sensitive());

        // Removing the only condition leaves nothing to save.
        remove.emit_clicked();
        settle();
        assert!(!save.is_sensitive());
        let add = buttons
            .iter()
            .find(|button| button.has_css_class("smart-album-add-condition"))
            .unwrap();
        add.emit_clicked();
        settle();
        // A new condition takes the first free field; switch it to Rating.
        let mut drops = Vec::<gtk::DropDown>::new();
        descendants(&root, &mut drops);
        let field = drops
            .iter()
            .find(|drop| drop.tooltip_text().as_deref() == Some("Metadata field"))
            .unwrap();
        let rating = rule_fields(false)
            .iter()
            .position(|f| *f == Field::Rating)
            .unwrap();
        field.set_selected(rating as u32);
        settle();
        let mut menus = Vec::<gtk::MenuButton>::new();
        descendants(&root, &mut menus);
        let values = menus
            .iter()
            .find(|menu| menu.has_css_class("smart-album-values"))
            .unwrap();
        values.popup();
        settle();
        let popover = values.popover().unwrap();
        let mut checks = Vec::<gtk::CheckButton>::new();
        descendants(popover.upcast_ref(), &mut checks);
        let five = checks
            .iter()
            .find(|check| check.label().as_deref() == Some("5 stars (1)"))
            .unwrap();
        five.set_active(true);
        values.popdown();
        settle();
        assert_eq!(status.text(), "1 matching photo");
        assert!(save.is_sensitive());
        save.emit_clicked();
        settle();
        let (name, rules) = saved.borrow().clone().unwrap();
        assert_eq!(name, "Rated");
        assert_eq!(
            rules.categories[&Field::Rating].values,
            vec!["5".to_string()]
        );
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn rules_dialog_time_blocks_choose_all_times() {
        adw::init().unwrap();
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO photos(id,path,rating) VALUES (1,'/a.jpg',5),(2,'/b.jpg',5),(3,'/c.jpg',5);
                 INSERT INTO photo_metadata(photo_id,captured_at) VALUES
                    (1,'2026-12-13 09-05-00'),(2,'2026-12-13 09-40-00'),(3,'2026-12-13 10-10-00');",
            )
            .unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let window = adw::ApplicationWindow::builder()
            .default_width(900)
            .default_height(700)
            .build();
        window.present();
        let saved: Rc<RefCell<Option<(String, AlbumRules, db::TimeBlockNames)>>> = Rc::default();
        let saved_in = saved.clone();
        let mut start = AlbumRules::default();
        start
            .categories
            .insert(Field::TimeBlocks, Selection::default());
        let dialog = present_rules_dialog(
            window.upcast_ref(),
            connection,
            RulesDialogSpec {
                title: "New Smart Album".into(),
                subtitle: None,
                name: Some("7".into()),
                accept_label: "Create",
                notice: None,
                time_blocks: true,
                edited_set: None,
            },
            Some(&start),
            Rc::new(move |name, rules, names| {
                saved_in.replace(Some((name.to_string(), rules.clone(), names)));
                Ok(())
            }),
        );
        settle();
        let root: gtk::Widget = dialog.clone().upcast();
        let mut labels = Vec::<gtk::Label>::new();
        descendants(&root, &mut labels);
        let status = labels
            .iter()
            .find(|label| label.has_css_class("smart-album-match-count"))
            .unwrap()
            .clone();
        assert_eq!(status.text(), "Choose at least one Time blocks value");

        // Every hour: All times picks both hours photos were taken in.
        let mut menus = Vec::<gtk::MenuButton>::new();
        descendants(&root, &mut menus);
        let choose = menus
            .iter()
            .find(|menu| menu.has_css_class("smart-album-values"))
            .unwrap()
            .clone();
        choose.popup();
        settle();
        let popover: gtk::Widget = choose.popover().unwrap().upcast();
        let mut checks = Vec::<gtk::CheckButton>::new();
        descendants(&popover, &mut checks);
        let names: Vec<_> = checks
            .iter()
            .filter_map(|c| c.label())
            .map(|l| l.to_string())
            .collect();
        assert_eq!(
            names,
            ["All times", "09:00 – 09:59 (2)", "10:00 – 10:59 (1)"]
        );
        checks[0].set_active(true);
        settle();
        assert_eq!(
            status.text(),
            "3 matching photos in 2 time albums, such as “09:00–10:00”"
        );
        choose.popdown();

        // Album names: ddmmyy and time.
        let mut rows = Vec::<adw::ComboRow>::new();
        descendants(&root, &mut rows);
        let names = rows
            .iter()
            .find(|row| row.has_css_class("smart-album-time-block-names"))
            .unwrap();
        assert!(names.is_visible());
        names.set_selected(1);
        settle();
        assert_eq!(
            status.text(),
            "3 matching photos in 2 time albums, such as “131226 - 09:00–10:00”"
        );

        // The name from the first step can still be changed; the chosen way
        // of naming stays.
        names.set_selected(2);
        let mut entries = Vec::<adw::EntryRow>::new();
        descendants(&root, &mut entries);
        assert_eq!(entries[0].text(), "7");
        // Several albums need no name; their dates name them.
        entries[0].set_text("");
        settle();
        assert_eq!(entries[0].title(), "Album name (optional)");
        assert_eq!(
            status.text(),
            "3 matching photos in 2 time albums, such as “09:00–10:00”"
        );
        entries[0].set_text("Race");
        settle();
        assert_eq!(names.selected(), 2);
        assert_eq!(
            status.text(),
            "3 matching photos in 2 time albums, such as “Race 09:00–10:00”"
        );

        let mut buttons = Vec::<gtk::Button>::new();
        descendants(&root, &mut buttons);
        buttons
            .iter()
            .find(|button| button.label().as_deref() == Some("Create"))
            .unwrap()
            .emit_clicked();
        settle();
        let (name, rules, names) = saved.borrow().clone().unwrap();
        assert_eq!(name, "Race");
        assert_eq!(names, db::TimeBlockNames::NameTime);
        assert_eq!(
            rules.categories[&Field::TimeBlocks].values,
            ["09:00-09:59", "10:00-10:59"]
        );
    }
}
