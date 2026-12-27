const ACTIVITY_REFRESH_THROTTLE: Duration = Duration::from_millis(150);
const INDICATOR_SIZE: i32 = 34;
const ICON_SIZE: i32 = 16;
const ACTIVITY_POPOVER_WIDTH: i32 = 320;
const ACTIVITY_POPOVER_CONTENT_WIDTH: i32 = ACTIVITY_POPOVER_WIDTH - 16;
const ACTIVITY_POPOVER_LIST_WIDTH: i32 = ACTIVITY_POPOVER_CONTENT_WIDTH - 24;
const ACTIVITY_POPOVER_MAX_HEIGHT: i32 = 420;

/// One permanent notification indicator and its library-scoped activity
/// popover: the GTK adapter of `activity::ActivityState`. Producers record
/// through `activity()`; this type only draws and routes clicks.
pub struct OperationProgressUi {
    slot: gtk::Revealer,
    root: gtk::Box,
    button: gtk::MenuButton,
    icon: gtk::Image,
    spinner: gtk::Spinner,
    unread_badge: gtk::Label,
    /// A new PIC release whose notice has not been seen or closed.
    update_dot: gtk::Box,
    /// The same notice in words, beside the bell; opens the popover.
    update_text: gtk::Button,
    activity: Rc<activity::ActivityState>,
    activity_popover: gtk::Popover,
    activity_list: gtk::Box,
    failure_actions: Rc<failure_actions::FailureActions>,
    activity_load_generation: Cell<u64>,
    activity_refresh_pending: Rc<Cell<bool>>,
    activity_rebuild_pending: Rc<Cell<bool>>,
    /// Collecting saved report summaries while a report is being saved.
    report_poll: Cell<bool>,
    activity_hovered: Cell<bool>,
    activity_refresh_deferred: Cell<bool>,
    history_mode: Cell<bool>,
    /// Starts "Make all thumbnails" again, for Continue.
    continue_thumbnails: RefCell<Option<Rc<dyn Fn()>>>,
}

