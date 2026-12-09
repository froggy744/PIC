const PROGRESS_THROTTLE: Duration = Duration::from_millis(100);
const FINISH_HIDE_AFTER: Duration = Duration::from_secs(4);
/// Search entry floor in the header; the status row yields before this shrinks.
const SEARCH_MIN_WIDTH: i32 = 180;
/// `search_area` spacing between the entry and the status row.
const SEARCH_GAP: i32 = 0;
const STATUS_WIDTH: i32 = 350;

/// The one status indicator (single row), embedded in the header title area
/// beside the search entry.
///
/// Shared by library refresh and long batch operations (multi-photo export,
/// bulk paste edits, bulk paste text & overlays). Refresh writes the label /
/// spinner / visibility directly; batch ops use `begin`/`update`/`finish`,
/// which also drive the inline progress bar and live `n / total` counts.
///
/// It lives in the header rather than above the grid so appearing/disappearing
/// never resizes the photo grid. Call sites toggle `root()`'s visible flag;
/// a separate `slot` wrapper is what sits in `search_area`, so a narrow-window
/// guard can hide the whole row without fighting those call sites.
///
/// Narrow windows degrade the status row before the search entry drops below
/// its 180px floor: full row → no progress bar → spinner + Stop + Close only → hide
/// the slot (the operation keeps running). See `watch_space`.
///
/// Visual refreshes are throttled so a 4000-item batch does not redraw the
/// GTK main loop thousands of times per second — except when the file counter
/// advances, which always repaints.
pub struct OperationProgressUi {
    /// Parent of `root`; mounted in `search_area`. Hidden only by the space
    /// guard, never by operation call sites.
    slot: gtk::Revealer,
    root: gtk::Box,
    spinner: gtk::Spinner,
    label: gtk::Label,
    bar: gtk::ProgressBar,
    stop: gtk::Button,
    dismiss: gtk::Button,
    last_paint: Cell<Option<Instant>>,
    last_done: Cell<usize>,
    // Incrementing this token invalidates old auto-hide callbacks without
    // removing a GLib SourceId that may already have dispatched.
    notice_generation: Rc<Cell<u64>>,
    running: Cell<bool>,
    /// Space guard hid the bar; restore it when room returns if still running.
    bar_suppressed: Cell<bool>,
    dismissed: Rc<Cell<bool>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    activity: Rc<std::cell::RefCell<activity::ActivityManager>>,
    activity_popover: gtk::Popover,
    activity_list: gtk::Box,
    activity_library: std::cell::RefCell<std::path::PathBuf>,
    activity_operations: std::cell::RefCell<Vec<activity::ActivityId>>,
    background_operation: Cell<Option<activity::ActivityId>>,
    thumbnail_operation: Cell<Option<activity::ActivityId>>,
    retry_handler: std::cell::RefCell<Option<Rc<dyn Fn(std::path::PathBuf)>>>,
    locate_handler: std::cell::RefCell<Option<Rc<dyn Fn(std::path::PathBuf)>>>,
    activity_load_generation: Cell<u64>,
}

