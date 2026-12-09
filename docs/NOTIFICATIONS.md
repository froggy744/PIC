# Desktop notifications

## Findings

PIC currently creates an `adw::Application` with ID `io.github.froggy744.PIC` in `src/main.rs`, but does not call `GApplication::send_notification`, construct `GNotification`, or implement the freedesktop notification D-Bus client. The existing “notification” panel beside Search is in-app progress UI (`src/window/build.rs`); scan completion text is derived in `src/window/scan_view.rs::completion_message`. Refresh can report a failed count, but this is a transient summary and does not expose which files failed. Thumbnail generation also happens outside a scan (the thumbnail worker/cache pipeline), so scan-only completion cannot represent all thumbnail failures.

On a normal desktop session, applications submit notifications to the session notification service at `org.freedesktop.Notifications` over the session D-Bus. The server owns presentation and returns a server notification ID; it can emit action and dismissal signals. In GNOME Wayland, GNOME Shell provides that desktop notification experience. Applications should use the toolkit/application API rather than implement compositor-specific Wayland surfaces or manually speak the protocol.

For a GTK/GIO application, `GNotification` is the portable notification value (title/body, icon, priority, buttons and default action); `GApplication::send_notification(id, notification)` sends it on the application's behalf. GApplication uses the application ID to associate notifications with the app and its desktop entry. A stable non-null application ID is required. A non-null application-level notification ID lets a later send replace the same logical notification and lets the app withdraw it; reuse of an ID replaces and re-shows it. Notifications may persist beyond process exit, and activation can D-Bus-activate the app, provided desktop integration is installed. The API does not guarantee display.

The freedesktop.org protocol distinguishes its server-assigned uint32 notification IDs from the application's logical replacement key. `Notify` returns the server ID; passing that ID to a later `Notify` replaces it. The protocol supports actions as key/label pairs and sends action invocation signals to the client. Server capabilities are discoverable, and clients must not assume optional capabilities such as persistence, markup, images, or action presentation. Expiration is server-controlled; timeout 0 requests no automatic expiration, but durable storage still depends on server support. GNOME settings let users control an application's notification delivery; apps cannot assume permission or visible presentation.

## PIC architecture and implementation

PIC keeps desktop notifications and the in-app Activity surface separate. The app still does not send GNOME desktop notifications; the requested implementation is entirely in-app.

The existing `OperationProgressUi` in `src/window/operation_progress.rs` remains the sole header indicator beside Search. Its existing header slot and width are preserved. The indicator opens a compact native `GtkPopover` showing active work, recent results and failure records. `src/window/activity.rs` owns typed transient operation state and library-scoped failure state; it deduplicates by library, path and operation. Active progress, unread state and durable failure history are independent, so acknowledging failures clears unread markers but retains history.

The library SQLite catalog owns the `activity_failures` table. Each row stores its key, full source path, reason, operation, failure classification, timestamp, unread state and resolved state. Reads happen when a library opens or switches. Writes, acknowledgements and resolutions are serialized through a background persistence worker and drained on application shutdown. The table lives in each library database, so switching libraries naturally isolates records.

`ScanEvent::Failed` is adapted by `src/window/scan_view.rs` and `src/window/scan_view_widgets.rs`; import and refresh failures retain per-file details. Error text is classified into offline, missing, corrupt, cancelled or processing categories. The existing priority thumbnail workers in `src/thumbnail.rs` report actual failed generation results through a drained event queue, independent of scanning. Cache hits and unavailable sources are rejected before queueing. The scan UI timer aggregates the priority queue and waits 350 ms before showing standalone thumbnail activity to suppress brief flashes; there is no thumbnail percentage. Worker counts, priority ordering and cache ownership are unchanged.

Failure rows expand to show path, reason, operation type, failure classification and timestamp, with Copy Error, Locate Photo, Open Containing Folder and Retry actions. Thumbnail retries clear the failed marker and use the existing priority queue; import/refresh retry requeues the containing folder through the existing scan coordinator. Successful thumbnail retries resolve their matching failure records. Successfully indexed import and refresh photos resolve matching prior failures.

## Verification

The implementation was checked with `cargo check --locked`. Focused tests passed for the activity model and SQLite persistence worker (4, including FIFO shutdown and persisted final state), scan reducer behavior (30), thumbnail priority queue/concurrency rules (13), and Xvfb GTK popover construction/content/action-dispatch tests. The popover was rendered at 1920×1080 and visually reviewed in idle, active, completed and expanded-failure states. Its `ScrolledWindow` propagates natural height, requests 304 px of content width (320 px outer popover), and caps content height at 420 px; the reviewed states fit without a scrollbar. Empty sections are omitted, and the idle popover shows a single empty-state message and the activity-history link. The GTK tests emit the known Mesa DRI3 warning under software Xvfb.

Performance review found no extra work on the cache-hit path: cache hits still return before priority queue setup. Successful thumbnail generation adds only a local optional error slot; the failure mutex, error formatting and database persistence queue are touched only on failures. Thumbnail failure bursts are persisted in one transaction and refresh the popover once per drained batch. Priority worker count, queue ordering and cache ownership remain unchanged. No numeric before/after benchmark was available for this feature; the repository has no focused thumbnail activity benchmark.

## Limitations

Recent successful activity summaries are in-memory and disappear on restart; durable history is retained for failures only. A thumbnail failure is reported only when the priority worker receives a real processing/decode failure; offline and unavailable sources remain suppressed under PIC's existing availability rules. GNOME desktop notifications, app-level permissions, notification persistence and OS-level actions are not implemented in this stage.

## Primary references

- PIC application construction and ID: [`src/main.rs`](../src/main.rs) (`adw::Application::new`).
- PIC scan completion and current failure summary: [`src/window/scan_view.rs`](../src/window/scan_view.rs) (`completion_message`, `ScanEvent::Finished`).
- PIC in-app progress/status panel and scan orchestration: [`src/window/build.rs`](../src/window/build.rs).
- [GNOME developer documentation: Using Notifications](https://developer.gnome.org/documentation/tutorials/notifications.html) — recommends GNotification and explains desktop-entry association/activation.
- [GIO `GApplication.send_notification`](https://docs.gtk.org/gio/method.Application.send_notification.html) — app ID, delivery caveat, persistence, replacement and withdrawal semantics.
- [GIO `GNotification`](https://docs.gtk.org/gio/class.Notification.html) — content, priority, buttons and action API.
- [GIO `GApplication`](https://docs.gtk.org/gio/class.Application.html) — application lifecycle, actions and notification methods.
- [Desktop Notifications Specification 1.3](https://specifications.freedesktop.org/notification/latest-single/) — session D-Bus interface, IDs, actions, hints, capabilities and expiration.
- [GNOME Help: Notifications and the notification list](https://help.gnome.org/gnome-help/shell-notifications.html) — user-facing notification list and controls.