impl OperationProgressUi {
    pub fn new() -> Rc<Self> {
        let slot = gtk::Revealer::new();
        slot.set_transition_duration(0);
        slot.set_valign(gtk::Align::Center);
        slot.set_reveal_child(true);

        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.set_size_request(INDICATOR_SIZE, INDICATOR_SIZE);
        root.set_valign(gtk::Align::Center);
        root.set_halign(gtk::Align::Center);
        let button = gtk::MenuButton::new();
        button.set_size_request(INDICATOR_SIZE, INDICATOR_SIZE);
        button.set_tooltip_text(Some("Activity"));
        button.set_hexpand(false);
        button.set_vexpand(false);
        button.add_css_class("flat");
        let icon = gtk::Image::from_icon_name("preferences-system-notifications-symbolic");
        icon.set_pixel_size(ICON_SIZE);
        let spinner = gtk::Spinner::new();
        spinner.set_size_request(ICON_SIZE, ICON_SIZE);
        spinner.set_spinning(false);
        spinner.set_visible(false);
        let unread_badge = gtk::Label::new(None);
        unread_badge.add_css_class("caption");
        unread_badge.set_halign(gtk::Align::End);
        unread_badge.set_valign(gtk::Align::Start);
        unread_badge.set_margin_top(1);
        unread_badge.set_margin_end(1);
        unread_badge.set_visible(false);
        let update_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        update_dot.add_css_class("activity-update-dot");
        update_dot.set_halign(gtk::Align::End);
        update_dot.set_valign(gtk::Align::Start);
        update_dot.set_can_target(false);
        update_dot.set_visible(false);
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&icon));
        overlay.add_overlay(&update_dot);
        overlay.add_overlay(&spinner);
        overlay.add_overlay(&unread_badge);
        button.set_child(Some(&overlay));
        let update_label = gtk::Label::new(Some("Update available"));
        // Gives way before Search does when the header is tight.
        update_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        update_label.set_width_chars(6);
        let update_text = gtk::Button::new();
        update_text.set_child(Some(&update_label));
        update_text.add_css_class("activity-update-text");
        update_text.set_valign(gtk::Align::Center);
        update_text.set_visible(false);
        let bell = button.downgrade();
        update_text.connect_clicked(move |_| {
            if let Some(bell) = bell.upgrade() {
                bell.popup();
            }
        });
        root.append(&update_text);
        root.append(&button);

        let activity_popover = gtk::Popover::new();
        activity_popover.set_has_arrow(true);
        activity_popover.add_css_class("activity-popover");
        let activity_list = gtk::Box::new(gtk::Orientation::Vertical, 6);
        activity_list.set_margin_top(6);
        activity_list.set_margin_bottom(8);
        activity_list.set_margin_start(12);
        activity_list.set_margin_end(12);
        activity_list.set_size_request(ACTIVITY_POPOVER_LIST_WIDTH, -1);
        let activity_scroll = gtk::ScrolledWindow::new();
        activity_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        activity_scroll.set_min_content_width(ACTIVITY_POPOVER_CONTENT_WIDTH);
        activity_scroll.set_max_content_width(ACTIVITY_POPOVER_CONTENT_WIDTH);
        activity_scroll.set_max_content_height(ACTIVITY_POPOVER_MAX_HEIGHT);
        activity_scroll.set_propagate_natural_height(true);
        activity_scroll.set_child(Some(&activity_list));
        activity_popover.set_child(Some(&activity_scroll));
        button.set_popover(Some(&activity_popover));

        // The bell is the trailing child of the search container. Match its
        // allocated width and shift the popover left to align both edges.
        let anchor = button.clone();
        let scroll = activity_scroll.clone();
        let list = activity_list.clone();
        activity_popover.connect_show(move |popover| {
            let mut ancestor = anchor.parent();
            while let Some(widget) = ancestor {
                if widget.width() >= ACTIVITY_POPOVER_WIDTH {
                    let width = widget.width();
                    let content = width - 16;
                    scroll.set_min_content_width(-1);
                    scroll.set_max_content_width(content);
                    scroll.set_min_content_width(content);
                    list.set_size_request(content - 24, -1);
                    popover.set_offset(-(width - anchor.width()) / 2, 0);
                    break;
                }
                ancestor = widget.parent();
            }
        });

        slot.set_child(Some(&root));

        let activity = activity::ActivityState::new();
        let failure_actions = failure_actions::FailureActions::new(&activity);
        let this = Rc::new(Self {
            slot,
            root,
            button,
            icon,
            spinner,
            unread_badge,
            update_dot,
            update_text,
            activity,
            activity_popover,
            activity_list,
            failure_actions,
            activity_load_generation: Cell::new(0),
            activity_refresh_pending: Rc::new(Cell::new(false)),
            activity_rebuild_pending: Rc::new(Cell::new(false)),
            report_poll: Cell::new(false),
            activity_hovered: Cell::new(false),
            activity_refresh_deferred: Cell::new(false),
            history_mode: Cell::new(false),
            continue_thumbnails: RefCell::new(None),
        });
        let weak = Rc::downgrade(&this);
        this.activity.set_listener(Rc::new(move |change| {
            if let Some(this) = weak.upgrade() {
                this.update_indicator();
                match change {
                    activity::ActivityChange::Structure => {
                        this.rebuild_activity_popover_soon();
                        this.poll_saved_reports();
                    }
                    activity::ActivityChange::Progress => this.queue_activity_refresh(),
                }
            }
        }));
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&this);
        motion.connect_enter(move |_, _, _| {
            if let Some(this) = weak.upgrade() {
                this.activity_hovered.set(true);
            }
        });
        let weak = Rc::downgrade(&this);
        motion.connect_leave(move |_| {
            if let Some(this) = weak.upgrade() {
                this.set_activity_hovered(false);
            }
        });
        this.activity_popover.add_controller(motion);
        let weak = Rc::downgrade(&this);
        this.activity_popover.connect_hide(move |_| {
            if let Some(this) = weak.upgrade() {
                this.activity_hovered.set(false);
                this.activity_refresh_deferred.set(false);
            }
        });
        // Every new opening starts with the latest activity, not history.
        let weak = Rc::downgrade(&this);
        this.activity_popover.connect_show(move |_| {
            if let Some(this) = weak.upgrade() {
                this.history_mode.set(false);
                this.rebuild_activity_popover();
            }
        });
        this.rebuild_activity_popover();
        // The header marks its Search pill when the window is narrow.
        let weak = Rc::downgrade(&this);
        this.slot.connect_parent_notify(move |slot| {
            let Some(pill) = slot.parent() else { return };
            let weak = weak.clone();
            pill.connect_css_classes_notify(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.update_indicator();
                }
            });
        });
        // Calls back now, which draws the first indicator.
        let weak = Rc::downgrade(&this);
        crate::update_check::notice::shared().follow(&this.button, move |_, _| {
            if let Some(this) = weak.upgrade() {
                this.update_indicator();
                this.rebuild_activity_popover_soon();
            }
        });
        this
    }

    pub fn slot(&self) -> &gtk::Revealer {
        &self.slot
    }

    /// Where producers begin operations and record failures.
    pub(crate) fn activity(&self) -> &Rc<activity::ActivityState> {
        &self.activity
    }

    /// Stop for one operation's row, or for the preparation row (`None`).
    fn create_stop_button(&self, operation: Option<activity::ActivityId>, enabled: bool) -> gtk::Button {
        let button = gtk::Button::with_label("Stop");
        button.set_tooltip_text(Some("Stop operation"));
        button.add_css_class("flat");
        button.set_size_request(-1, 32);
        button.set_sensitive(enabled);
        let state = Rc::downgrade(&self.activity);
        button.connect_clicked(move |button| {
            // The active worker may need to finish its current decode or
            // filesystem call before it can acknowledge cancellation.
            // Disable this row immediately so repeated clicks cannot look
            // like the first Stop was ignored.
            button.set_sensitive(false);
            if let Some(state) = state.upgrade() {
                match operation {
                    Some(id) => state.stop(id),
                    None => state.stop_preparing(),
                }
            }
        });
        button
    }

    /// Show `connection`'s library: its saved reports and failures load off
    /// the GTK thread. Operations still running keep their own library.
    pub fn show_library(self: &Rc<Self>, connection: &rusqlite::Connection) {
        let library = crate::db::connection_path(connection).unwrap_or_default();
        self.activity.switch_library(library.clone());
        let generation = self.activity_load_generation.get().wrapping_add(1);
        self.activity_load_generation.set(generation);
        let (sender, receiver) = std::sync::mpsc::channel();
        let database = library.clone();
        std::thread::spawn(move || {
            let (records, reports, unfinished) = crate::db::open_existing(&database)
                .ok().map(|connection| (
                    activity::load_failures(&connection, &database).unwrap_or_default(),
                    activity::load_reports(&connection, &database).unwrap_or_default(),
                    thumbnails_unfinished(&connection),
                )).unwrap_or_default();
            let _ = sender.send((records, reports, unfinished));
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if this.activity_load_generation.get() != generation {
                return glib::ControlFlow::Break;
            }
            let Ok((records, reports, unfinished)) = receiver.try_recv() else {
                return glib::ControlFlow::Continue;
            };
            this.activity.restore(reports, records);
            if unfinished {
                this.activity.set_thumbnails_unfinished(true);
            }
            glib::ControlFlow::Break
        });
    }

    /// How Retry rescans an import or refresh failure's folder.
    pub fn set_retry_handler(self: &Rc<Self>, handler: Rc<dyn Fn(std::path::PathBuf)>) {
        self.failure_actions.set_scan_retry(handler);
        self.rebuild_activity_popover();
    }

    pub fn set_continue_thumbnails(&self, handler: Rc<dyn Fn()>) {
        self.continue_thumbnails.replace(Some(handler));
    }

    pub fn set_locate_handler(self: &Rc<Self>, handler: Rc<dyn Fn(std::path::PathBuf)>) {
        self.failure_actions.set_locate(handler);
        self.rebuild_activity_popover();
    }

    /// List the damaged photos of `library`.
    pub fn show_damaged_photos(
        &self,
        parent: &impl IsA<gtk::Window>,
        library: std::path::PathBuf,
    ) {
        damaged_photos::present(parent, library, self.failure_actions.clone());
    }

    /// Press a report row's Locate photo.
    #[cfg(test)]
    pub fn locate_for_tests(&self, path: std::path::PathBuf) {
        self.failure_actions.locate_for_tests(path);
    }

    /// While a finished report is being saved, collect its saved summary
    /// (or incomplete-report warning) every 50 ms.
    fn poll_saved_reports(self: &Rc<Self>) {
        if self.report_poll.get() || !self.activity.manager().saving_reports() {
            return;
        }
        self.report_poll.set(true);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            let Some(this) = weak.upgrade() else { return glib::ControlFlow::Break };
            if this.activity.apply_report_results() {
                return glib::ControlFlow::Continue;
            }
            this.report_poll.set(false);
            glib::ControlFlow::Break
        });
    }

    fn update_indicator(&self) {
        let indicator = activity::ActivityIndicator::of(&self.activity);
        self.spinner.set_visible(indicator.busy);
        self.spinner.set_spinning(indicator.busy);
        self.icon.set_visible(!indicator.busy);
        self.unread_badge.set_text(indicator.badge.as_deref().unwrap_or("0"));
        self.unread_badge.set_visible(indicator.badge.is_some());
        let update = crate::update_check::notice::shared().notice();
        // Failures already mark the corner with their number.
        self.update_dot.set_visible(update.is_some() && indicator.badge.is_none());
        let narrow = self.slot.parent().is_some_and(|pill| pill.has_css_class("search-narrow"));
        self.update_text.set_visible(update.is_some() && !narrow);
        let tooltip = match update {
            Some((version, _)) => {
                self.update_text.set_tooltip_text(Some(&format!("PIC {version} is available")));
                format!("{} · PIC {version} is available", indicator.tooltip)
            }
            None => indicator.tooltip,
        };
        self.button.set_tooltip_text(Some(&tooltip));
        self.slot.set_reveal_child(true);
        self.root.set_visible(true);
    }

    fn queue_activity_refresh(self: &Rc<Self>) {
        if self.activity_refresh_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(ACTIVITY_REFRESH_THROTTLE, move || {
            let Some(this) = weak.upgrade() else {
                return;
            };
            this.activity_refresh_pending.set(false);
            if this.activity_popover.is_visible() {
                this.rebuild_activity_popover();
            }
        });
    }

    /// Rows changed: redraw once the current handler returns, so a click
    /// never destroys the button it came from.
    fn rebuild_activity_popover_soon(self: &Rc<Self>) {
        if self.activity_rebuild_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(this) = weak.upgrade() {
                this.activity_rebuild_pending.set(false);
                this.rebuild_activity_popover();
            }
        });
    }

    fn rebuild_activity_popover_later(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(this) = weak.upgrade() {
                // User actions such as Show more and Clear should take effect
                // immediately, even though ordinary progress updates are held
                // while the pointer is over the popover.
                this.activity_refresh_deferred.set(false);
                this.render_activity_popover();
            }
        });
    }

    /// The pointer came or went. GTK still uses the row it left once this
    /// returns, so a redraw that waited for it runs just after.
    fn set_activity_hovered(self: &Rc<Self>, hovered: bool) {
        self.activity_hovered.set(hovered);
        if !hovered && self.activity_refresh_deferred.replace(false) {
            self.rebuild_activity_popover_soon();
        }
    }

    fn rebuild_activity_popover(self: &Rc<Self>) {
        if self.activity_popover.is_visible() && self.activity_hovered.get() {
            self.activity_refresh_deferred.set(true);
            return;
        }
        self.render_activity_popover();
    }
    /// Draw the popover from `ActivityView`, which decides every row and
    /// button; this only builds widgets and wires their clicks.
    fn render_activity_popover(self: &Rc<Self>) {
        let scroll_position = self.activity_popover.child()
            .and_then(|child| child.downcast::<gtk::ScrolledWindow>().ok())
            .map(|scroll| (scroll.vadjustment(), scroll.vadjustment().value()));
        while let Some(child) = self.activity_list.first_child() {
            self.activity_list.remove(&child);
        }
        let mode = if self.history_mode.get() {
            activity::ActivityMode::History
        } else {
            activity::ActivityMode::Recent
        };
        let view = activity::ActivityView::of(&self.activity, mode);

        // About PIC itself, so it stands above the open library's activity.
        if let Some((version, advice)) = crate::update_check::notice::shared().notice() {
            self.append_update_notice(&version, advice);
        }

        if view.mark_read {
            let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            spacer.set_hexpand(true);
            header.append(&spacer);
            let acknowledge = gtk::Button::from_icon_name("mail-read-symbolic");
            acknowledge.set_tooltip_text(Some("Mark all as read"));
            acknowledge.add_css_class("flat");
            let weak = Rc::downgrade(self);
            acknowledge.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.activity.acknowledge();
                    this.rebuild_activity_popover_later();
                }
            });
            header.append(&acknowledge);
            self.activity_list.append(&header);
        }

        for row in view.rows {
            match row {
                activity::ActivityRow::Heading(text) => self.append_section_heading(text),
                activity::ActivityRow::Empty(text) => self.append_empty(text),
                activity::ActivityRow::Active { id, text, fraction, stop } => {
                    self.append_active_operation(id, &text, fraction, stop)
                }
                activity::ActivityRow::Preparing { text, stoppable } => {
                    self.append_preparing_status(&text, stoppable)
                }
                activity::ActivityRow::ContinueThumbnails => self.append_continue_thumbnails(),
                activity::ActivityRow::Result { id, title, detail, finished_at } => {
                    self.append_result_row(id, &title, detail.as_deref(), finished_at)
                }
                activity::ActivityRow::Separator => {
                    self.activity_list.append(&gtk::Separator::new(gtk::Orientation::Horizontal))
                }
                activity::ActivityRow::Failure(record) => self.append_failure(&record),
            }
        }

        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        footer.set_homogeneous(true);
        for button in view.footer {
            footer.append(&self.footer_button(button));
        }
        if footer.first_child().is_some() {
            self.activity_list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            self.activity_list.append(&footer);
        }
        if let Some((adjustment, value)) = scroll_position {
            glib::idle_add_local_once(move || adjustment.set_value(value));
        }
    }

    fn footer_button(self: &Rc<Self>, button: activity::FooterButton) -> gtk::Button {
        let weak = Rc::downgrade(self);
        match button {
            activity::FooterButton::Back | activity::FooterButton::ShowMore => {
                let history = button == activity::FooterButton::ShowMore;
                let widget = gtk::Button::with_label(if history { "Show more" } else { "Back" });
                widget.add_css_class("flat");
                widget.connect_clicked(move |_| {
                    if let Some(this) = weak.upgrade() {
                        this.history_mode.set(history);
                        this.rebuild_activity_popover_later();
                    }
                });
                widget
            }
            activity::FooterButton::Clear(scope) => {
                let widget = gtk::Button::with_label("Clear");
                widget.add_css_class("flat");
                widget.set_tooltip_text(Some(match scope {
                    activity::ClearScope::Messages => "Clear messages",
                    activity::ClearScope::History => "Clear history",
                }));
                widget.set_size_request(34, 34);
                widget.connect_clicked(move |_| {
                    let Some(this) = weak.upgrade() else { return };
                    match scope {
                        activity::ClearScope::History => {
                            this.confirm_clear_report_history(this.activity.library());
                        }
                        activity::ClearScope::Messages => {
                            this.activity_load_generation.set(this.activity_load_generation.get().wrapping_add(1));
                            this.history_mode.set(false);
                            if this.activity.offers_continue() {
                                this.forget_unfinished_thumbnails();
                            }
                            this.activity.clear_messages();
                            this.rebuild_activity_popover_later();
                        }
                    }
                });
                widget
            }
        }
    }

    fn confirm_clear_report_history(self: &Rc<Self>, library: std::path::PathBuf) -> adw::AlertDialog {
        let dialog = adw::AlertDialog::new(
            Some("Clear activity history?"),
            Some("This permanently deletes completed operation reports and failure history for this library."),
        );
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("clear", "Clear history");
        dialog.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        let parent = self.button.root().and_then(|root| root.downcast::<gtk::Window>().ok());
        dialog.connect_response(None, move |_, response| {
            if response != "clear" { return; }
            let Some(this) = weak.upgrade() else { return; };
            if this.activity.library() != library { return; }
            this.activity_load_generation.set(this.activity_load_generation.get().wrapping_add(1));
            this.history_mode.set(false);
            this.activity.clear_history(&library);
            this.rebuild_activity_popover_later();
        });
        // The popover is a separate surface stacked above the window, so an
        // in-window dialog would render behind it. Close it first.
        self.activity_popover.popdown();
        if let Some(parent) = parent.as_ref() {
            dialog.present(Some(parent));
        }
        dialog
    }

    fn append_continue_thumbnails(self: &Rc<Self>) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let label = gtk::Label::new(Some("Not all thumbnails are made"));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        row.append(&label);
        let button = gtk::Button::with_label("Continue");
        button.set_tooltip_text(Some("Make the thumbnails that are still missing"));
        button.add_css_class("flat");
        button.set_size_request(-1, 32);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |button| {
            button.set_sensitive(false);
            let handler = weak.upgrade().and_then(|this| this.continue_thumbnails.borrow().clone());
            if let Some(handler) = handler {
                handler();
            }
        });
        row.append(&button);
        self.activity_list.append(&row);
    }

    /// Clear dismissed the offer to continue: for good, not until restart.
    fn forget_unfinished_thumbnails(&self) {
        self.activity.set_thumbnails_unfinished(false);
        let library = self.activity.library();
        std::thread::spawn(move || {
            if let Ok(connection) = crate::db::open_existing(&library) {
                remember_thumbnails_unfinished(&connection, false);
            }
        });
    }

    fn append_result_row(
        self: &Rc<Self>,
        id: activity::ActivityId,
        title: &str,
        detail: Option<&str>,
        timestamp: i64,
    ) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.set_margin_top(4);
        row.set_margin_bottom(4);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 2);
        body.set_hexpand(true);
        let label = gtk::Label::new(Some(title));
        label.set_xalign(0.0);
        label.set_wrap(true);
        body.append(&label);
        if let Some(detail) = detail {
            let summary = gtk::Label::new(Some(detail));
            summary.set_xalign(0.0);
            summary.set_wrap(true);
            summary.add_css_class("dim-label");
            body.append(&summary);
        }
        let time = gtk::Label::new(Some(&format_timestamp(timestamp)));
        time.set_xalign(1.0);
        time.set_valign(gtk::Align::Start);
        time.add_css_class("dim-label");
        time.add_css_class("caption");
        row.append(&body);
        row.append(&time);
        let button = gtk::Button::new();
        button.add_css_class("flat");
        button.add_css_class("pic-operation-result");
        button.set_tooltip_text(Some("Open operation report"));
        button.set_child(Some(&row));
        let weak = Rc::downgrade(self);
        let library = self.activity.library();
        button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.activity_popover.popdown();
                operation_report::present(&this.button, library.clone(), id, this.failure_actions.clone());
            }
        });
        self.activity_list.append(&button);
    }

    /// Stays until it is closed, its download page is opened, or the About
    /// page showed it; the next release brings a new one.
    fn append_update_notice(self: &Rc<Self>, version: &str, advice: &str) {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.add_css_class("activity-update");
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let title = gtk::Label::new(Some(&format!("PIC {version} is available")));
        title.add_css_class("heading");
        title.set_xalign(0.0);
        title.set_wrap(true);
        title.set_hexpand(true);
        heading.append(&title);
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.set_tooltip_text(Some("Close"));
        close.add_css_class("flat");
        close.set_valign(gtk::Align::Start);
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            crate::update_check::notice::shared().mark_seen();
            // The pointer is over the popover, which holds back other redraws.
            if let Some(this) = weak.upgrade() {
                this.rebuild_activity_popover_later();
            }
        });
        heading.append(&close);
        card.append(&heading);
        let advice = gtk::Label::new(Some(advice));
        advice.add_css_class("dim-label");
        advice.set_xalign(0.0);
        advice.set_wrap(true);
        card.append(&advice);
        let get = gtk::Button::with_label("Get it");
        get.set_tooltip_text(Some("Open the download page"));
        get.add_css_class("activity-update-get");
        get.set_halign(gtk::Align::Start);
        let weak = Rc::downgrade(self);
        get.connect_clicked(move |_| {
            let Some(this) = weak.upgrade() else { return };
            crate::settings::open_link(&this.button, crate::update_check::RELEASE_PAGE);
            this.activity_popover.popdown();
            crate::update_check::notice::shared().mark_seen();
        });
        card.append(&get);
        self.activity_list.append(&card);
    }

    fn append_section_heading(&self, text: &str) {
        let label = gtk::Label::new(Some(text));
        label.add_css_class("dim-label");
        label.add_css_class("caption");
        label.set_margin_top(4);
        label.set_xalign(0.0);
        self.activity_list.append(&label);
    }

    fn append_empty(&self, text: &str) {
        let label = gtk::Label::new(Some(text));
        label.add_css_class("dim-label");
        label.set_xalign(0.0);
        self.activity_list.append(&label);
    }

    fn append_active_operation(
        &self,
        id: activity::ActivityId,
        status: &str,
        fraction: Option<f64>,
        stop: Option<bool>,
    ) {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let summary = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let label = gtk::Label::new(Some(status));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        summary.append(&label);
        if let Some(enabled) = stop {
            summary.append(&self.create_stop_button(Some(id), enabled));
        }
        row.append(&summary);
        if let Some(fraction) = fraction {
            let progress = gtk::ProgressBar::new();
            progress.set_show_text(false);
            progress.set_height_request(4);
            progress.set_fraction(fraction);
            row.append(&progress);
        }
        self.activity_list.append(&row);
    }

    fn append_preparing_status(&self, status: &str, stoppable: bool) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let label = gtk::Label::new(Some(status));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        row.append(&label);
        if stoppable {
            row.append(&self.create_stop_button(None, true));
        }
        self.activity_list.append(&row);
    }

    fn append_failure(self: &Rc<Self>, record: &activity::FailureRecord) {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
        append_failure_details(&row, &record.path, &record.reason);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        self.failure_actions.append_buttons(
            &actions,
            &record.library,
            &record.operation,
            &crate::operation_outcome::FileOutcome::Failed,
            &record.path,
            &record.reason,
        );
        row.append(&actions);
        let expander = gtk::Expander::new(None);
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let name = gtk::Label::new(Some(&record.path.file_name().map(|value| value.to_string_lossy()).unwrap_or_default()));
        name.set_xalign(0.0);
        name.set_hexpand(true);
        heading.append(&name);
        let status = gtk::Label::new(Some(&record.kind.key()));
        status.add_css_class("error");
        heading.append(&status);
        expander.set_label_widget(Some(&heading));
        expander.set_child(Some(&row));
        expander.add_css_class("activity-failure");
        self.activity_list.append(&expander);
    }
}