impl OperationProgressUi {
    pub fn new() -> Rc<Self> {
        let slot = gtk::Revealer::new();
        slot.set_transition_type(gtk::RevealerTransitionType::SlideLeft);
        slot.set_transition_duration(180);
        slot.set_valign(gtk::Align::Center);
        slot.set_reveal_child(false);

        let root = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        root.set_size_request(STATUS_WIDTH, -1);
        root.add_css_class("operation-progress");
        root.set_margin_start(0);
        root.set_margin_end(0);
        root.set_margin_top(0);
        root.set_margin_bottom(0);
        root.set_valign(gtk::Align::Center);
        root.set_visible(false);

        let spinner = gtk::Spinner::new();
        spinner.set_spinning(false);
        root.append(&spinner);

        let label = gtk::Label::new(Some("Refreshing library…"));
        label.set_xalign(0.0);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        // The row's width request sets its allocation, not the changing text.
        // Keep the label's measured width tiny, then let hexpand fill the row
        // and ellipsize within that allocation.
        label.set_max_width_chars(1);
        label.set_width_chars(1);
        label.set_hexpand(true);
        root.append(&label);

        // Inline fraction bar for batch ops only; hidden for plain refresh
        // text. The space guard also hides it before the search entry shrinks.
        let bar = gtk::ProgressBar::new();
        bar.set_show_text(false);
        bar.set_valign(gtk::Align::Center);
        bar.set_visible(false);
        root.append(&bar);

        let stop = gtk::Button::from_icon_name("media-playback-stop-symbolic");
        stop.set_tooltip_text(Some("Stop the current operation"));
        stop.add_css_class("flat");
        root.append(&stop);

        let dismiss = gtk::Button::from_icon_name("window-close-symbolic");
        dismiss.set_tooltip_text(Some("Dismiss notification"));
        dismiss.add_css_class("flat");
        root.append(&dismiss);

        let activity_popover = gtk::Popover::new();
        activity_popover.set_has_arrow(true);
        activity_popover.add_css_class("menu");
        let activity_list = gtk::Box::new(gtk::Orientation::Vertical, 6);
        activity_list.set_margin_top(12);
        activity_list.set_margin_bottom(12);
        activity_list.set_margin_start(12);
        activity_list.set_margin_end(12);
        activity_list.set_size_request(300, -1);
        let activity_scroll = gtk::ScrolledWindow::new();
        activity_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        activity_scroll.set_min_content_width(320);
        activity_scroll.set_max_content_height(420);
        activity_scroll.set_child(Some(&activity_list));
        activity_popover.set_child(Some(&activity_scroll));
        activity_popover.set_parent(&root);
        let open_activity = gtk::GestureClick::new();
        let popover_for_click = activity_popover.clone();
        let root_for_click = root.clone();
        open_activity.connect_released(move |_, _, x, y| {
            let target = root_for_click.pick(x, y, gtk::PickFlags::DEFAULT);
            if target
                .as_ref()
                .is_some_and(|widget| !widget.is::<gtk::Button>())
            {
                popover_for_click.popup();
            }
        });
        root.add_controller(open_activity);

        slot.set_child(Some(&root));

        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        Rc::new(Self {
            slot,
            root,
            spinner,
            label,
            bar,
            stop,
            dismiss,
            last_paint: Cell::new(None),
            last_done: Cell::new(0),
            notice_generation: Rc::new(Cell::new(0)),
            running: Cell::new(false),
            bar_suppressed: Cell::new(false),
            dismissed: Rc::new(Cell::new(false)),
            cancel,
            activity: Rc::new(std::cell::RefCell::new(activity::ActivityManager::default())),
            activity_popover,
            activity_list,
            activity_library: std::cell::RefCell::new(std::path::PathBuf::new()),
            activity_operations: std::cell::RefCell::new(Vec::new()),
            background_operation: Cell::new(None),
            thumbnail_operation: Cell::new(None),
            retry_handler: std::cell::RefCell::new(None),
            locate_handler: std::cell::RefCell::new(None),
            activity_load_generation: Cell::new(0),
        })
    }

    /// Outer wrapper mounted in the header; hide/show `root()` for operations.
    pub fn slot(&self) -> &gtk::Revealer {
        &self.slot
    }

    pub fn root(&self) -> &gtk::Box {
        &self.root
    }

    pub fn spinner(&self) -> &gtk::Spinner {
        &self.spinner
    }

    pub fn label(&self) -> &gtk::Label {
        &self.label
    }

    pub fn stop(&self) -> &gtk::Button {
        &self.stop
    }

    pub fn is_running(&self) -> bool {
        self.running.get()
    }

    pub fn is_dismissed(&self) -> bool {
        self.dismissed.get()
    }

