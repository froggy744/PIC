//! What the Activity button and popover show, decided without GTK.
//!
//! [`ActivityView::of`] reads the open library's activity and returns the
//! indicator state, the popover's rows in order, and its footer buttons. The
//! GTK adapter (`OperationProgressUi`) only draws this description and wires
//! the clicks, so every rule here is tested without a display.

use super::{ActivityId, ActivityState, FailureRecord};

/// Which page of the popover is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum ActivityMode {
    /// Active work, the latest result and the latest unresolved failure.
    Recent,
    /// Every saved result and the failure history (Show more).
    History,
}

/// What Clear does on the page it is shown on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum ClearScope {
    /// Dismiss notification rows and unresolved failure messages; reports
    /// stay available from history.
    Messages,
    /// Permanently delete reports and failure history, after confirmation.
    History,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window) enum FooterButton {
    Back,
    ShowMore,
    Clear(ClearScope),
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) enum ActivityRow {
    Heading(&'static str),
    Empty(&'static str),
    /// A running operation: its label with counts, progress fraction when
    /// the total is known, and Stop (`Some(enabled)`) when it offers one.
    Active {
        id: ActivityId,
        text: String,
        fraction: Option<f64>,
        stop: Option<bool>,
    },
    /// The scan job before its first operation begins.
    Preparing {
        text: String,
        stoppable: bool,
    },
    /// "Make all thumbnails" was stopped on the way: Continue.
    ContinueThumbnails,
    /// A completed operation; opens its report.
    Result {
        id: ActivityId,
        title: String,
        detail: Option<String>,
        finished_at: i64,
    },
    Separator,
    Failure(FailureRecord),
}

/// The Activity button: cheap enough to compute on every progress update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::window) struct ActivityIndicator {
    /// Work is running or preparing: show the spinner instead of the bell.
    pub busy: bool,
    /// Unread, unresolved failures; `9+` above nine.
    pub badge: Option<String>,
    pub tooltip: String,
}

impl ActivityIndicator {
    pub fn of(state: &ActivityState) -> Self {
        let library = state.library();
        let preparing = state.preparing().active;
        let manager = state.manager();
        let unread = manager.unread_count(&library);
        Self {
            busy: preparing || !manager.shown_active(&library).is_empty(),
            badge: (unread > 0).then(|| {
                if unread > 9 {
                    "9+".to_owned()
                } else {
                    unread.to_string()
                }
            }),
            tooltip: if unread == 0 {
                "Activity".to_owned()
            } else {
                let noun = if unread == 1 { "failure" } else { "failures" };
                format!("Activity · {unread} unread {noun}")
            },
        }
    }
}

/// The popover for the open library.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) struct ActivityView {
    /// Offer Mark all as read.
    pub mark_read: bool,
    pub rows: Vec<ActivityRow>,
    pub footer: Vec<FooterButton>,
}

