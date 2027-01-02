//! One background develop at a time. Only the GTK thread owns the library,
//! the activity and the undo list. Each successful commit survives Stop.
use super::{activity::OperationKind, photo_changed, PhotoActionContext, PhotoChange};
use crate::db;
use crate::develop::raw_auto::{analyze, Outcome};
use crate::operation_outcome::FileOutcome;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

#[derive(Default)]
pub(super) struct Batch {
    running: Cell<bool>,
    last: RefCell<Option<Undo>>,
}

struct Undo {
    library: PathBuf,
    event: i64,
    updates: Vec<(i64, String)>,
}

impl Batch {
    pub(super) fn running(&self) -> bool {
        self.running.get()
    }

    pub(super) fn can_undo(&self, context: &PhotoActionContext) -> bool {
        !self.running()
            && self
                .last
                .borrow()
                .as_ref()
                .is_some_and(|u| u.library == context.operation_progress.activity().library())
    }
}

fn refresh(context: &PhotoActionContext, updates: &[(i64, String)], more_coming: bool) {
    photo_changed(
        context,
        PhotoChange::Recipes {
            updates,
            more_coming,
        },
    );
}

pub(super) fn start(context: &PhotoActionContext, mut ids: Vec<i64>) {
    ids = db::without_videos(&context.connection.borrow(), ids);
    if ids.is_empty() || context.raw_auto.running.replace(true) {
        return;
    }
    let mut seen = HashSet::new();
    ids.retain(|id| seen.insert(*id));
    let context = context.clone();
    let total = ids.len();
    let operation = context.operation_progress.activity().begin(
        OperationKind::EditBatch,
        "RAW Auto",
        Some(total as u64),
    );
    operation.set_stop(Some("Stopping RAW Auto"), None);
    let stop = operation.cancel_token();
    glib::spawn_future_local(async move {
        let same_library =
            || context.operation_progress.activity().library() == operation.library();
        let cancelled = || stop.load(Ordering::Relaxed) || !same_library();
        let mut event = None;
        let mut updates = Vec::new();
        let mut failed = 0;
        let mut skipped = 0;
        for (index, id) in ids.into_iter().enumerate() {
            if index % 32 == 0 {
                glib::timeout_future(std::time::Duration::from_millis(1)).await;
            }
            if cancelled() {
                break;
            }
            let item = db::photo(&context.connection.borrow(), id);
            let path = item
                .as_ref()
                .ok()
                .and_then(|p| p.as_ref())
                .map(|p| PathBuf::from(&p.path))
                .unwrap_or_default();
            let result: anyhow::Result<_> = async {
                let Some(photo) = item? else {
                    return Ok(Outcome::Skip("Photo no longer available"));
                };
                if photo.trashed || !photo.edit_recipe.is_empty() {
                    return Ok(Outcome::Skip("Already edited or in Trash"));
                }
                let result = analyze(photo.path.clone(), stop.clone()).await?;
                if let Outcome::Ready(recipe) = &result {
                    if cancelled() {
                        return Ok(Outcome::Skip("Cancelled"));
                    }
                    let encoded = recipe.encode();
                    let Some(next) =
                        db::commit_raw_auto(&context.connection.borrow(), &photo, &encoded, event)?
                    else {
                        return Ok(Outcome::Skip("Photo changed during analysis"));
                    };
                    event = Some(next);
                    updates.push((id, encoded));
                }
                Ok(result)
            }
            .await;
            if cancelled() {
                break;
            }
            match result {
                Ok(Outcome::Ready(_)) => {
                    operation.file(path, FileOutcome::Updated, String::new());
                    refresh(&context, &updates[updates.len() - 1..], true);
                }
                Ok(Outcome::Skip(reason)) => {
                    skipped += 1;
                    operation.file(path, FileOutcome::Skipped, reason.into());
                }
                Err(e) => {
                    failed += 1;
                    operation.file(path, FileOutcome::Failed, e.to_string());
                }
            }
            operation.progress((index + 1) as u64, Some(total as u64), failed as u64);
        }
        let done = updates.len();
        if let Some(event) = event {
            context.raw_auto.last.replace(Some(Undo {
                library: operation.library().to_owned(),
                event,
                updates,
            }));
            if same_library() {
                refresh(&context, &[], false);
            }
        }
        context.raw_auto.running.set(false);
        let remaining = total - done - failed - skipped;
        operation.finish(&format!("RAW Auto · {done} updated · {skipped} skipped · {failed} failed · {remaining} cancelled"));
    });
}

pub(super) fn undo(context: &PhotoActionContext) {
    if !context.raw_auto.can_undo(context) {
        return;
    }
    let Some(mut undo) = context.raw_auto.last.take() else {
        return;
    };
    context.raw_auto.running.set(true);
    let context = context.clone();
    let total = undo.updates.len();
    let operation = context.operation_progress.activity().begin(
        OperationKind::EditBatch,
        "Undo RAW Auto",
        Some(total as u64),
    );
    glib::spawn_future_local(async move {
        let mut restored = 0;
        let mut failed = Vec::new();
        let mut processed = 0;
        while !undo.updates.is_empty()
            && context.operation_progress.activity().library() == undo.library
        {
            let mut changes = Vec::new();
            for _ in 0..32 {
                let Some((id, recipe)) = undo.updates.pop() else {
                    break;
                };
                match db::undo_raw_auto(&context.connection.borrow(), id, &recipe, undo.event) {
                    Ok(true) => changes.push((id, String::new())),
                    Ok(false) => {}
                    Err(_) => failed.push((id, recipe)),
                }
                processed += 1;
            }
            restored += changes.len();
            refresh(&context, &changes, !undo.updates.is_empty());
            operation.progress(processed as u64, Some(total as u64), failed.len() as u64);
            glib::timeout_future(std::time::Duration::from_millis(1)).await;
        }
        let remaining = undo.updates.len() + failed.len();
        if remaining > 0 {
            undo.updates.extend(failed);
            context.raw_auto.last.replace(Some(undo));
        }
        context.raw_auto.running.set(false);
        let skipped = total - restored - remaining;
        operation.finish(&format!(
            "RAW Auto · {restored} restored · {skipped} changed · {remaining} pending"
        ));
    });
}