    pub fn load_failures(self: &Rc<Self>, connection: &rusqlite::Connection) {
        let library = crate::db::connection_path(connection).unwrap_or_default();
        self.activity_library.replace(library.clone());
        let generation = self.activity_load_generation.get().wrapping_add(1);
        self.activity_load_generation.set(generation);
        let (sender, receiver) = std::sync::mpsc::channel();
        let database = library.clone();
        std::thread::spawn(move || {
            let records = crate::db::open_existing(&database)
                .ok()
                .and_then(|connection| activity::load_failures(&connection, &database).ok())
                .unwrap_or_default();
            let _ = sender.send(records);
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if this.activity_load_generation.get() != generation {
                return glib::ControlFlow::Break;
            }
            let Ok(records) = receiver.try_recv() else {
                return glib::ControlFlow::Continue;
            };
            for record in records {
                this.activity.borrow_mut().restore(record);
            }
            let unread = this.activity.borrow().unread_count(&library);
            if unread > 0 {
                this.label.set_text(&format!("{unread} failed"));
                this.spinner.set_spinning(false);
                this.stop.set_visible(false);
                this.root.set_visible(true);
                this.slot.set_reveal_child(true);
            }
            this.rebuild_activity_popover(&library);
            glib::ControlFlow::Break
        });
    }

