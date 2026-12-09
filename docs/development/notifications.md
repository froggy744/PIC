# Activity notifications and operation reports

Verified against `feature/background-activity-system` on 2026-12-09. This describes the code on this branch; it has not been merged into `main`.

## What appears in PIC

The permanent **Activity** button opens a popover for the current library. While work is active, its icon becomes a spinner; a badge counts unread, unresolved failures (shown as `9+` above nine). The recent view shows active work, the latest completed operation, and the latest unresolved failure. **Show more** opens the history view with completed operations and failure history. Clicking a completed operation opens its **Operation Report** window. Opening the popover starts in the recent view, even if the previous opening showed history.

A failure row shows its reason, photo path, and category (`offline`, `missing`, `corrupt`, `cancelled`, or `processing`). It offers **Locate photo**, **Open containing folder**, **Retry**, and **Copy error** when the action applies (see [Failure actions](#failure-actions)). **Mark all as read** removes the unread badge without deleting failures.

Each running operation that can be stopped shows its own **Stop**: scans, previews, card import, export and metadata indexing. Stop affects only that operation; starting another operation never cancels or un-cancels it. After Stop the button stays greyed until the operation ends; a worker already inside a read or decode may finish that call first. Bulk edits have no Stop. While a refresh is preparing (before its first folder starts), the preparation row's Stop stops the scan job.

**Clear has two meanings, depending on the view:**

| Where Clear is pressed | Effect for the open library |
|---|---|
| Recent view, tooltip **Clear messages** | Dismisses completed notification rows and unresolved failure messages. Reports remain available through **Show more**. |
| Show more, tooltip **Clear history** | Opens a confirmation dialog with **Cancel** as the default. Confirming permanently deletes completed operation reports, their per-file rows, and all saved failure history. Active operations and their unfinished report headers remain. |

These actions affect the open library's database. A later failure or completed operation creates a new notification and report.

## Flow through the code

```mermaid
flowchart LR
    A[Scan, preview, card import, export, edit, mark, metadata producers] -->|begin| H[Operation handle]
    H --> S[ActivityState]
    S --> C[ActivityManager]
    C --> D[Persistence queue and SQLite worker]
    S --> V[ActivityView: rows, footer, badge]
    V --> E[Activity popover]
    D --> F[Library database]
    F --> G[Operation Report window]
    X[failure_actions] --> E
    X --> G
```

1. A producer calls `ActivityState::begin(kind, label, total)` ([`activity/operation.rs`](../../src/window/activity/operation.rs)) and gets an `Operation` bound to one id, one typed kind and the library open at that moment. Progress, file outcomes (`file`, `files`), failures with a known kind (`fail`), label changes and the summary (`finish`, or `handoff` when a scan continues the work) go through the handle. `finish` consumes it, so an operation ends exactly once; a handle dropped unfinished records “… · interrupted before it finished”, never a success. Each operation has its own cancel token and optional Stop action (`set_stop`, `cancel_token`). The scan timer ([`scan_view_widgets.rs`](../../src/window/scan_view_widgets.rs)) owns the scan job's operation and the priority-preview operation; export, card import, bulk edits, photo marks and metadata indexing own theirs. Failures that belong to no running operation use `ActivityState::record_failure`.
2. `ActivityState` holds the `ActivityManager` (the running operations of every library, and each library's failures, results and report history in its own state), the live stop controls and the scan job's preparation row. It tells its one listener after each change. [`OperationProgressUi`](../../src/window/operation_progress.rs) is that listener: it draws `ActivityIndicator` (spinner, badge, tooltip) and `ActivityView` ([`activity/view.rs`](../../src/window/activity/view.rs)), which decides the popover's rows, footer buttons and what Clear means, without GTK.
3. `ActivityManager` records every durable change through the `ReportRecorder` seam of [`activity/report_store.rs`](../../src/window/activity/report_store.rs), which owns all SQL on `operation_reports`, `operation_report_files` and `activity_failures`: the writes, retention, loading at library open, and the report window's pages, copy text and CSV rows. Its app adapter, `SqliteRecorder`, queues writes to one background thread. The thread opens the operation's library's SQLite database, batches adjacent file-result writes for the same report, and writes report headers, file rows, completion summaries, and failure state. File-row batches use transactions; a failed write is logged and marks the report incomplete. A completed operation says **Saving report…** until the recorder answers with the saved summary or an incomplete-report warning; while one is saving, the Activity UI collects answers every 50 ms. Tests use the in-memory adapter (`ActivityState::in_memory`). Database I/O for report pages and exports also runs off the GTK thread. The tables are declared in `db.rs` with their migrations.
4. The popover shows the open library's in-memory state. On library open or switch, it asynchronously restores finished reports and failures from that library's database. Operations keep the library they began in. A running export is not library work, so it stays in view with its Stop whichever library is open (`OperationKind::belongs_to_library`); its failures, result and report are still saved in the library it began in and appear there. The scan job's and the previews' operations finish with “Stopped on library switch”: leaving a library stops its scan job as Stop does, and pauses its unfinished network (SMB/NFS) imports, so they do not start again by themselves when that library is opened later. Closing the app still only interrupts them, so they resume at the next start. A scan replaced by another (a refresh preempting preview recovery) finishes with “Stopped · another scan started”.

The main source files are [`activity.rs`](../../src/window/activity.rs) for the manager, [`activity/report_store.rs`](../../src/window/activity/report_store.rs) for report and failure storage, [`activity/operation.rs`](../../src/window/activity/operation.rs) for the producer handle, [`activity/view.rs`](../../src/window/activity/view.rs) for what the popover shows, [`failure_actions.rs`](../../src/window/failure_actions.rs) for row actions, [`operation_progress.rs`](../../src/window/operation_progress.rs) for the Activity widgets, [`operation_report.rs`](../../src/window/operation_report.rs) for report viewing/export, [`operation_outcome.rs`](../../src/operation_outcome.rs) for file-result vocabulary, and [`db.rs`](../../src/db.rs) for the schema.

Operation kinds are typed (`OperationKind`) and stored by key: `import`, `refresh`, `thumbnail`, `export`, `metadata`, `card-import`, `edit-batch`, `photo-marks`.

## Stored data and counts

Each library database has three relevant tables:

| Table | Contents |
|---|---|
| `operation_reports` | Operation ID, kind, name, start/finish times, summary, completed and failed counts, dismissal state. |
| `operation_report_files` | One final outcome and reason per `(report_id, path)`. Deleting a report cascades to its file rows. |
| `activity_failures` | One record per library, path, and operation kind, with reason, category, timestamp, unread/resolved/dismissed flags. Repeated failures for the same key update that record and make it unread again. |

File outcomes are `imported`, `updated`, `skipped`, `created`, `exported`, `copied`, and `failed`, with a fallback for other keys. On completion, SQLite computes the report's completed and failed counts from its file rows; `skipped` is counted when the report is opened. The recorder retains the latest 200 finished reports in the database, except older reports tied to unresolved failures. It also retains at most 500 resolved failure records. The in-memory recent-results list is capped at 12; the history list is restored from the database and may temporarily contain more entries in a long-running session than the database's retention limit.

## Operation Report window

The report opens from a completed operation row and shows its summary and per-file results. Results load in pages of 100. Search matches path or reason without case sensitivity; the status menu filters by outcome. **Copy report** copies all rows as tab-separated text. **Export** writes CSV; when a filter or search is active, the user can choose all results or just the filtered selection. CSV includes filename, full path, status, reason, operation, library, and start/finish timestamps. Each row offers the same actions as an Activity failure row.

## Failure actions

[`failure_actions::offer`](../../src/window/failure_actions.rs) decides a row's actions from its operation kind, outcome and path, for both the Activity popover and the report window:

| Action | Offered when | Does |
|---|---|---|
| Locate photo | The path is a library photo: not an exported file, not a card-import source | Finds the photo in its folder |
| Open containing folder | The path has a folder | Opens it; `smb://` and `nfs://` folders open by URI, an unavailable (offline) folder logs the error |
| Retry | A failed preview, import or refresh | Resolves the failure, then queues the photo's priority preview (previews) or rescans its catalogued folder (import, refresh) |
| Copy error / Copy path | Always | Copies `path: reason` for a failure, the path otherwise |

Export, card import, metadata, edit and mark failures offer no Retry: repeat the operation instead. Actions on a row of a library that is no longer open do nothing. A preview retry uses the catalogued modification time and size, so it targets the displayed thumbnail key. A new failure can appear if a retry fails.

## Network thumbnail failures

A private SMB/NFS thumbnail read failure is recorded as a `processing` failure unless the source is a confirmed decode failure. A failed network cache key is not automatically retried on every tile refresh. The user can press Retry, or a changed source fingerprint can allow a fresh request. This prevents repeated notifications for the same unreadable preview; it does not diagnose or repair the underlying server/read error. The observed `smbc_open: Invalid argument (errno=22)` case involved four distinct SMB photos, and the active thumbnail job finished.

## Current boundaries

- This is an in-app activity system, not a desktop notification service.
- A refresh that ends during preparation (no library folders, folders unreadable, or Stop) records its own result instead of changing an earlier report.
- A failed rating or favourite write records a **Could not update …** result with no file rows: the write is one statement for the whole selection.
- A report records outcomes supplied by its producers. An operation with no file outcomes can still have a completed summary but an empty file list.
- SQLite persistence errors are logged. If a report header, file result, or completion cannot be saved, the Activity row shows an incomplete-report warning instead of a success summary. When possible, the saved report summary carries that warning too. If the database cannot save the report header or completion at all, that report is unavailable after restarting PIC.
- Clearing history deletes saved notification history, not original photos or edit recipes.

Relevant focused tests are inline in [`activity.rs`](../../src/window/activity.rs), [`operation_progress.rs`](../../src/window/operation_progress.rs), and [`operation_report.rs`](../../src/window/operation_report.rs). For thumbnail failure suppression and classification, see the `priority_queue_tests` in [`thumbnail.rs`](../../src/thumbnail.rs).