impl ActivityView {
    pub fn of(state: &ActivityState, mode: ActivityMode) -> Self {
        let library = state.library();
        let preparing = state.preparing();
        let manager = state.manager();
        let active = manager.shown_active(&library);
        let history = manager.report_history(&library);
        let results = match mode {
            ActivityMode::Recent => manager.results(&library),
            ActivityMode::History => history.clone(),
        };
        let mut records = manager.failures(&library);
        records.sort_by(|left, right| right.timestamp.cmp(&left.timestamp));
        let unread = manager.unread_count(&library);
        let busy = !active.is_empty() || preparing.active;

        let mut rows = Vec::new();
        let in_progress = match mode {
            ActivityMode::Recent => "In progress",
            ActivityMode::History => "Active operations",
        };
        if busy {
            rows.push(ActivityRow::Heading(in_progress));
        }
        for operation in &active {
            let total = operation.total.filter(|total| *total > 0);
            rows.push(ActivityRow::Active {
                id: operation.id,
                text: match total {
                    Some(total) => format!(
                        "{} · {} / {}",
                        operation.label,
                        operation.completed.min(total),
                        total
                    ),
                    None => operation.label.clone(),
                },
                fraction: total.map(|total| {
                    (operation.completed.min(total) as f64 / total as f64).clamp(0.0, 1.0)
                }),
                stop: state.stop_offer(operation.id),
            });
        }
        if preparing.active && active.is_empty() {
            rows.push(match preparing.status {
                Some(text) => ActivityRow::Preparing {
                    text,
                    stoppable: preparing.stoppable,
                },
                None => ActivityRow::Empty("Preparing activity…"),
            });
        }
        let continues = mode == ActivityMode::Recent && state.offers_continue();
        if continues {
            rows.push(ActivityRow::ContinueThumbnails);
        }
        let idle = !busy && !continues && results.is_empty() && records.is_empty();
        match mode {
            ActivityMode::Recent => {
                if idle {
                    rows.push(ActivityRow::Empty("No recent activity"));
                }
                rows.extend(results.iter().take(1).map(|result| result_row(result)));
                if !records.is_empty() {
                    rows.push(ActivityRow::Heading("Failures"));
                }
                rows.extend(
                    records
                        .iter()
                        .filter(|record| !record.resolved)
                        .take(1)
                        .map(|record| ActivityRow::Failure((*record).clone())),
                );
            }
            ActivityMode::History => {
                for (index, result) in results.iter().enumerate() {
                    if index > 0 {
                        rows.push(ActivityRow::Separator);
                    }
                    rows.push(result_row(result));
                }
                if !records.is_empty() {
                    rows.push(ActivityRow::Heading("Failure history"));
                }
                rows.extend(
                    records
                        .iter()
                        .map(|record| ActivityRow::Failure((*record).clone())),
                );
                if idle {
                    rows.push(ActivityRow::Empty("No recent activity"));
                }
            }
        }

        let mut footer = Vec::new();
        match mode {
            ActivityMode::Recent => {
                if results.len() > 1
                    || records.len() > 1
                    || (results.is_empty() && !history.is_empty())
                {
                    footer.push(FooterButton::ShowMore);
                }
                if !results.is_empty() || unread > 0 || continues {
                    footer.push(FooterButton::Clear(ClearScope::Messages));
                }
            }
            ActivityMode::History => {
                footer.push(FooterButton::Back);
                if !history.is_empty() || !records.is_empty() {
                    footer.push(FooterButton::Clear(ClearScope::History));
                }
            }
        }

        Self {
            mark_read: unread > 0,
            rows,
            footer,
        }
    }
}

fn result_row(result: &super::ActivityResult) -> ActivityRow {
    let (title, detail) = result_title(&result.label);
    ActivityRow::Result {
        id: result.id,
        title,
        detail,
        finished_at: result.finished_at,
    }
}

/// A result's summary as a short title and its detail: the part before the
/// first " · " is the title, and scan completions read as past tense.
fn result_title(summary: &str) -> (String, Option<String>) {
    let (title, detail) = summary.split_once(" · ").unwrap_or((summary, ""));
    let title = match title {
        "Library refresh complete" => "Library refreshed",
        "Folder refresh complete" => "Folder refreshed",
        "Creating previews complete" => "Previews created",
        _ => title,
    };
    (
        title.to_owned(),
        (!detail.is_empty()).then(|| detail.to_owned()),
    )
}

#[cfg(test)]
mod tests {
    use super::super::{FailureKind, OperationKind};
    use super::*;
    use std::path::PathBuf;
    use std::rc::Rc;

    fn state() -> Rc<ActivityState> {
        let state = ActivityState::in_memory();
        state.switch_library(PathBuf::new());
        state
    }

    fn fail(state: &ActivityState, path: &str) {
        state.record_failure(
            path.into(),
            "bad data".into(),
            OperationKind::Import,
            FailureKind::Corrupt,
        );
    }