    pub fn set_retry_handler(&self, handler: Rc<dyn Fn(std::path::PathBuf)>) {
        self.retry_handler.replace(Some(handler));
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub fn set_locate_handler(&self, handler: Rc<dyn Fn(std::path::PathBuf)>) {
        self.locate_handler.replace(Some(handler));
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub fn record_failure(
        &self,
        connection: &rusqlite::Connection,
        path: &std::path::Path,
        reason: &str,
        operation: &str,
        kind: &str,
    ) {
        self.record_failure_batch(
            connection,
            &[(path.to_path_buf(), reason.to_owned(), kind.to_owned())],
            operation,
        );
    }

    pub fn record_failure_batch(
        &self,
        _connection: &rusqlite::Connection,
        failures: &[(std::path::PathBuf, String, String)],
        operation: &str,
    ) {
        if failures.is_empty() {
            return;
        }
        let library = self.activity_library.borrow().clone();
        let operation_kind = match operation {
            "import" => activity::OperationKind::Import,
            "refresh" => activity::OperationKind::LibraryRefresh,
            "thumbnail" => activity::OperationKind::ThumbnailGeneration,
            _ => activity::OperationKind::Other(operation.to_owned()),
        };
        let records = failures
            .iter()
            .map(|(path, reason, kind)| {
                let failure_kind = match kind.as_str() {
                    "offline" => activity::FailureKind::Offline,
                    "missing" => activity::FailureKind::Missing,
                    "corrupt" => activity::FailureKind::Corrupt,
                    "cancelled" => activity::FailureKind::Cancelled,
                    _ => activity::FailureKind::Processing,
                };
                self.activity
                    .borrow_mut()
                    .fail(
                        library.clone(),
                        path.clone(),
                        reason.clone(),
                        operation_kind.clone(),
                        failure_kind,
                    )
                    .clone()
            })
            .collect::<Vec<_>>();
        activity::persist_many_async(library.clone(), records);
        self.label.set_text(&format!(
            "{} · {} failed",
            operation,
            self.activity.borrow().unread_count(&library)
        ));
        self.root.set_visible(true);
        self.slot.set_reveal_child(true);
        self.rebuild_activity_popover(&library);
    }

    pub fn resolve_failure(
        &self,
        _connection: &rusqlite::Connection,
        path: &std::path::Path,
        operation: &str,
    ) {
        let library = self.activity_library.borrow().clone();
        let kind = match operation {
            "thumbnail" => activity::OperationKind::ThumbnailGeneration,
            "import" => activity::OperationKind::Import,
            _ => activity::OperationKind::Other(operation.to_owned()),
        };
        let key = activity::failure_key(&library, path, &kind);
        self.activity.borrow_mut().resolve(&key);
        activity::resolve_async(library.clone(), key);
        self.rebuild_activity_popover(&library);
    }

    pub fn resolve_photo_failures(
        &self,
        _connection: &rusqlite::Connection,
        paths: &[std::path::PathBuf],
    ) {
        let library = self.activity_library.borrow().clone();
        for path in paths {
            for operation in [
                activity::OperationKind::Import,
                activity::OperationKind::LibraryRefresh,
            ] {
                let key = activity::failure_key(&library, path, &operation);
                self.activity.borrow_mut().resolve_if_present(&key);
            }
        }
        activity::resolve_photos_async(library.clone(), paths.to_vec());
        self.rebuild_activity_popover(&library);
    }

    pub fn begin_background(&self, name: &str, operation: &str) {
        if self.background_operation.get().is_some() {
            return;
        }
        let kind = match operation {
            "import" => activity::OperationKind::Import,
            "refresh" => activity::OperationKind::LibraryRefresh,
            "thumbnail" => activity::OperationKind::ThumbnailGeneration,
            _ => activity::OperationKind::Other(operation.to_owned()),
        };
        let id = self.activity.borrow_mut().begin(
            self.activity_library.borrow().clone(),
            kind,
            name.to_owned(),
        );
        self.background_operation.set(Some(id));
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub fn finish_background(&self) {
        if let Some(id) = self.background_operation.take() {
            self.activity.borrow_mut().finish(id);
        }
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub fn begin_thumbnail_activity(&self) {
        if self.thumbnail_operation.get().is_some() {
            return;
        }
        let id = self.activity.borrow_mut().begin(
            self.activity_library.borrow().clone(),
            activity::OperationKind::ThumbnailGeneration,
            "Creating previews".to_owned(),
        );
        self.thumbnail_operation.set(Some(id));
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub fn finish_thumbnail_activity(&self) {
        if let Some(id) = self.thumbnail_operation.take() {
            self.activity.borrow_mut().finish(id);
        }
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    fn rebuild_activity_popover(&self, library: &std::path::Path) {
        while let Some(child) = self.activity_list.first_child() {
            self.activity_list.remove(&child);
        }
        let active = self
            .activity
            .borrow()
            .active(library)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let active_title = gtk::Label::new(Some("Active activity"));
        active_title.add_css_class("heading");
        active_title.set_xalign(0.0);
        self.activity_list.append(&active_title);
        if active.is_empty() {
            let idle = gtk::Label::new(Some("No background activity"));
            idle.set_xalign(0.0);
            self.activity_list.append(&idle);
        }
        for op in active {
            let label = gtk::Label::new(Some(&op.label));
            label.set_xalign(0.0);
            self.activity_list.append(&label);
        }
        let results = self
            .activity
            .borrow()
            .results(library)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let results_title = gtk::Label::new(Some("Recent activity"));
        results_title.add_css_class("heading");
        results_title.set_xalign(0.0);
        self.activity_list.append(&results_title);
        for result in results {
            let timestamp = format_timestamp(result.finished_at);
            let label = gtk::Label::new(Some(&format!("{} · {timestamp}", result.label)));
            label.set_xalign(0.0);
            self.activity_list.append(&label);
        }
        let title = gtk::Label::new(Some("Recent failures"));
        title.add_css_class("heading");
        title.set_xalign(0.0);
        self.activity_list.append(&title);
        let records: Vec<_> = self
            .activity
            .borrow()
            .failures(library)
            .into_iter()
            .cloned()
            .collect();
        if records.is_empty() {
            let empty = gtk::Label::new(Some("No recent failures"));
            empty.set_xalign(0.0);
            self.activity_list.append(&empty);
        }
        for record in records.into_iter().rev().take(12) {
            let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
            let name = record
                .path
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or("Unknown photo");
            let summary = gtk::Label::new(Some(&format!("{name} · {}", record.reason)));
            summary.set_xalign(0.0);
            summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
            summary.set_tooltip_text(Some(&record.path.display().to_string()));
            row.append(&summary);
            let actions = gtk::Box::new(gtk::Orientation::Vertical, 2);
            let locate = gtk::Button::with_label("Locate Photo");
            locate.add_css_class("flat");
            let locate_path = record.path.clone();
            let locate_handler = self.locate_handler.clone();
            locate.connect_clicked(move |_| {
                if let Some(handler) = locate_handler.borrow().as_ref() {
                    handler(locate_path.clone());
                }
            });
            if self.locate_handler.borrow().is_none() {
                locate.set_sensitive(false);
            }
            actions.append(&locate);
            let folder = gtk::Button::with_label("Open Containing Folder");
            folder.add_css_class("flat");
            let folder_path = record.path.parent().map(std::path::Path::to_path_buf);
            folder.connect_clicked(move |_| {
                if let Some(path) = &folder_path {
                    let _ = gio::AppInfo::launch_default_for_uri(
                        &gio::File::for_path(path).uri(),
                        None::<&gio::AppLaunchContext>,
                    );
                }
            });
            actions.append(&folder);
            let retry = gtk::Button::with_label("Retry");
            retry.add_css_class("flat");
            let retry_path = record.path.clone();
            let retry_handler = self.retry_handler.clone();
            let is_thumbnail = record.operation == activity::OperationKind::ThumbnailGeneration;
            retry.connect_clicked(move |_| {
                if is_thumbnail {
                    crate::thumbnail::retry_priority(retry_path.to_string_lossy().into_owned());
                } else if let Some(handler) = retry_handler.borrow().as_ref() {
                    handler(retry_path.clone());
                }
            });
            if !is_thumbnail && self.retry_handler.borrow().is_none() {
                retry.set_sensitive(false);
            }
            actions.append(&retry);
            let copy = gtk::Button::with_label("Copy Error");
            copy.add_css_class("flat");
            let reason = format!("{}: {}", record.path.display(), record.reason);
            copy.connect_clicked(move |button| {
                if let Some(display) = gtk::gdk::Display::default() {
                    display.clipboard().set_text(&reason);
                }
                button.set_tooltip_text(Some("Copied"));
            });
            actions.append(&copy);
            row.append(&actions);
            let timestamp = format_timestamp(record.timestamp);
            let details = gtk::Label::new(Some(&format!(
                "{}\n{} · {} · {}\n{}",
                record.path.display(),
                record.reason,
                record.operation.key(),
                record.kind.key(),
                timestamp
            )));
            details.set_xalign(0.0);
            details.set_wrap(true);
            row.append(&details);
            let expander = gtk::Expander::new(Some(name));
            expander.set_child(Some(&row));
            self.activity_list.append(&expander);
        }
        let acknowledge = gtk::Button::with_label("Mark failures as read");
        acknowledge.add_css_class("flat");
        let manager = self.activity.clone();
        let lib = library.to_path_buf();
        let popover = self.activity_popover.clone();
        let label = self.label.clone();
        let root = self.root.clone();
        let slot = self.slot.clone();
        acknowledge.connect_clicked(move |_| {
            manager.borrow_mut().acknowledge(&lib);
            let unread = manager.borrow().unread_count(&lib);
            label.set_text(if unread == 0 {
                "Activity"
            } else {
                "Activity · unread"
            });
            root.set_visible(true);
            slot.set_reveal_child(true);
            activity::acknowledge_async(lib.clone());
            popover.popdown();
        });
        self.activity_list.append(&acknowledge);
    }

    /// Watch header space next to the search entry and degrade the status row
    /// before the entry would drop below its 180px floor. The operation itself
    /// is unaffected: hiding `slot` only changes what is drawn.
    pub fn watch_space(self: &Rc<Self>, search_area: &gtk::Box) {
        let weak = Rc::downgrade(self);
        search_area.add_tick_callback(move |area, _| {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            this.apply_space_guard(area.width());
            glib::ControlFlow::Continue
        });
    }

    /// Degradation ladder, re-evaluated every frame while the header lays out:
    /// full row → no bar → spinner + Stop + Close only → hide the slot.
    fn apply_space_guard(&self, available: i32) {
        if self.dismissed.get() {
            self.slot.set_reveal_child(false);
            return;
        }
        // Idle: reset so the next operation starts with the full row.
        // Read the `visible` property (not `is_visible`) — the latter is false
        // whenever an ancestor such as `slot` is hidden.
        if !self.root.property::<bool>("visible") {
            self.slot.set_reveal_child(false);
            if !self.label.is_visible() {
                self.label.set_visible(true);
            }
            if self.bar_suppressed.get() {
                self.bar_suppressed.set(false);
                if self.running.get() {
                    self.bar.set_visible(true);
                }
            }
            return;
        }

        let budget = available.saturating_sub(SEARCH_MIN_WIDTH + SEARCH_GAP);
        // GtkBox adds these margins to its measured minimum. Reserve them
        // before setting the width request, or the panel exceeds its budget
        // and the guard hides it even in an otherwise roomy header.
        let content_budget =
            budget.saturating_sub(self.root.margin_start() + self.root.margin_end());
        self.root
            .set_width_request(content_budget.min(STATUS_WIDTH).max(0));

        // What the operation wants right now (bar may have been suppressed).
        let bar_wanted = if self.bar_suppressed.get() {
            self.running.get()
        } else {
            self.bar.is_visible()
        };

        // Stage 1: full row (label + bar as the operation left it).
        if !self.label.is_visible() {
            self.label.set_visible(true);
        }
        if bar_wanted != self.bar.is_visible() {
            self.bar.set_visible(bar_wanted);
        }
        self.bar_suppressed.set(false);
        if self.fits(budget) {
            self.slot.set_reveal_child(true);
            return;
        }

        // Stage 2: drop the progress bar (largest fixed min-width).
        if self.bar.is_visible() {
            self.bar.set_visible(false);
        }
        self.bar_suppressed.set(true);
        if self.fits(budget) {
            self.slot.set_reveal_child(true);
            return;
        }

        // Stage 3: spinner + Stop + Close only.
        if self.label.is_visible() {
            self.label.set_visible(false);
        }
        if self.fits(budget) {
            self.slot.set_reveal_child(true);
            return;
        }

        // Stage 4: no room even for the controls; hide the row only.
        self.slot.set_reveal_child(false);
    }

    fn fits(&self, budget: i32) -> bool {
        let (min, ..) = self.root.measure(gtk::Orientation::Horizontal, -1);
        min <= budget
    }

    pub fn connect_dismiss(&self) {
        let slot = self.slot.clone();
        let dismissed = self.dismissed.clone();
        self.dismiss.connect_clicked(move |_| {
            dismissed.set(true);
            slot.set_reveal_child(false);
        });
    }

    pub fn present(&self) {
        self.dismissed.set(false);
        self.show_if_not_dismissed();
    }

    /// Reveal status for a newly observed job without overriding a dismissal
    /// made while that job was already running.
    pub fn show_if_not_dismissed(&self) {
        self.cancel_hide();
        if self.dismissed.get() {
            return;
        }
        self.slot.set_reveal_child(true);
        self.root.set_visible(true);
    }

    pub fn hide_after(self: &Rc<Self>, delay: Duration) {
        self.cancel_hide();
        let generation = self.notice_generation.get();
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(delay, move || {
            let Some(this) = weak.upgrade() else {
                return;
            };
            // A replacement notice always advances the token; expired
            // callbacks must never dismiss a more recent operation.
            if this.notice_generation.get() == generation {
                this.root.set_visible(false);
                this.slot.set_reveal_child(false);
            }
        });
    }

    /// Shared flag polled by background workers. Cleared by `begin`.
    pub fn cancel_flag(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        self.cancel.clone()
    }

    pub fn request_cancel(&self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if self.running.get() {
            self.stop.set_sensitive(false);
            self.label.set_text("Stopping…");
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn clear_cancel(&self) {
        self.cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.stop.set_sensitive(true);
    }

    fn cancel_hide(&self) {
        // Invalidate pending auto-hide callbacks rather than calling
        // SourceId::remove(): removing an already-dispatched once-only
        // source panics, even when the panic is caught.
        self.notice_generation
            .set(self.notice_generation.get().wrapping_add(1));
    }

    pub fn begin(&self, name: &str, total: usize) {
        let kind = if name.to_lowercase().contains("export") {
            activity::OperationKind::Export
        } else if name.to_lowercase().contains("metadata") {
            activity::OperationKind::MetadataIndex
        } else {
            activity::OperationKind::Other(name.to_owned())
        };
        let id = self.activity.borrow_mut().begin(
            self.activity_library.borrow().clone(),
            kind,
            name.to_owned(),
        );
        self.activity_operations.borrow_mut().push(id);
        self.cancel_hide();
        self.dismissed.set(false);
        self.slot.set_reveal_child(true);
        self.clear_cancel();
        self.running.set(true);
        let total = total.max(1);
        self.label.set_tooltip_text(None);
        self.label.set_text(&format!(
            "{name} · {} / {}",
            format_count(0),
            format_count(total)
        ));
        self.bar.set_fraction(0.0);
        self.bar.set_visible(true);
        self.spinner.set_spinning(true);
        self.stop.set_visible(true);
        self.stop.set_sensitive(true);
        self.root.set_visible(true);
        self.last_paint.set(Some(Instant::now()));
        self.last_done.set(0);
        self.rebuild_activity_popover(&self.activity_library.borrow());
    }

    pub fn update(&self, name: &str, done: usize, total: usize, filename: &str, failed: usize) {
        if let Some(id) = self.activity_operations.borrow().last().copied() {
            self.activity.borrow_mut().update(id, done as u64);
        }
        let total = total.max(1);
        let done = done.min(total);
        let finished = done >= total;
        // Always repaint when the file counter advances so multi-export shows
        // a live `n / total`. Time-throttle only identical-count spam.
        let count_changed = self.last_done.get() != done;
        if !finished && !count_changed {
            if let Some(last) = self.last_paint.get() {
                if last.elapsed() < PROGRESS_THROTTLE {
                    return;
                }
            }
        }
        self.last_done.set(done);
        self.last_paint.set(Some(Instant::now()));
        if !self.root.is_visible() {
            self.label.set_text(name);
            self.root.set_visible(true);
        }
        let percent = done * 100 / total;
        let mut text = format!(
            "{name} · {} / {} · {percent}%",
            format_count(done),
            format_count(total)
        );
        if !filename.is_empty() {
            text.push_str("    ");
            text.push_str(filename);
        }
        if failed > 0 {
            text.push_str(&format!("    ({failed} failed)"));
        }
        self.label.set_tooltip_text(Some(&text));
        self.label.set_text(&format!(
            "{name} · {} / {}",
            format_count(done),
            format_count(total)
        ));
        self.bar.set_fraction(done as f64 / total as f64);
        self.bar.set_visible(true);
    }

    /// End a batch operation without scheduling the status row to hide.
    ///
    /// Used when another foreground operation immediately takes over the same
    /// header status surface (for example SD-card copy -> library scan).
    pub fn handoff(&self, summary: &str) {
        if let Some(id) = self.activity_operations.borrow_mut().pop() {
            self.activity
                .borrow_mut()
                .finish_with_summary(id, Some(summary));
        }
        self.rebuild_activity_popover(&self.activity_library.borrow());
        self.cancel_hide();
        self.running.set(false);
        self.clear_cancel();
        self.label.set_tooltip_text(None);
        self.label.set_text(summary);
        self.bar.set_fraction(1.0);
        self.bar.set_visible(false);
        self.spinner.set_spinning(true);
        // The next library scan reuses this same Stop button.
        self.stop.set_sensitive(true);
        self.stop.set_visible(true);
        self.root.set_visible(true);
        self.last_paint.set(Some(Instant::now()));
        self.last_done.set(0);
    }

    pub fn finish(&self, name: &str, summary: &str) {
        if let Some(id) = self.activity_operations.borrow_mut().pop() {
            self.activity
                .borrow_mut()
                .finish_with_summary(id, Some(summary));
        }
        self.rebuild_activity_popover(&self.activity_library.borrow());
        self.cancel_hide();
        self.running.set(false);
        self.clear_cancel();
        // Summary already carries the outcome ("Export complete — 3 exported").
        if summary.is_empty() {
            self.label.set_text(name);
        } else {
            self.label.set_text(summary);
        }
        self.bar.set_fraction(1.0);
        self.bar.set_visible(false);
        self.spinner.set_spinning(false);
        self.stop.set_sensitive(false);
        self.stop.set_visible(false);
        self.label.set_tooltip_text(None);
        self.root.set_visible(true);
        self.last_paint.set(Some(Instant::now()));
        self.last_done.set(0);
        let weak_root = self.root.downgrade();
        let weak_slot = self.slot.downgrade();
        let generation = self.notice_generation.get();
        let current_generation = Rc::clone(&self.notice_generation);
        glib::timeout_add_local_once(FINISH_HIDE_AFTER, move || {
            if current_generation.get() != generation {
                return;
            }
            if let Some(root) = weak_root.upgrade() {
                root.set_visible(false);
            }
            if let Some(slot) = weak_slot.upgrade() {
                slot.set_reveal_child(false);
            }
        });
    }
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
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| timestamp.to_string())
}

#[cfg(test)]
mod progress_timer_regression_tests {
    use super::*;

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
        let mut labels = Vec::new();
        let mut child = progress.activity_list.first_child();
        while let Some(widget) = child {
            if let Ok(label) = widget.clone().downcast::<gtk::Label>() {
                labels.push(label.text().to_string());
            }
            child = widget.next_sibling();
        }
        assert!(labels.iter().any(|label| label == "Active activity"));
        assert!(labels.iter().any(|label| label == "Recent activity"));
        assert!(labels.iter().any(|label| label == "Recent failures"));
        let mut top = progress.activity_list.first_child();
        while let Some(widget) = top {
            if let Ok(expander) = widget.clone().downcast::<gtk::Expander>() {
                expander.set_expanded(true);
            }
            top = widget.next_sibling();
        }
        let mut stack = vec![progress.activity_list.clone().upcast::<gtk::Widget>()];
        let mut buttons = Vec::new();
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
        let button_labels = buttons
            .iter()
            .filter_map(gtk::Button::label)
            .collect::<Vec<_>>();
        for expected in [
            "Retry",
            "Locate Photo",
            "Open Containing Folder",
            "Copy Error",
        ] {
            assert!(
                button_labels.iter().any(|label| label.as_str() == expected),
                "missing {expected}; found {button_labels:?}"
            );
        }
        buttons
            .iter()
            .find(|button| button.label().as_deref() == Some("Retry"))
            .unwrap()
            .emit_clicked();
        buttons
            .iter()
            .find(|button| button.label().as_deref() == Some("Locate Photo"))
            .unwrap()
            .emit_clicked();
        assert!(retried.get());
        assert!(located.get());
    }

    #[test]
    #[ignore = "requires a GTK display; run under xvfb-run"]
    fn expired_auto_hide_does_not_panic_or_hide_new_notification() {
        gtk::init().expect("GTK initialization");
        let progress = OperationProgressUi::new();
        let drain = |duration: Duration| {
            let context = glib::MainContext::default();
            let until = Instant::now() + duration;
            while Instant::now() < until {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        };

        progress.present();
        progress.hide_after(Duration::from_millis(1));
        drain(Duration::from_millis(30));
        assert!(
            !progress.root().property::<bool>("visible"),
            "expired notification must hide"
        );

        // The old one-shot source no longer exists. It previously remained
        // in hide_source and caused a SourceId::remove panic here.
        progress.present();
        progress.hide_after(Duration::from_millis(10));
        progress.present();
        drain(Duration::from_millis(30));
        assert!(
            progress.root().property::<bool>("visible"),
            "an expired callback must not dismiss the replacement notice"
        );

        // finish() also schedules a one-shot timeout. A later hide_after()
        // must invalidate it without trying to remove a stale GLib ID.
        progress.finish("Export", "Export complete");
        progress.hide_after(Duration::from_millis(1));
        drain(Duration::from_millis(30));
        assert!(!progress.root().property::<bool>("visible"));
        progress.present();
        assert!(progress.root().property::<bool>("visible"));
    }
}
