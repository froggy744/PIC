const ACTIVITY_REFRESH_THROTTLE: Duration = Duration::from_millis(150);
const INDICATOR_SIZE: i32 = 34;
const ICON_SIZE: i32 = 16;
const ACTIVITY_POPOVER_WIDTH: i32 = 320;
const ACTIVITY_POPOVER_CONTENT_WIDTH: i32 = ACTIVITY_POPOVER_WIDTH - 16;
const ACTIVITY_POPOVER_LIST_WIDTH: i32 = ACTIVITY_POPOVER_CONTENT_WIDTH - 24;
const ACTIVITY_POPOVER_MAX_HEIGHT: i32 = 420;

/// One permanent notification indicator and its library-scoped activity popover.
pub struct OperationProgressUi {
    slot: gtk::Revealer,
    root: gtk::Box,
    button: gtk::MenuButton,
    icon: gtk::Image,
    spinner: gtk::Spinner,
    stop: gtk::Button,
    stop_handler: std::cell::RefCell<Option<Rc<dyn Fn()>>>,
    unread_badge: gtk::Label,
    running: Cell<bool>,
    preparing: Cell<bool>,
    stop_available: Cell<bool>,
    status_message: std::cell::RefCell<Option<String>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    activity: Rc<std::cell::RefCell<activity::ActivityManager>>,
    activity_popover: gtk::Popover,
    activity_list: gtk::Box,
    activity_library: std::cell::RefCell<std::path::PathBuf>,
    activity_operations: std::cell::RefCell<Vec<(String, activity::ActivityId)>>,
    background_operation: Cell<Option<activity::ActivityId>>,
    last_background_result: Cell<Option<activity::ActivityId>>,
    thumbnail_operation: Cell<Option<activity::ActivityId>>,
    thumbnail_stop_requested: Cell<bool>,
    retry_handler: std::cell::RefCell<Option<Rc<dyn Fn(std::path::PathBuf)>>>,
    locate_handler: std::cell::RefCell<Option<Rc<dyn Fn(std::path::PathBuf)>>>,
    activity_load_generation: Cell<u64>,
    activity_refresh_pending: Rc<Cell<bool>>,
    activity_hovered: Cell<bool>,
    activity_refresh_deferred: Cell<bool>,
    history_mode: Cell<bool>,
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
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&icon));
        overlay.add_overlay(&spinner);
        overlay.add_overlay(&unread_badge);
        button.set_child(Some(&overlay));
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

        let stop = gtk::Button::with_label("Stop");
        stop.set_tooltip_text(Some("Stop the active operation"));
        stop.add_css_class("flat");
        stop.set_visible(false);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let this = Rc::new(Self {
            slot,
            root,
            button,
            icon,
            spinner,
            stop,
            stop_handler: std::cell::RefCell::new(None),
            unread_badge,
            running: Cell::new(false),
            preparing: Cell::new(false),
            stop_available: Cell::new(true),
            status_message: std::cell::RefCell::new(None),
            cancel,
            activity: Rc::new(std::cell::RefCell::new(activity::ActivityManager::default())),
            activity_popover,
            activity_list,
            activity_library: std::cell::RefCell::new(std::path::PathBuf::new()),
            activity_operations: std::cell::RefCell::new(Vec::new()),
            background_operation: Cell::new(None),
            last_background_result: Cell::new(None),
            thumbnail_operation: Cell::new(None),
            thumbnail_stop_requested: Cell::new(false),
            retry_handler: std::cell::RefCell::new(None),
            locate_handler: std::cell::RefCell::new(None),
            activity_load_generation: Cell::new(0),
            activity_refresh_pending: Rc::new(Cell::new(false)),
            activity_hovered: Cell::new(false),
            activity_refresh_deferred: Cell::new(false),
            history_mode: Cell::new(false),
        });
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
                this.rebuild_activity_popover(&this.activity_library.borrow());
            }
        });
        this.rebuild_activity_popover(&this.activity_library.borrow());
        this
    }

    pub fn slot(&self) -> &gtk::Revealer {
        &self.slot
    }

    #[cfg(test)]
    pub fn root(&self) -> &gtk::Box {
        &self.root
    }

    pub fn stop(&self) -> &gtk::Button {
        &self.stop
    }

    pub fn set_stop_handler(&self, handler: Rc<dyn Fn()>) {
        self.stop_handler.replace(Some(handler));
    }

    fn create_stop_button(&self) -> gtk::Button {
        let button = gtk::Button::with_label("Stop");
        button.set_tooltip_text(Some("Stop the active operation"));
        button.add_css_class("flat");
        button.set_size_request(-1, 32);
        button.set_sensitive(
            self.stop_available.get()
                && !self.cancel.load(std::sync::atomic::Ordering::Relaxed),
        );
        if let Some(handler) = self.stop_handler.borrow().as_ref() {
            let handler = handler.clone();
            button.connect_clicked(move |button| {
                // The active worker may need to finish its current decode or
                // filesystem call before it can acknowledge cancellation.
                // Disable this row immediately so repeated clicks cannot look
                // like the first Stop was ignored.
                button.set_sensitive(false);
                handler();
            });
        }
        button
    }

    pub fn is_running(&self) -> bool {
        self.running.get()
    }

    pub fn load_failures(self: &Rc<Self>, connection: &rusqlite::Connection) {
        let library = crate::db::connection_path(connection).unwrap_or_default();
        if *self.activity_library.borrow() != library {
            self.last_background_result.set(None);
            for id in [self.background_operation.take(), self.thumbnail_operation.take()].into_iter().flatten() {
                self.activity.borrow_mut().finish_recorded(id, Some("Stopped on library switch"));
            }
        }
        self.activity_library.replace(library.clone());
        let generation = self.activity_load_generation.get().wrapping_add(1);
        self.activity_load_generation.set(generation);
        let (sender, receiver) = std::sync::mpsc::channel();
        let database = library.clone();
        std::thread::spawn(move || {
            let (records, reports) = crate::db::open_existing(&database)
                .ok().map(|connection| (
                    activity::load_failures(&connection, &database).unwrap_or_default(),
                    activity::load_reports(&connection, &database).unwrap_or_default(),
                )).unwrap_or_default();
            let _ = sender.send((records, reports));
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if this.activity_load_generation.get() != generation {
                return glib::ControlFlow::Break;
            }
            let Ok((records, reports)) = receiver.try_recv() else {
                return glib::ControlFlow::Continue;
            };
            for report in reports {
                this.activity.borrow_mut().restore_result(report);
            }
            for record in records {
                this.activity.borrow_mut().restore(record);
            }
            this.update_indicator();
            this.rebuild_activity_popover(&library);
            glib::ControlFlow::Break
        });
    }

    pub fn set_retry_handler(self: &Rc<Self>, handler: Rc<dyn Fn(std::path::PathBuf)>) {
        self.retry_handler.replace(Some(handler));
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub fn set_locate_handler(self: &Rc<Self>, handler: Rc<dyn Fn(std::path::PathBuf)>) {
        self.locate_handler.replace(Some(handler));
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    #[cfg(test)]
    pub fn record_failure(
        self: &Rc<Self>,
        connection: &rusqlite::Connection,
        path: &std::path::Path,
        reason: &str,
        operation: &str,
        kind: &str,
    ) {
        self.record_activity_failure(
            connection,
            path,
            reason,
            operation.into(),
            kind.into(),
        );
    }

    pub(crate) fn record_activity_failure(
        self: &Rc<Self>,
        _connection: &rusqlite::Connection,
        path: &std::path::Path,
        reason: &str,
        operation: activity::OperationKind,
        kind: activity::FailureKind,
    ) {
        let library = self.activity_library.borrow().clone();
        let report_id = self.background_operation.get().or(self.thumbnail_operation.get());
        self.activity.borrow_mut().fail_recorded(library.clone(), path.to_path_buf(),
            reason.to_owned(), operation, kind, report_id);
        self.update_indicator();
        self.rebuild_activity_popover(&library);
    }

    pub fn record_failure_batch(
        self: &Rc<Self>,
        _connection: &rusqlite::Connection,
        failures: &[(std::path::PathBuf, String, String)],
        operation: &str,
    ) {
        if failures.is_empty() {
            return;
        }
        let library = self.activity_library.borrow().clone();
        let operation_kind: activity::OperationKind = operation.into();
        self.activity.borrow_mut().fail_many_recorded(library.clone(), failures,
            operation_kind, self.thumbnail_operation.get());
        self.update_indicator();
        self.rebuild_activity_popover(&library);
    }

    pub fn resolve_failure(
        self: &Rc<Self>,
        _connection: &rusqlite::Connection,
        path: &std::path::Path,
        operation: &str,
    ) {
        let library = self.activity_library.borrow().clone();
        self.activity.borrow_mut().resolve_recorded(&library, path, operation.into());
        self.update_indicator();
        self.rebuild_activity_popover(&library);
    }

    pub fn resolve_photo_failures(
        self: &Rc<Self>,
        _connection: &rusqlite::Connection,
        paths: &[std::path::PathBuf],
    ) {
        let library = self.activity_library.borrow().clone();
        self.activity.borrow_mut().resolve_photos_recorded(&library, paths);
        self.update_indicator();
        self.queue_activity_refresh();
    }

    pub fn begin_background(self: &Rc<Self>, name: &str, operation: &str) {
        if self.background_operation.get().is_some() {
            return;
        }
        let id = self.activity.borrow_mut().begin_recorded(
            self.activity_library.borrow().clone(),
            operation.into(),
            name.to_owned(),
        );
        self.background_operation.set(Some(id));
        self.last_background_result.set(None);
        self.preparing.set(false);
        self.update_indicator();
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub fn update_background_status(self: &Rc<Self>, status: &str) {
        let library = self.activity_library.borrow().clone();
        let mut activity = self.activity.borrow_mut();
        if let Some(id) = self.background_operation.get() {
            activity.set_label(id, status);
        } else if self.preparing.get() {
            self.status_message.replace(Some(status.to_owned()));
        } else {
            if let Some(id) = self.last_background_result.get() {
                activity.set_result_label_recorded(&library, id, status);
            }
        }
        drop(activity);
        self.queue_activity_refresh();
    }

    pub fn finish_background(self: &Rc<Self>) {
        if let Some(id) = self.background_operation.take() {
            if self.activity.borrow_mut().finish_recorded(id, None).is_some() {
                self.last_background_result.set(Some(id));
            }
        }
        self.update_indicator();
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub(crate) fn record_scan_files(&self, files: Vec<activity::ReportFile>, thumbnail: bool) {
        let id = if thumbnail {
            self.thumbnail_operation.get().or_else(|| self.background_operation.get().filter(|id| {
                self.activity.borrow().operation(*id).is_some_and(|op| op.kind == activity::OperationKind::ThumbnailGeneration)
            }))
        } else { self.background_operation.get() };
        if let Some(id) = id {
            self.record_tracked_files(id, files);
        }
    }

    fn record_tracked_files(&self, id: activity::ActivityId, files: Vec<activity::ReportFile>) {
        self.activity.borrow().record_files(id, files);
    }

    pub(crate) fn record_tracked_file(&self, id: activity::ActivityId, path: std::path::PathBuf,
        outcome: crate::operation_outcome::FileOutcome, reason: String) {
        if self.activity.borrow_mut().record_file(id, activity::ReportFile {
            path, outcome, reason,
        }) {
            self.update_indicator();
        }
    }

    pub fn begin_thumbnail_activity(self: &Rc<Self>) {
        if self.thumbnail_operation.get().is_some() {
            return;
        }
        let stopping = crate::thumbnail::priority_generation_stopped();
        self.thumbnail_stop_requested.set(stopping);
        self.stop_available.set(!stopping);
        let label = if stopping {
            "Stopping previews"
        } else {
            "Creating previews"
        };
        let id = self.activity.borrow_mut().begin_recorded(
            self.activity_library.borrow().clone(),
            activity::OperationKind::ThumbnailGeneration,
            label.to_owned(),
        );
        self.thumbnail_operation.set(Some(id));
        self.update_indicator();
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub fn finish_thumbnail_activity(self: &Rc<Self>) {
        if let Some(id) = self.thumbnail_operation.take() {
            let summary = if self.thumbnail_stop_requested.replace(false) {
                "Previews stopped"
            } else {
                "Previews created"
            };
            self.activity.borrow_mut().finish_recorded(id, Some(summary));
        }
        self.update_indicator();
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub fn request_thumbnail_stop(self: &Rc<Self>) {
        self.thumbnail_stop_requested.set(true);
        if let Some(id) = self.thumbnail_operation.get() {
            self.activity.borrow_mut().set_label(id, "Stopping previews…");
        }
        self.stop_available.set(false);
        self.update_indicator();
        self.queue_activity_refresh();
    }

    fn update_indicator(&self) {
        let library = self.activity_library.borrow();
        let activity = self.activity.borrow();
        let active = !activity.active(&library).is_empty() || self.preparing.get();
        let unread = activity.unread_count(&library);
        self.spinner.set_visible(active);
        self.spinner.set_spinning(active);
        self.icon.set_visible(!active);
        self.unread_badge.set_text(&if unread > 9 {
            "9+".to_owned()
        } else {
            unread.to_string()
        });
        self.unread_badge.set_visible(unread > 0);
        self.button.set_tooltip_text(Some(&if unread == 0 {
            "Activity".to_owned()
        } else {
            format!("Activity, {unread} unread failures")
        }));
        self.slot.set_reveal_child(true);
        self.root.set_visible(true);
        self.stop
            .set_visible(active && self.stop_available.get());
        self.stop.set_sensitive(!self.cancel.load(std::sync::atomic::Ordering::Relaxed));
    }

    pub(crate) fn apply_persisted_report_results(self: &Rc<Self>) {
        let library = self.activity_library.borrow().clone();
        let results = activity::take_report_results(&library);
        if results.is_empty() { return; }
        for (id, summary) in results {
            self.activity.borrow_mut().set_result_label(id, &summary);
        }
        self.rebuild_activity_popover(&library);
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
                this.rebuild_activity_popover(&this.activity_library.borrow());
            }
        });
    }

    fn rebuild_activity_popover_later(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(this) = weak.upgrade() {
                let library = this.activity_library.borrow().clone();
                // User actions such as Show more and Clear should take effect
                // immediately, even though ordinary progress updates are held
                // while the pointer is over the popover.
                this.activity_refresh_deferred.set(false);
                this.render_activity_popover(&library);
            }
        });
    }

    fn set_activity_hovered(self: &Rc<Self>, hovered: bool) {
        self.activity_hovered.set(hovered);
        if !hovered && self.activity_refresh_deferred.replace(false) {
            let library = self.activity_library.borrow().clone();
            self.rebuild_activity_popover(&library);
        }
    }

    fn rebuild_activity_popover(self: &Rc<Self>, library: &std::path::Path) {
        if self.activity_popover.is_visible() && self.activity_hovered.get() {
            self.activity_refresh_deferred.set(true);
            return;
        }
        self.render_activity_popover(library);
    }

    fn render_activity_popover(self: &Rc<Self>, library: &std::path::Path) {
        let scroll_position = self.activity_popover.child()
            .and_then(|child| child.downcast::<gtk::ScrolledWindow>().ok())
            .map(|scroll| (scroll.vadjustment(), scroll.vadjustment().value()));
        while let Some(child) = self.activity_list.first_child() {
            self.activity_list.remove(&child);
        }

        let show_all = self.history_mode.get();
        let (active, results, mut records, unread, history_count) = {
            let manager = self.activity.borrow();
            (
                manager.active(library).into_iter().cloned().collect::<Vec<_>>(),
                (if show_all { manager.report_history(library) } else { manager.results(library) })
                    .into_iter().cloned().collect::<Vec<_>>(),
                manager.failures(library).into_iter().cloned().collect::<Vec<_>>(),
                manager.unread_count(library),
                manager.report_history(library).len(),
            )
        };
        records.sort_by(|left, right| right.timestamp.cmp(&left.timestamp));

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);
        if unread > 0 {
            let acknowledge = gtk::Button::from_icon_name("mail-read-symbolic");
            acknowledge.set_tooltip_text(Some("Mark all as read"));
            acknowledge.add_css_class("flat");
            let weak = Rc::downgrade(self);
            let library = library.to_path_buf();
            acknowledge.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.activity.borrow_mut().acknowledge_recorded(&library);
                    this.update_indicator();
                    this.rebuild_activity_popover_later();
                }
            });
            header.append(&acknowledge);
        }
        if header.first_child().and_then(|child| child.next_sibling()).is_some() {
            self.activity_list.append(&header);
        }

        if !show_all {
            if !active.is_empty() || self.preparing.get() {
                self.append_section_heading("In progress");
            }
            if self.preparing.get() && active.is_empty() {
                if let Some(status) = self.status_message.borrow().as_ref() {
                    self.append_preparing_status(status);
                } else {
                    self.append_empty("Preparing activity…");
                }
            } else if !active.is_empty() {
                for (index, operation) in active.iter().enumerate() {
                    self.append_active_operation(operation, index + 1 == active.len());
                }
            }

            let idle = active.is_empty()
                && !self.preparing.get()
                && results.is_empty()
                && records.is_empty();
            if idle {
                self.append_empty("No recent activity");
            }
            for result in results.iter().take(1) {
                self.append_result_row(result);
            }

            if !records.is_empty() {
                self.append_section_heading("Failures");
            }
            for record in records.iter().filter(|record| !record.resolved).take(1) {
                self.append_failure(record);
            }


        } else {
            if !active.is_empty() || self.preparing.get() {
                self.append_section_heading("Active operations");
            }
            for (index, operation) in active.iter().enumerate() {
                self.append_active_operation(operation, index + 1 == active.len());
            }
            if self.preparing.get() && active.is_empty() {
                if let Some(status) = self.status_message.borrow().as_ref() {
                    self.append_preparing_status(status);
                } else {
                    self.append_empty("Preparing activity…");
                }
            }
            for (index, result) in results.iter().enumerate() {
                if index > 0 {
                    self.activity_list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                }
                self.append_result_row(result);
            }
            if !records.is_empty() {
                self.append_section_heading("Failure history");
            }
            for record in &records {
                self.append_failure(record);
            }
            if active.is_empty()
                && results.is_empty()
                && records.is_empty()
                && !self.preparing.get()
            {
                self.append_empty("No recent activity");
            }
        }
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        footer.set_homogeneous(true);
        if show_all {
            let back = gtk::Button::with_label("Back");
            back.add_css_class("flat");
            let weak = Rc::downgrade(self);
            back.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.history_mode.set(false);
                    this.rebuild_activity_popover_later();
                }
            });
            footer.append(&back);
        }
        if !show_all && (results.len() > 1 || records.len() > 1 || (results.is_empty() && history_count > 0)) {
            let more = gtk::Button::with_label("Show more");
            more.add_css_class("flat");
            let weak = Rc::downgrade(self);
            more.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.history_mode.set(true);
                    this.rebuild_activity_popover_later();
                }
            });
            footer.append(&more);
        }
        if (!show_all && (!results.is_empty() || unread > 0))
            || (show_all && (history_count > 0 || !records.is_empty())) {
            let clear = gtk::Button::with_label("Clear");
            clear.add_css_class("flat");
            clear.set_tooltip_text(Some(if show_all { "Clear history" } else { "Clear messages" }));
            clear.set_size_request(34, 34);
            let weak = Rc::downgrade(self);
            let library = library.to_path_buf();
            clear.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    if show_all {
                        this.confirm_clear_report_history(library.clone());
                    } else {
                        this.activity_load_generation.set(this.activity_load_generation.get().wrapping_add(1));
                        this.history_mode.set(false);
                        this.activity.borrow_mut().clear_messages_recorded(&library);
                        this.update_indicator();
                        this.rebuild_activity_popover_later();
                    }
                }
            });
            footer.append(&clear);
        }
        if footer.first_child().is_some() {
            self.activity_list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            self.activity_list.append(&footer);
        }
        if let Some((adjustment, value)) = scroll_position {
            glib::idle_add_local_once(move || adjustment.set_value(value));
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
            if *this.activity_library.borrow() != library { return; }
            this.activity_load_generation.set(this.activity_load_generation.get().wrapping_add(1));
            this.history_mode.set(false);
            this.activity.borrow_mut().clear_history_recorded(&library);
            this.update_indicator();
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

    fn append_result_row(self: &Rc<Self>, result: &activity::ActivityResult) {
        let message = &result.label;
        let timestamp = result.finished_at;
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.set_margin_top(4);
        row.set_margin_bottom(4);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 2);
        body.set_hexpand(true);
        let (title, detail) = message.split_once(" · ").unwrap_or((message, ""));
        let title = match title {
            "Library refresh complete" => "Library refreshed",
            "Folder refresh complete" => "Folder refreshed",
            "Creating previews complete" => "Previews created",
            _ => title,
        };
        let label = gtk::Label::new(Some(title));
        label.set_xalign(0.0);
        label.set_wrap(true);
        body.append(&label);
        if !detail.is_empty() {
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
        let id = result.id;
        let library = result.library.clone();
        button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.activity_popover.popdown();
                let guarded = |handler: Option<Rc<dyn Fn(std::path::PathBuf)>>| {
                    let weak = Rc::downgrade(&this);
                    let library = library.clone();
                    handler.map(|handler| Rc::new(move |path| {
                        if let Some(this) = weak.upgrade() {
                            if *this.activity_library.borrow() == library { handler(path); }
                        }
                    }) as Rc<dyn Fn(std::path::PathBuf)>)
                };
                let weak = Rc::downgrade(&this);
                let thumbnail_library = library.clone();
                let thumbnail_retry = Rc::new(move |path| {
                    if let Some(this) = weak.upgrade() {
                        this.retry_thumbnail_failure(&thumbnail_library, path);
                    }
                });
                operation_report::present(&this.button, library.clone(), id,
                    guarded(this.locate_handler.borrow().clone()),
                    guarded(this.retry_handler.borrow().clone()), Some(thumbnail_retry));
            }
        });
        self.activity_list.append(&button);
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

    fn append_active_operation(&self, operation: &activity::ActiveOperation, show_stop: bool) {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let summary = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let status = if let Some(total) = operation.total.filter(|total| *total > 0) {
            format!("{} · {} / {}", operation.label, operation.completed.min(total), total)
        } else {
            operation.label.clone()
        };
        let label = gtk::Label::new(Some(&status));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        summary.append(&label);
        if show_stop && self.stop_available.get() {
            summary.append(&self.create_stop_button());
        }
        row.append(&summary);
        if let Some(total) = operation.total.filter(|total| *total > 0) {
            let progress = gtk::ProgressBar::new();
            progress.set_show_text(false);
            progress.set_height_request(4);
            progress.set_fraction((operation.completed.min(total) as f64 / total as f64).clamp(0.0, 1.0));
            row.append(&progress);
        }
        self.activity_list.append(&row);
    }

    fn append_preparing_status(&self, status: &str) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let label = gtk::Label::new(Some(status));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        row.append(&label);
        if self.stop_available.get() {
            row.append(&self.create_stop_button());
        }
        self.activity_list.append(&row);
    }

    fn append_failure(self: &Rc<Self>, record: &activity::FailureRecord) {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
        append_failure_details(&row, &record.path, &record.reason);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        self.append_failure_action(&actions, "find-location-symbolic", "Locate photo", {
            let handler = self.locate_handler.clone();
            let path = record.path.clone();
            move || {
                if let Some(callback) = handler.borrow().as_ref() {
                    callback(path.clone());
                }
            }
        }, self.locate_handler.borrow().is_some());
        self.append_failure_action(&actions, "folder-open-symbolic", "Open containing folder", {
            let path = record.path.parent().map(std::path::Path::to_path_buf);
            move || {
                if let Some(path) = &path {
                    let _ = gio::AppInfo::launch_default_for_uri(
                        &gio::File::for_path(path).uri(),
                        None::<&gio::AppLaunchContext>,
                    );
                }
            }
        }, record.path.parent().is_some());
        let thumbnail = record.operation == activity::OperationKind::ThumbnailGeneration;
        let weak = Rc::downgrade(self);
        let operation_key = record.operation.key();
        let record_library = record.library.clone();
        self.append_failure_action(&actions, "view-refresh-symbolic", "Retry", {
            let path = record.path.clone();
            let handler = self.retry_handler.clone();
            move || {
                if let Some(this) = weak.upgrade() {
                    if *this.activity_library.borrow() != record_library {
                        return;
                    }
                    if thumbnail {
                        this.retry_thumbnail_failure(&record_library, path.clone());
                    } else {
                        this.resolve_failure_path(&path, &operation_key);
                        if let Some(callback) = handler.borrow().as_ref() {
                            callback(path.clone());
                        }
                    }
                }
            }
        }, thumbnail || self.retry_handler.borrow().is_some());
        if let Some(button) = actions.last_child().and_then(|widget| widget.downcast::<gtk::Button>().ok()) {
            button.set_label("Retry");
            button.set_size_request(-1, 32);
        }
        let error_text = format!("{}: {}", record.path.display(), record.reason);
        self.append_failure_action(&actions, "edit-copy-symbolic", "Copy error", move || {
            if let Some(display) = gtk::gdk::Display::default() {
                display.clipboard().set_text(&error_text);
            }
        }, true);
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

    fn resolve_failure_path(self: &Rc<Self>, path: &std::path::Path, operation: &str) {
        let library = self.activity_library.borrow().clone();
        self.activity.borrow_mut().resolve_recorded(&library, path, operation.into());
        self.update_indicator();
        self.queue_activity_refresh();
    }

    fn retry_thumbnail_failure(self: &Rc<Self>, library: &std::path::Path, path: std::path::PathBuf) {
        if *self.activity_library.borrow() != library { return; }
        self.resolve_failure_path(&path, "thumbnail");
        crate::thumbnail::retry_priority(path.to_string_lossy().into_owned(), library.to_path_buf());
    }

    fn append_failure_action<F: Fn() + 'static>(
        &self,
        parent: &gtk::Box,
        icon_name: &str,
        label: &str,
        action: F,
        enabled: bool,
    ) {
        let button = gtk::Button::from_icon_name(icon_name);
        button.set_tooltip_text(Some(label));
        button.add_css_class("flat");
        button.set_size_request(32, 32);
        button.set_sensitive(enabled);
        button.connect_clicked(move |_| action());
        parent.append(&button);
    }

    /// Kept as a no-op for older callers; the indicator is always present.
    pub fn connect_dismiss(&self) {}

    pub fn present(&self) {
        self.update_indicator();
    }

    pub fn show_if_not_dismissed(&self) {
        self.update_indicator();
    }

    pub fn hide_after(self: &Rc<Self>, _delay: Duration) {}

    pub fn cancel_flag(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        self.cancel.clone()
    }

    pub fn request_cancel(&self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.stop.set_sensitive(false);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn clear_cancel(&self) {
        self.cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.stop.set_sensitive(true);
    }

    pub fn set_spinning(self: &Rc<Self>, active: bool) {
        self.preparing.set(active);
        if !active {
            self.status_message.borrow_mut().take();
        }
        self.update_indicator();
        self.queue_activity_refresh();
    }

    pub fn set_stop_available(self: &Rc<Self>, available: bool) {
        self.stop_available.set(available);
        self.update_indicator();
        self.queue_activity_refresh();
    }

    pub fn set_status(self: &Rc<Self>, text: &str) {
        self.update_background_status(text);
    }

    pub(crate) fn begin_tracked(self: &Rc<Self>, kind: activity::OperationKind,
        name: &str, total: usize) -> activity::ActivityId {
        let library = self.activity_library.borrow().clone();
        let id = self.activity.borrow_mut().begin_recorded(library, kind, name.to_owned());
        self.activity.borrow_mut().update(id, 0, Some(total.max(1) as u64), 0);
        self.activity_operations.borrow_mut().push((name.to_owned(), id));
        self.running.set(true);
        self.preparing.set(false);
        self.clear_cancel();
        self.update_indicator();
        self.rebuild_activity_popover(&self.activity_library.borrow());
        id
    }

    pub fn update(self: &Rc<Self>, name: &str, done: usize, total: usize, filename: &str, failed: usize) {
        if let Some(id) = self
            .activity_operations
            .borrow()
            .iter()
            .rev()
            .find_map(|(operation, id)| (operation == name).then_some(*id))
        {
            self.update_tracked(id, done, total, filename, failed);
        }
    }

    pub(crate) fn update_tracked(
        self: &Rc<Self>,
        id: activity::ActivityId,
        done: usize,
        total: usize,
        _filename: &str,
        failed: usize,
    ) {
        self.activity.borrow_mut().update(
            id,
            done as u64,
            Some(total.max(1) as u64),
            failed as u64,
        );
        self.queue_activity_refresh();
    }

    pub(crate) fn handoff_tracked(self: &Rc<Self>, id: activity::ActivityId, summary: &str) {
        self.finish_tracked(id, summary);
        self.preparing.set(true);
        self.update_indicator();
    }

    pub fn finish(self: &Rc<Self>, name: &str, summary: &str) {
        if let Some(id) = self
            .activity_operations
            .borrow()
            .iter()
            .rev()
            .find_map(|(operation, id)| (operation == name).then_some(*id))
        {
            self.finish_tracked(id, summary);
        }
    }

    pub(crate) fn finish_tracked(self: &Rc<Self>, id: activity::ActivityId, summary: &str) {
        self.activity_operations
            .borrow_mut()
            .retain(|(_, candidate)| *candidate != id);
        self.activity.borrow_mut().finish_recorded(id, Some(summary));
        self.running.set(!self.activity_operations.borrow().is_empty());
        if !self.running.get() {
            self.clear_cancel();
        }
        self.update_indicator();
        self.rebuild_activity_popover(&self.activity_library.borrow());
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
        progress.set_stop_handler(Rc::new(move || requested_by_handler.set(true)));
        let button = progress.create_stop_button();

        button.emit_clicked();

        assert!(requested.get());
        assert!(!button.is_sensitive());
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn stopping_thumbnail_activity_finishes_report_as_stopped() {
        gtk::init().unwrap();
        let progress = OperationProgressUi::new();
        progress.begin_thumbnail_activity();
        progress.request_thumbnail_stop();
        let activity = progress.activity.borrow();
        let active = activity.active(std::path::Path::new(""));
        assert_eq!(active[0].label, "Stopping previews…");
        drop(activity);

        progress.finish_thumbnail_activity();

        assert_eq!(
            progress.activity.borrow().results(std::path::Path::new(""))[0].label,
            "Previews stopped"
        );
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
        let id = progress.activity.borrow_mut().begin(
            std::path::PathBuf::new(),
            activity::OperationKind::ThumbnailGeneration,
            "Creating previews".to_owned(),
        );
        progress.activity.borrow_mut().update(id, 3, Some(8), 0);
        progress.rebuild_activity_popover(std::path::Path::new(""));

        assert!(progress.activity_refresh_deferred.get());
        assert_eq!(progress.activity_list.first_child().unwrap(), initial);
        progress.set_activity_hovered(false);
        assert!(!progress.activity_refresh_deferred.get());
        assert_ne!(progress.activity_list.first_child().unwrap(), initial);
        window.close();
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn cleared_notification_opens_report_from_history() {
        gtk::init().unwrap();
        let progress = OperationProgressUi::new();
        let window = gtk::Window::new();
        window.set_child(Some(progress.slot()));
        window.present();
        let id = progress.begin_tracked(activity::OperationKind::Import, "Importing photos", 1);
        progress.finish_tracked(id, "1 photo imported");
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
        progress.render_activity_popover(std::path::Path::new(""));
        find_button("Show more").expect("history button after clear").emit_clicked();
        progress.render_activity_popover(std::path::Path::new(""));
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
        progress.activity_library.replace(library.clone());
        for report in activity::load_reports(&db, &library).unwrap() {
            progress.activity.borrow_mut().restore_result(report);
        }
        for failure in activity::load_failures(&db, &library).unwrap() {
            progress.activity.borrow_mut().restore(failure);
        }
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
        progress.render_activity_popover(&library);
        assert!(find_button("Clear").is_some());
        let cancelled = progress.confirm_clear_report_history(library.clone());
        assert!(!progress.activity_popover.is_visible(), "confirmation must not open behind the popover");
        cancelled.emit_by_name::<()>("response", &[&"cancel"]);
        activity::flush_persistence();
        let unchanged: i64 = db.query_row("SELECT COUNT(*) FROM operation_reports", [], |row| row.get(0)).unwrap();
        assert_eq!(unchanged, 2);
        let confirmed = progress.confirm_clear_report_history(library.clone());
        confirmed.emit_by_name::<()>("response", &[&"clear"]);
        activity::flush_persistence();
        assert!(progress.activity.borrow().report_history(&library).is_empty());
        assert!(progress.activity.borrow().failures(&library).is_empty());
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
        progress.load_failures(&connection);
        progress.record_failure(
            &connection,
            std::path::Path::new("/photos/broken.jpg"),
            "invalid image data",
            "import",
            "corrupt",
        );
        assert_eq!(
            progress
                .activity
                .borrow()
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
    #[ignore = "requires a GTK display; run under xvfb-run"]
    fn idle_indicator_stays_visible_and_unread_action_is_conditional() {
        gtk::init().expect("GTK initialization");
        let progress = OperationProgressUi::new();
        progress.present();
        progress.hide_after(Duration::from_millis(1));
        assert!(
            progress.root().property::<bool>("visible"),
            "the indicator remains accessible while idle"
        );
        assert!(progress.button.is_visible());
        assert!(!progress.unread_badge.is_visible());
        let mut children = vec![progress.activity_list.clone().upcast::<gtk::Widget>()];
        while let Some(widget) = children.pop() {
            if let Ok(button) = widget.clone().downcast::<gtk::Button>() {
                assert_ne!(button.tooltip_text().as_deref(), Some("Mark all as read"));
            }
            let mut child = widget.first_child();
            while let Some(next) = child {
                child = next.next_sibling();
                children.push(next);
            }
        }
    }

    #[test]
    #[ignore = "requires a GTK display; run under Xvfb"]
    fn activity_popover_rendered_states() {
        gtk::init().expect("GTK initialization");
        let state = std::env::var("PIC_ACTIVITY_VISUAL_STATE").unwrap_or_else(|_| "idle".into());
        let progress = OperationProgressUi::new();
        match state.as_str() {
            "active" => {
                let id = progress.begin_tracked(activity::OperationKind::LibraryRefresh, "Library refresh", 8);
                progress.update_tracked(id, 3, 8, "", 0);
            }
            "completed" => {
                let id = progress.begin_tracked(activity::OperationKind::LibraryRefresh, "Library refresh", 8);
                progress.finish_tracked(id, "Library refresh complete · 8 photos updated");
            }
            "failed" => {
                progress.activity.borrow_mut().fail(
                    std::path::PathBuf::new(),
                    "/photos/broken.jpg".into(),
                    "Invalid image data".into(),
                    activity::OperationKind::Import,
                    activity::FailureKind::Corrupt,
                );
                progress.update_indicator();
                progress.rebuild_activity_popover(std::path::Path::new(""));
                let mut child = progress.activity_list.first_child();
                while let Some(widget) = child {
                    if let Ok(expander) = widget.clone().downcast::<gtk::Expander>() {
                        expander.set_expanded(true);
                    }
                    child = widget.next_sibling();
                }
            }
            "idle" => {}
            other => panic!("unsupported visual state: {other}"),
        }

        let window = gtk::Window::new();
        window.set_default_size(900, 600);
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let search = gtk::SearchEntry::new();
        search.set_hexpand(true);
        toolbar.append(&search);
        toolbar.append(progress.slot());
        window.set_child(Some(&toolbar));
        window.present();
        progress.activity_popover.popup();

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
    }
}
