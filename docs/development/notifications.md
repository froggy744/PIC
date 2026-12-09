# Activity notifications and operation reports

Verified against `feature/background-activity-system` on 2026-12-09. This describes the code on this branch; it has not been merged into `main`.

## What appears in PIC

The permanent **Activity** button opens a popover for the current library. While work is active, its icon becomes a spinner; a badge counts unread, unresolved failures (shown as `9+` above nine). The recent view shows active work, the latest completed operation, and the latest unresolved failure. **Show more** opens the history view with completed operations and failure history. Clicking a completed operation opens its **Operation Report** window. Opening the popover starts in the recent view, even if the previous opening showed history.

A failure row shows its reason, photo path, and category (`offline`, `missing`, `corrupt`, `cancelled`, or `processing`). It offers **Locate photo**, **Open containing folder**, **Retry**, and **Copy error** when the relevant action is available. **Mark all as read** removes the unread badge without deleting failures. Stop requests cancellation of the active operation; a worker already inside a read or decode may finish that call before stopping.

**Clear has two meanings, depending on the view:**

| Where Clear is pressed | Effect for the open library |
|---|---|
| Recent view, tooltip **Clear messages** | Dismisses completed notification rows and unresolved failure messages. Reports remain available through **Show more**. |
| Show more, tooltip **Clear history** | Opens a confirmation dialog with **Cancel** as the default. Confirming permanently deletes completed operation reports, their per-file rows, and all saved failure history. Active operations and their unfinished report headers remain. |

These actions affect the open library's database. A later failure or completed operation creates a new notification and report.

## Flow through the code

```mermaid
flowchart LR
    A[Scan, preview, export, edit, metadata workers] --> B[OperationProgressUi]
    B --> C[ActivityManager]
    C --> D[Persistence queue and SQLite worker]
    C --> E[Activity popover]
    D --> F[Library database]
    F --> G[Operation Report window]
```

1. A producer starts an operation, sends progress and file outcomes, and finishes it with a summary. Scanner events also carry failures and files that were imported, updated, skipped, or given previews. Priority thumbnail workers hand completed paths and failures to the scan timer. Export, bulk photo actions, and metadata indexing use the tracked-operation methods.
2. [`OperationProgressUi`](../../src/window/operation_progress.rs) owns the GTK button, spinner, popover, Stop state, and report-window launch. It passes state changes to [`ActivityManager`](../../src/window/activity.rs), which owns the library-scoped operations, completed results, and failure records. Progress-only updates refresh the UI; report headers and file results go through the recorder.
3. `ActivityManager` queues persistence messages to one background thread. The thread opens the selected library's SQLite database, batches adjacent file-result messages for the same operation, and writes report headers, file rows, completion summaries, and failure state. File-row batches use transactions; a failed write is logged and marks the report incomplete. A completed operation says **Saving report…** until the persistence worker returns a success summary or an incomplete-report warning. Database I/O for report pages and exports also runs off the GTK thread.
4. The popover uses the in-memory state. On library open or switch, it asynchronously restores finished reports and failures from that library's database. A library switch finishes operations still attached to the old library with a “Stopped on library switch” summary.

The main source files are [`activity.rs`](../../src/window/activity.rs) for state and persistence, [`operation_progress.rs`](../../src/window/operation_progress.rs) for the Activity UI, [`operation_report.rs`](../../src/window/operation_report.rs) for report viewing/export, [`operation_outcome.rs`](../../src/operation_outcome.rs) for file-result vocabulary, and [`db.rs`](../../src/db.rs) for the schema. Scanner and priority-thumbnail handoff are in [`scan_view_widgets.rs`](../../src/window/scan_view_widgets.rs).

## Stored data and counts

Each library database has three relevant tables:

| Table | Contents |
|---|---|
| `operation_reports` | Operation ID, kind, name, start/finish times, summary, completed and failed counts, dismissal state. |
| `operation_report_files` | One final outcome and reason per `(report_id, path)`. Deleting a report cascades to its file rows. |
| `activity_failures` | One record per library, path, and operation kind, with reason, category, timestamp, unread/resolved/dismissed flags. Repeated failures for the same key update that record and make it unread again. |

File outcomes are `imported`, `updated`, `skipped`, `created`, `exported`, `copied`, and `failed`, with a fallback for other keys. On completion, SQLite computes the report's completed and failed counts from its file rows; `skipped` is counted when the report is opened. The recorder retains the latest 200 finished reports in the database, except older reports tied to unresolved failures. It also retains at most 500 resolved failure records. The in-memory recent-results list is capped at 12; the history list is restored from the database and may temporarily contain more entries in a long-running session than the database's retention limit.

## Operation Report window

The report opens from a completed operation row and shows its summary and per-file results. Results load in pages of 100. Search matches path or reason without case sensitivity; the status menu filters by outcome. **Copy report** copies all rows as tab-separated text. **Export** writes CSV; when a filter or search is active, the user can choose all results or just the filtered selection. CSV includes filename, full path, status, reason, operation, library, and start/finish timestamps. Each row can offer locating, opening its folder, and copying its path; failed rows can offer Retry for import, refresh, and thumbnail reports.

Retry on a **thumbnail failure notification** or a failed **thumbnail report row** resolves that failure and queues the failed photo's priority thumbnail using its catalogued modification time and size. Import and refresh report retries use the scan-root handler. A new failure can appear if a retry fails.

## Network thumbnail failures

A private SMB/NFS thumbnail read failure is recorded as a `processing` failure unless the source is a confirmed decode failure. A failed network cache key is not automatically retried on every tile refresh. The user can press Retry, or a changed source fingerprint can allow a fresh request. This prevents repeated notifications for the same unreadable preview; it does not diagnose or repair the underlying server/read error. The observed `smbc_open: Invalid argument (errno=22)` case involved four distinct SMB photos, and the active thumbnail job finished.

## Current boundaries

- This is an in-app activity system, not a desktop notification service.
- A report records outcomes supplied by its producers. An operation with no file outcomes can still have a completed summary but an empty file list.
- SQLite persistence errors are logged. If a report header, file result, or completion cannot be saved, the Activity row shows an incomplete-report warning instead of a success summary. When possible, the saved report summary carries that warning too. If the database cannot save the report header or completion at all, that report is unavailable after restarting PIC.
- Clearing history deletes saved notification history, not original photos or edit recipes.

Relevant focused tests are inline in [`activity.rs`](../../src/window/activity.rs), [`operation_progress.rs`](../../src/window/operation_progress.rs), and [`operation_report.rs`](../../src/window/operation_report.rs). For thumbnail failure suppression and classification, see the `priority_queue_tests` in [`thumbnail.rs`](../../src/thumbnail.rs).