pub(super) fn append_failure_details(row: &gtk::Box, path: &std::path::Path, reason: &str) {
    let error = gtk::Label::new(Some(reason));
    error.set_xalign(0.0);
    error.set_wrap(true);
    error.set_selectable(true);
    error.add_css_class("error");
    row.append(&error);
    let location = gtk::Label::new(Some(&path.display().to_string()));
    location.set_xalign(0.0);
    location.set_wrap(true);
    location.add_css_class("dim-label");
    row.append(&location);
}


pub(crate) fn format_count(value: usize) -> String {
    let digits = value.to_string();
    let mut formatted = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            formatted.push(',');
        }
        formatted.push(digit);
    }
    formatted
}

fn format_timestamp(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format(if time.with_timezone(&chrono::Local).date_naive() == chrono::Local::now().date_naive() { "%H:%M" } else { "%d %b, %H:%M" })
                .to_string()
        })
        .unwrap_or_else(|| timestamp.to_string())
}

#[cfg(test)]
mod progress_timer_regression_tests {
    use super::*;
    use std::process::Command;

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn stop_disables_the_clicked_notification_button_immediately() {
        gtk::init().unwrap();
        let progress = OperationProgressUi::new();
        let requested = Rc::new(Cell::new(false));
        let requested_by_handler = requested.clone();
        let operation = progress.activity().begin(activity::OperationKind::Export, "Exporting photos", Some(2));
        operation.set_stop(None, Some(Rc::new(move || requested_by_handler.set(true))));
        let button = progress.create_stop_button(Some(operation.id()), true);

        button.emit_clicked();

        assert!(requested.get());
        assert!(!button.is_sensitive());
        operation.finish("Export stopped");
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn progress_refresh_does_not_replace_popover_under_pointer() {
        gtk::init().unwrap();
        let progress = OperationProgressUi::new();
        let window = gtk::Window::new();
        window.set_child(Some(progress.slot()));
        window.present();
        progress.activity_popover.popup();
        let context = glib::MainContext::default();
        while context.pending() {
            context.iteration(false);
        }

        let initial = progress.activity_list.first_child().unwrap();
        progress.activity_hovered.set(true);
        let operation = progress.activity().begin(
            activity::OperationKind::ThumbnailGeneration,
            "Creating previews",
            None,
        );
        operation.progress(3, Some(8), 0);
        progress.rebuild_activity_popover();

        assert!(progress.activity_refresh_deferred.get());
        assert_eq!(progress.activity_list.first_child().unwrap(), initial);
        progress.set_activity_hovered(false);
        assert_eq!(progress.activity_list.first_child().unwrap(), initial);
        while context.pending() {
            context.iteration(false);
        }
        assert!(!progress.activity_refresh_deferred.get());
        assert_ne!(progress.activity_list.first_child().unwrap(), initial);
        operation.finish("Previews created");
        window.close();
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn a_new_release_is_shown_in_the_popover_until_it_is_closed() {
        gtk::init().unwrap();
        let progress = OperationProgressUi::new();
        let window = gtk::Window::new();
        let pill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        pill.append(progress.slot());
        window.set_child(Some(&pill));
        window.present();
        let settle = || {
            let context = glib::MainContext::default();
            while context.pending() {
                context.iteration(false);
            }
        };
        let card = || {
            progress
                .activity_list
                .first_child()
                .filter(|row| row.has_css_class("activity-update"))
        };
        settle();
        assert!(!progress.update_dot.is_visible() && card().is_none());
        assert!(!progress.update_text.is_visible());

        let updates = crate::update_check::notice::shared();
        updates.pretend_released("v999.0");
        assert!(progress.update_text.is_visible());
        // A narrow header keeps its room for Search; the dot stays.
        pill.add_css_class("search-narrow");
        assert!(!progress.update_text.is_visible() && progress.update_dot.is_visible());
        pill.remove_css_class("search-narrow");
        assert!(progress.update_text.is_visible());
        // The words open the popover, which alone does not dismiss the notice.
        progress.update_text.emit_clicked();
        settle();
        assert!(progress.activity_popover.is_visible());
        assert!(progress.update_dot.is_visible());
        assert_eq!(
            progress.button.tooltip_text().unwrap(),
            "Activity · PIC 999.0 is available"
        );
        let heading = card().expect("the notice").first_child().unwrap();
        let close = heading.last_child().and_downcast::<gtk::Button>().unwrap();

        // Closed with the pointer over the popover, as a user does.
        progress.set_activity_hovered(true);
        close.emit_clicked();
        settle();
        assert!(!progress.update_dot.is_visible() && card().is_none());
        assert!(!progress.update_text.is_visible());
        assert_eq!(progress.button.tooltip_text().unwrap(), "Activity");
        assert!(!updates.unseen(), "the dot on Settings goes too");

        updates.pretend_released("v999.1");
        progress.set_activity_hovered(false);
        settle();
        assert!(card().is_some(), "the next release has its own notice");
        window.close();
    }

    /// Stop is clicked, its operation ends, and the pointer leaves the
    /// popover: the rows held back while it was there are redrawn.
    #[test]
    #[ignore = "moves the pointer: needs xdotool, a private Xvfb display and PIC_PRIVATE_DISPLAY=1"]
    fn leaving_the_popover_after_stop_redraws_it_without_gtk_warnings() {
        let mouse = crate::grid::photo_drag_tests::Pointer::private();
        gtk::init().unwrap();
        let warnings = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = warnings.clone();
        glib::log_set_default_handler(move |_, level, message| {
            if matches!(level, glib::LogLevel::Critical | glib::LogLevel::Warning) {
                seen.lock().unwrap().push(message.to_owned());
            }
        });
        let progress = OperationProgressUi::new();
        let window = gtk::Window::new();
        window.set_default_size(900, 600);
        window.set_decorated(false);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        progress.slot().set_halign(gtk::Align::Center);
        content.append(progress.slot());
        window.set_child(Some(&content));
        window.present();
        mouse.run("mousemove 5 590 sleep 0.3");

        for _ in 0..3 {
            let operation = progress.activity().begin(
                activity::OperationKind::LibraryRefresh,
                "Refreshing library",
                None,
            );
            operation.set_stop(Some("Stopping refresh…"), None);
            progress.button.popup();
            mouse.run("sleep 0.5");
            let stop = find_stop(progress.activity_list.upcast_ref()).expect("the Stop button");
            let surface = progress.activity_popover.surface().unwrap();
            let popup = surface.downcast_ref::<gtk::gdk::Popup>().unwrap();
            let centre = stop
                .compute_point(
                    &progress.activity_popover,
                    &gtk::graphene::Point::new(stop.width() as f32 / 2.0, stop.height() as f32 / 2.0),
                )
                .unwrap();
            let (left, top) = progress.activity_popover.surface_transform();
            let x = f64::from(popup.position_x()) + left + f64::from(centre.x());
            let y = f64::from(popup.position_y()) + top + f64::from(centre.y());
            drop(stop);
            mouse.run(&format!("mousemove {x} {y} sleep 0.3 mousedown 1 sleep 0.1 mouseup 1 sleep 0.3"));
            // A redraw as the pointer arrived used to lose this click.
            assert_eq!(progress.activity().stop_offer(operation.id()), Some(false));
            operation.finish("Library refresh stopped");
            mouse.run("sleep 0.3");
            assert!(progress.activity_refresh_deferred.get());
            mouse.run("mousemove 5 590 sleep 0.4");
            assert!(!progress.activity_refresh_deferred.get(), "redrawn");
            progress.activity_popover.popdown();
            mouse.run("sleep 0.3");
        }
        window.close();
        let warnings = warnings.lock().unwrap();
        assert!(warnings.is_empty(), "{warnings:#?}");
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn continue_is_offered_after_a_restart_and_clear_dismisses_it_for_good() {
        gtk::init().expect("GTK initialization");
        let folder = std::env::temp_dir().join(format!("pic-continue-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let connection = crate::db::open(&folder.join("library.db")).unwrap();
        remember_thumbnails_unfinished(&connection, true);
        let progress = OperationProgressUi::new();
        let continued = Rc::new(Cell::new(0));
        let count = continued.clone();
        progress.set_continue_thumbnails(Rc::new(move || count.set(count.get() + 1)));
        progress.show_library(&connection);
        let wait = |done: &dyn Fn() -> bool| {
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while !done() {
                assert!(std::time::Instant::now() < until, "timed out");
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        wait(&|| progress.activity.offers_continue());
        progress.render_activity_popover();
        find_button(progress.activity_list.upcast_ref(), "Continue").expect("Continue").emit_clicked();
        assert_eq!(continued.get(), 1);
        find_button(progress.activity_list.upcast_ref(), "Clear").expect("Clear").emit_clicked();
        wait(&|| !thumbnails_unfinished(&connection));
        progress.render_activity_popover();
        assert!(find_button(progress.activity_list.upcast_ref(), "Continue").is_none());
        drop(connection);
        let _ = std::fs::remove_dir_all(folder);
    }

    fn find_button(widget: &gtk::Widget, text: &str) -> Option<gtk::Button> {
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            if button.label().as_deref() == Some(text) {
                return Some(button.clone());
            }
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            if let Some(found) = find_button(&next, text) {
                return Some(found);
            }
            child = next.next_sibling();
        }
        None
    }

    fn find_stop(widget: &gtk::Widget) -> Option<gtk::Button> {
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            return (button.label().as_deref() == Some("Stop")).then(|| button.clone());
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            if let Some(found) = find_stop(&widget) {
                return Some(found);
            }
            child = widget.next_sibling();
        }
        None
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn cleared_notification_opens_report_from_history() {
        gtk::init().unwrap();
        let progress = OperationProgressUi::new();
        let window = gtk::Window::new();
        window.set_child(Some(progress.slot()));
        window.present();
        progress
            .activity()
            .begin(activity::OperationKind::Import, "Importing photos", Some(1))
            .finish("1 photo imported");
        progress.activity_popover.popup();
        let find_button = |label: &str| {
            let mut stack = vec![progress.activity_list.clone().upcast::<gtk::Widget>()];
            while let Some(widget) = stack.pop() {
                if let Ok(button) = widget.clone().downcast::<gtk::Button>() {
                    if button.label().as_deref() == Some(label) { return Some(button); }
                }
                let mut child = widget.first_child();
                while let Some(next) = child { child = next.next_sibling(); stack.push(next); }
            }
            None
        };
        find_button("Clear").expect("clear button").emit_clicked();
        progress.render_activity_popover();
        find_button("Show more").expect("history button after clear").emit_clicked();
        progress.render_activity_popover();
        let mut stack = vec![progress.activity_list.clone().upcast::<gtk::Widget>()];
        let mut report_button = None;
        while let Some(widget) = stack.pop() {
            if let Ok(button) = widget.clone().downcast::<gtk::Button>() {
                if button.tooltip_text().as_deref() == Some("Open operation report") { report_button = Some(button); }
            }
            let mut child = widget.first_child();
            while let Some(next) = child { child = next.next_sibling(); stack.push(next); }
        }
        report_button.expect("completed result button").emit_clicked();
        let report_open = gtk::Window::list_toplevels().iter().any(|widget| {
            widget.clone().downcast::<gtk::Window>().ok().is_some_and(|report| report.title().as_deref() == Some("Operation Report"))
        });
        assert!(report_open);
        for toplevel in gtk::Window::list_toplevels() {
            if let Ok(window) = toplevel.downcast::<gtk::Window>() { window.close(); }
        }
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn show_more_clear_requires_confirmation_before_removing_history() {
        gtk::init().unwrap();
        let library = std::env::temp_dir().join(format!(
            "pic-clear-history-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db = crate::db::open(&library).unwrap();
        for id in 1..=2i64 {
            db.execute(
                "INSERT INTO operation_reports(id,kind,name,started_at,finished_at,summary)
                 VALUES(?1,'import','Import',100,101,'Imported photos')",
                [id],
            ).unwrap();
            db.execute(
                "INSERT INTO operation_report_files(report_id,path,outcome,reason)
                 VALUES(?1,?2,'imported','')",
                rusqlite::params![id, format!("/photos/{id}.jpg")],
            ).unwrap();
        }
        db.execute(
            "INSERT INTO activity_failures(failure_key,path,reason,operation,kind,timestamp,unread,resolved)
             VALUES('failed-photo','/photos/broken.jpg','bad data','import','corrupt',100,0,0)",
            [],
        ).unwrap();
        let progress = OperationProgressUi::new();
        progress.activity.switch_library(library.clone());
        progress.activity.restore(
            activity::load_reports(&db, &library).unwrap(),
            activity::load_failures(&db, &library).unwrap(),
        );
        let window = gtk::Window::new();
        window.set_child(Some(progress.slot()));
        window.present();
        progress.activity_popover.popup();
        let find_button = |label: &str| {
            let mut stack = vec![progress.activity_list.clone().upcast::<gtk::Widget>()];
            while let Some(widget) = stack.pop() {
                if let Ok(button) = widget.clone().downcast::<gtk::Button>() {
                    if button.label().as_deref() == Some(label) { return Some(button); }
                }
                let mut child = widget.first_child();
                while let Some(next) = child { child = next.next_sibling(); stack.push(next); }
            }
            None
        };
        find_button("Show more").expect("history button").emit_clicked();
        progress.render_activity_popover();
        assert!(find_button("Clear").is_some());
        let cancelled = progress.confirm_clear_report_history(library.clone());
        assert!(!progress.activity_popover.is_visible(), "confirmation must not open behind the popover");
        cancelled.emit_by_name::<()>("response", &[&"cancel"]);
        activity::flush_report_writes();
        let unchanged: i64 = db.query_row("SELECT COUNT(*) FROM operation_reports", [], |row| row.get(0)).unwrap();
        assert_eq!(unchanged, 2);
        let confirmed = progress.confirm_clear_report_history(library.clone());
        confirmed.emit_by_name::<()>("response", &[&"clear"]);
        activity::flush_report_writes();
        assert!(progress.activity.manager().report_history(&library).is_empty());
        assert!(progress.activity.manager().failures(&library).is_empty());
        let report_count: i64 = db.query_row("SELECT COUNT(*) FROM operation_reports", [], |row| row.get(0)).unwrap();
        let file_count: i64 = db.query_row("SELECT COUNT(*) FROM operation_report_files", [], |row| row.get(0)).unwrap();
        let failure_count: i64 = db.query_row("SELECT COUNT(*) FROM activity_failures", [], |row| row.get(0)).unwrap();
        assert_eq!((report_count, file_count, failure_count), (0, 0, 0));
        window.close();
        drop(db);
        let _ = std::fs::remove_file(library);
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn activity_popover_contains_active_recent_and_failure_sections() {
        gtk::init().expect("GTK initialization");
        let progress = OperationProgressUi::new();
        let retried = Rc::new(Cell::new(false));
        let located = Rc::new(Cell::new(false));
        let retry_flag = retried.clone();
        progress.set_retry_handler(Rc::new(move |_| retry_flag.set(true)));
        let locate_flag = located.clone();
        progress.set_locate_handler(Rc::new(move |_| locate_flag.set(true)));
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        progress.show_library(&connection);
        progress.activity().record_failure(
            "/photos/broken.jpg".into(),
            "invalid image data".into(),
            activity::OperationKind::Import,
            activity::FailureKind::Corrupt,
        );
        progress.render_activity_popover();
        assert_eq!(
            progress
                .activity
                .manager()
                .failures(std::path::Path::new(""))
                .len(),
            1
        );
        assert!(progress.activity_popover.child().is_some());
        let mut stack = vec![progress.activity_list.clone().upcast::<gtk::Widget>()];
        let mut labels = Vec::new();
        let mut buttons = Vec::new();
        while let Some(widget) = stack.pop() {
            if let Ok(label) = widget.clone().downcast::<gtk::Label>() {
                labels.push(label.text().to_string());
            }
            if let Ok(button) = widget.clone().downcast::<gtk::Button>() {
                buttons.push(button);
            }
            let mut child = widget.first_child();
            while let Some(next) = child {
                child = next.next_sibling();
                stack.push(next);
            }
        }
        assert!(!labels.iter().any(|label| label == "Activity"));
        assert!(labels.iter().any(|label| label == "Failures"));
        assert!(!labels.iter().any(|label| label == "In progress"));
        assert!(!labels.iter().any(|label| label == "Recent activity"));
        let mut top = progress.activity_list.first_child();
        while let Some(widget) = top {
            if let Ok(expander) = widget.clone().downcast::<gtk::Expander>() {
                expander.set_expanded(true);
            }
            top = widget.next_sibling();
        }
        let mut stack = vec![progress.activity_list.clone().upcast::<gtk::Widget>()];
        buttons.clear();
        while let Some(widget) = stack.pop() {
            if let Ok(button) = widget.clone().downcast::<gtk::Button>() {
                buttons.push(button);
            }
            let mut child = widget.first_child();
            while let Some(next) = child {
                child = next.next_sibling();
                stack.push(next);
            }
        }
        let button_tooltips = buttons
            .iter()
            .filter_map(|button| button.tooltip_text())
            .collect::<Vec<_>>();
        for expected in [
            "Retry",
            "Locate photo",
            "Open containing folder",
            "Copy error",
        ] {
            assert!(
                button_tooltips.iter().any(|label| label.as_str() == expected),
                "missing {expected}; found {button_tooltips:?}"
            );
        }
        buttons
            .iter()
            .find(|button| button.tooltip_text().as_deref() == Some("Retry"))
            .unwrap()
            .emit_clicked();
        buttons
            .iter()
            .find(|button| button.tooltip_text().as_deref() == Some("Locate photo"))
            .unwrap()
            .emit_clicked();
        assert!(retried.get());
        assert!(located.get());
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn activity_popover_rendered_states() {
        gtk::init().expect("GTK initialization");
        let state = std::env::var("PIC_ACTIVITY_VISUAL_STATE").unwrap_or_else(|_| "idle".into());
        let progress = OperationProgressUi::new();
        let mut running = None;
        match state.as_str() {
            "active" => {
                let operation = progress.activity().begin(activity::OperationKind::LibraryRefresh, "Library refresh", Some(8));
                operation.progress(3, Some(8), 0);
                // As the scan timer does for a refresh.
                operation.set_stop(Some("Stopping refresh…"), None);
                running = Some(operation);
            }
            "completed" => {
                progress
                    .activity()
                    .begin(activity::OperationKind::LibraryRefresh, "Library refresh", Some(8))
                    .finish("Library refresh complete · 8 photos updated");
            }
            "failed" => {
                progress.activity().record_failure(
                    "/photos/broken.jpg".into(),
                    "Invalid image data".into(),
                    activity::OperationKind::Import,
                    activity::FailureKind::Corrupt,
                );
                progress.rebuild_activity_popover();
                let mut child = progress.activity_list.first_child();
                while let Some(widget) = child {
                    if let Ok(expander) = widget.clone().downcast::<gtk::Expander>() {
                        expander.set_expanded(true);
                    }
                    child = widget.next_sibling();
                }
            }
            "continue" => {
                crate::css::install_foundation(&gtk::gdk::Display::default().expect("display"));
                progress
                    .activity()
                    .begin(activity::OperationKind::ThumbnailGeneration, "Creating previews", None)
                    .finish("Previews stopped");
                progress.activity().set_thumbnails_unfinished(true);
            }
            "idle" => {}
            // "update-bar" leaves the popover closed, to see the bar itself.
            "update" | "update-bar" => {
                crate::css::install_foundation(&gtk::gdk::Display::default().expect("display"));
                crate::update_check::notice::shared().pretend_released("v999.0");
            }
            other => panic!("unsupported visual state: {other}"),
        }

        let window = gtk::Window::new();
        window.set_default_size(900, 600);
        window.set_decorated(false);
        if let Ok(path) = std::env::var("PIC_ACTIVITY_THEME") {
            let theme = gtk::CssProvider::new();
            theme.load_from_path(path);
            gtk::style_context_add_provider_for_display(
                &gtk::gdk::Display::default().expect("display"),
                &theme,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
            );
        }
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        toolbar.add_css_class("search-status-area");
        toolbar.add_css_class("search-field");
        toolbar.set_halign(gtk::Align::Center);
        toolbar.set_valign(gtk::Align::Start);
        let search = gtk::SearchEntry::new();
        search.add_css_class("unified-search-entry");
        search.set_placeholder_text(Some("Search photos"));
        search.set_max_width_chars(40);
        search.set_hexpand(true);
        toolbar.append(&search);
        toolbar.append(progress.slot());
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        header.add_css_class("layout-right-header");
        toolbar.set_hexpand(true);
        header.append(&toolbar);
        window.set_child(Some(&header));
        window.present();
        if state != "update-bar" {
            progress.activity_popover.popup();
        }

        let context = glib::MainContext::default();
        let until = std::time::Instant::now() + Duration::from_millis(400);
        while std::time::Instant::now() < until {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(2));
        }

        if let Ok(path) = std::env::var("PIC_ACTIVITY_SCREENSHOT") {
            let status = Command::new("import")
                .args(["-window", "root", &path])
                .status()
                .expect("ImageMagick import is available");
            assert!(status.success(), "screenshot capture failed");
        }
        window.close();
        if let Some(operation) = running {
            operation.finish("Library refresh complete");
        }
    }

    /// Issue 294: the popover hangs inside the dark header's Search pill, so
    /// a light theme's header button colour must not reach its rows.
    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn activity_popover_buttons_use_popover_text_colour_in_light_theme() {
        gtk::init().expect("GTK initialization");
        let display = gtk::gdk::Display::default().expect("display");
        crate::css::install_foundation(&display);
        let theme = gtk::CssProvider::new();
        theme.load_from_path("themes/PIC-Default/theme.css");
        gtk::style_context_add_provider_for_display(
            &display,
            &theme,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3,
        );
        let progress = OperationProgressUi::new();
        progress
            .activity()
            .begin(activity::OperationKind::Import, "Importing photos", Some(1))
            .finish("1 photo imported");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        header.add_css_class("layout-right-header");
        let pill = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        pill.add_css_class("search-status-area");
        pill.add_css_class("search-field");
        pill.append(progress.slot());
        header.append(&pill);
        let window = gtk::Window::new();
        window.set_child(Some(&header));
        window.present();
        progress.activity_popover.popup();
        progress.render_activity_popover();
        let context = glib::MainContext::default();
        while context.pending() {
            context.iteration(false);
        }

        let mut stack = vec![progress.activity_list.clone().upcast::<gtk::Widget>()];
        let mut buttons = Vec::new();
        while let Some(widget) = stack.pop() {
            if widget.is::<gtk::Button>() {
                buttons.push(widget.clone());
            }
            let mut child = widget.first_child();
            while let Some(next) = child {
                child = next.next_sibling();
                stack.push(next);
            }
        }
        assert!(!buttons.is_empty(), "popover has buttons");
        let report_button = buttons
            .iter()
            .find(|button| button.tooltip_text().as_deref() == Some("Open operation report"))
            .and_then(|button| button.clone().downcast::<gtk::Button>().ok())
            .expect("result row opens its report");
        let text = progress.activity_list.color();
        for button in buttons {
            let colour = button.color();
            assert_eq!(
                (colour.red(), colour.green(), colour.blue()),
                (text.red(), text.green(), text.blue()),
                "{:?} button text must follow the popover surface",
                button.css_classes()
            );
        }

        // The report window's text must sit on a surface that contrasts with
        // it: the light theme paints bare toplevels with the dark bar colour.
        report_button.emit_clicked();
        let report = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
            .find(|window| window.title().as_deref() == Some("Operation Report"))
            .expect("report window");
        while context.pending() {
            context.iteration(false);
        }
        let content = report.child().expect("report content");
        let text = content.color();
        let paintable = gtk::WidgetPaintable::new(Some(&content));
        let (width, height) = (content.width().max(1), content.height().max(1));
        let snapshot = gtk::Snapshot::new();
        let surface = gtk::Snapshot::new();
        // Composite over the colour PIC-Default paints a bare `window` node
        // (`@pic_bar_bottom`), as on screen.
        surface.append_color(
            &gtk::gdk::RGBA::parse("#2b343d").expect("bar colour"),
            &gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
        );
        paintable.snapshot(&snapshot, width as f64, height as f64);
        if let Some(node) = snapshot.to_node() {
            surface.append_node(node);
        }
        let node = surface.to_node().expect("report render node");
        let renderer = report.native().expect("native").renderer().expect("renderer");
        let texture = renderer.render_texture(node, None);
        let stride = texture.width() as usize * 4;
        let mut pixels = vec![0u8; stride * texture.height() as usize];
        texture.download(&mut pixels, stride);
        // A pixel in the content margin, clear of every child widget.
        let (b, g, r) = (pixels[4 * 4 + 4 * stride], pixels[4 * 4 + 4 * stride + 1], pixels[4 * 4 + 4 * stride + 2]);
        let luma = |r: f32, g: f32, b: f32| 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let background = luma(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
        let foreground = luma(text.red(), text.green(), text.blue());
        assert!(
            (background - foreground).abs() > 0.5,
            "report text {foreground:.2} must contrast with its surface {background:.2}"
        );
        report.close();
        window.close();
    }
}