    fn headings(view: &ActivityView) -> Vec<&'static str> {
        view.rows
            .iter()
            .filter_map(|row| match row {
                ActivityRow::Heading(text) | ActivityRow::Empty(text) => Some(*text),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn idle_shows_the_bell_no_badge_and_no_actions() {
        let state = state();
        let indicator = ActivityIndicator::of(&state);
        assert!(!indicator.busy && indicator.badge.is_none());
        assert_eq!(indicator.tooltip, "Activity");
        let view = ActivityView::of(&state, ActivityMode::Recent);
        assert!(!view.mark_read);
        assert_eq!(headings(&view), ["No recent activity"]);
        assert!(view.footer.is_empty());
    }

    #[test]
    fn recent_shows_running_work_the_latest_result_and_the_latest_unresolved_failure() {
        let state = state();
        for summary in [
            "Export complete — 1 exported",
            "Library refresh complete · 3 photos updated",
        ] {
            state
                .begin(OperationKind::Export, "Exporting", None)
                .finish(summary);
        }
        fail(&state, "/photos/a.jpg");
        let running = state.begin(OperationKind::LibraryRefresh, "Refreshing Trips", Some(8));
        running.progress(3, Some(8), 0);
        running.set_stop(None, None);

        let indicator = ActivityIndicator::of(&state);
        assert!(indicator.busy);
        assert_eq!(indicator.badge.as_deref(), Some("1"));
        assert_eq!(indicator.tooltip, "Activity · 1 unread failure");
        let view = ActivityView::of(&state, ActivityMode::Recent);
        assert_eq!(
            view.rows[..2],
            [
                ActivityRow::Heading("In progress"),
                ActivityRow::Active {
                    id: running.id(),
                    text: "Refreshing Trips · 3 / 8".into(),
                    fraction: Some(0.375),
                    stop: Some(true),
                },
            ]
        );
        assert!(
            matches!(&view.rows[2], ActivityRow::Result { title, detail, .. }
            if title == "Library refreshed" && detail.as_deref() == Some("3 photos updated"))
        );
        assert_eq!(view.rows[3], ActivityRow::Heading("Failures"));
        assert!(
            matches!(&view.rows[4], ActivityRow::Failure(record) if record.path == PathBuf::from("/photos/a.jpg"))
        );
        assert_eq!(view.rows.len(), 5);
        assert_eq!(
            view.footer,
            [
                FooterButton::ShowMore,
                FooterButton::Clear(ClearScope::Messages)
            ]
        );
        running.finish("Library refresh complete");
    }

    #[test]
    fn clear_means_dismiss_on_recent_and_delete_on_history() {
        let state = state();
        state
            .begin(OperationKind::Import, "Importing", None)
            .finish("1 photo imported");
        assert_eq!(
            ActivityView::of(&state, ActivityMode::Recent).footer,
            [FooterButton::Clear(ClearScope::Messages)]
        );
        assert_eq!(
            ActivityView::of(&state, ActivityMode::History).footer,
            [FooterButton::Back, FooterButton::Clear(ClearScope::History)]
        );

        // Dismissed messages keep their report reachable through Show more.
        state.clear_messages();
        let recent = ActivityView::of(&state, ActivityMode::Recent);
        assert_eq!(recent.footer, [FooterButton::ShowMore]);
        assert_eq!(headings(&recent), ["No recent activity"]);
        let history = ActivityView::of(&state, ActivityMode::History);
        assert!(history
            .rows
            .iter()
            .any(|row| matches!(row, ActivityRow::Result { .. })));
        assert_eq!(
            history.footer,
            [FooterButton::Back, FooterButton::Clear(ClearScope::History)]
        );
    }

    #[test]
    fn a_stopped_make_all_thumbnails_offers_to_continue_until_it_runs_again_or_ends() {
        let state = state();
        let offered = || {
            let view = ActivityView::of(&state, ActivityMode::Recent);
            let offered = view.rows.contains(&ActivityRow::ContinueThumbnails);
            // Clear must be there to dismiss it, also with nothing else shown.
            assert!(!offered || view.footer.contains(&FooterButton::Clear(ClearScope::Messages)));
            offered
        };
        assert!(!offered());
        state.set_thumbnails_unfinished(true);
        assert!(offered(), "read from the library at start");
        state.set_preparing(true);
        assert!(!offered(), "checking previews");
        let run = state.begin(OperationKind::ThumbnailGeneration, "Creating previews", None);
        assert!(!offered(), "running");
        run.finish("Previews stopped");
        // Previews made while scrolling must not take the offer away.
        state.begin(OperationKind::ThumbnailGeneration, "Creating previews", None).finish("Previews created");
        assert!(offered(), "stopped");
        state.switch_library("/other.db".into());
        assert!(!offered(), "another library");
        state.set_thumbnails_unfinished(true);
        state.set_thumbnails_unfinished(false);
        assert!(!offered(), "all made");
    }

    #[test]
    fn the_badge_caps_at_nine_and_mark_read_clears_it() {
        let state = state();
        for index in 0..12 {
            fail(&state, &format!("/photos/{index}.jpg"));
        }
        assert_eq!(ActivityIndicator::of(&state).badge.as_deref(), Some("9+"));
        assert!(ActivityView::of(&state, ActivityMode::Recent).mark_read);
        state.acknowledge();
        assert!(!ActivityView::of(&state, ActivityMode::Recent).mark_read);
        assert_eq!(
            ActivityIndicator::of(&state),
            ActivityIndicator {
                busy: false,
                badge: None,
                tooltip: "Activity".into()
            }
        );
    }

    #[test]
    fn preparation_shows_its_status_and_a_stopping_operation_greys_its_stop() {
        let state = state();
        state.set_preparing(true);
        assert_eq!(
            headings(&ActivityView::of(&state, ActivityMode::Recent)),
            ["In progress", "Preparing activity…"]
        );
        state.set_preparing_status("Refreshing library…");
        state.set_preparing_stoppable(true);
        assert!(ActivityView::of(&state, ActivityMode::Recent)
            .rows
            .contains(&ActivityRow::Preparing {
                text: "Refreshing library…".into(),
                stoppable: true,
            }));

        let export = state.begin(OperationKind::Export, "Exporting photos", None);
        export.set_stop(None, None);
        let bulk = state.begin(OperationKind::EditBatch, "Applying edits", None);
        state.stop(export.id());
        let stops = ActivityView::of(&state, ActivityMode::History)
            .rows
            .into_iter()
            .filter_map(|row| match row {
                ActivityRow::Active { text, stop, .. } => Some((text, stop)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            stops,
            [
                ("Exporting photos".to_owned(), Some(false)),
                ("Applying edits".to_owned(), None)
            ]
        );
        export.finish("Export stopped");
        bulk.finish("Edits applied to 12 photos");
    }

    #[test]
    fn a_running_export_stays_in_view_after_a_library_switch() {
        let state = ActivityState::in_memory();
        state.switch_library(PathBuf::from("/libraries/one.db"));
        let export = state.begin(OperationKind::Export, "Exporting photos", Some(4));
        export.set_stop(None, None);
        let refresh = state.begin(OperationKind::LibraryRefresh, "Refreshing Trips", None);
        state.switch_library(PathBuf::from("/libraries/two.db"));

        assert!(ActivityIndicator::of(&state).busy);
        let active = ActivityView::of(&state, ActivityMode::Recent)
            .rows
            .into_iter()
            .filter_map(|row| match row {
                ActivityRow::Active { id, stop, .. } => Some((id, stop)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(active, [(export.id(), Some(true))]);

        // Stop still reaches it; its result is saved with the first library.
        state.stop(export.id());
        let id = export.id();
        export.finish("Export stopped — 2 exported · 0 skipped · 0 failed");
        refresh.finish("Stopped on library switch");
        assert!(!ActivityIndicator::of(&state).busy);
        let manager = state.manager();
        assert!(manager
            .results(std::path::Path::new("/libraries/two.db"))
            .is_empty());
        assert!(manager
            .results(std::path::Path::new("/libraries/one.db"))
            .iter()
            .any(|result| result.id == id));
    }

    #[test]
    fn titles_read_as_past_tense_and_keep_their_detail() {
        assert_eq!(
            result_title("Folder refresh complete · 2 photos updated"),
            ("Folder refreshed".into(), Some("2 photos updated".into()))
        );
        assert_eq!(
            result_title("Previews created"),
            ("Previews created".into(), None)
        );
        assert_eq!(
            result_title("Report incomplete · could not save report"),
            (
                "Report incomplete".into(),
                Some("could not save report".into())
            )
        );
    }
}
