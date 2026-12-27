//! Preview maker: makes a local scan's thumbnails on its own thread while the
//! scan still indexes. The scan adds photos once they are saved; dropping the
//! maker (the scan failed) stops it.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;

use super::{send, ScanControl, ScanEvent};
use crate::thumbnail;

/// Path, modification time and size.
pub(super) type Preview = (String, Option<i64>, Option<i64>);

pub(super) struct PreviewMaker {
    events: Sender<ScanEvent>,
    /// Stops with the scan, and on its own when the maker is dropped.
    control: ScanControl,
    /// Started by the first photo.
    worker: Option<(Sender<Vec<Preview>>, JoinHandle<usize>)>,
    added: usize,
}

impl PreviewMaker {
    pub(super) fn new(events: &Sender<ScanEvent>, control: &ScanControl) -> Self {
        Self {
            events: events.clone(),
            control: control.child(),
            worker: None,
            added: 0,
        }
    }

    /// Make these too. Their photos are in the database, and reported.
    pub(super) fn add(&mut self, previews: Vec<Preview>) {
        if previews.is_empty() {
            return;
        }
        self.added += previews.len();
        let (queue, _) = self.worker.get_or_insert_with(|| {
            let (queue, waiting) = channel();
            let (events, control) = (self.events.clone(), self.control.clone());
            let worker = std::thread::spawn(move || make_all(&waiting, &events, &control));
            (queue, worker)
        });
        // A worker that crashed is reported by `finish`.
        let _ = queue.send(previews);
    }

    /// How many were added.
    pub(super) fn added(&self) -> usize {
        self.added
    }

    /// Nothing more comes: wait for the rest. Returns how many failed.
    pub(super) fn finish(mut self) -> usize {
        let Some((queue, worker)) = self.worker.take() else {
            return 0;
        };
        drop(queue);
        worker
            .join()
            .unwrap_or_else(|crash| std::panic::resume_unwind(crash))
    }
}

impl Drop for PreviewMaker {
    fn drop(&mut self) {
        if let Some((queue, worker)) = self.worker.take() {
            self.control.cancel();
            drop(queue);
            let _ = worker.join();
        }
    }
}

fn make_all(
    waiting: &Receiver<Vec<Preview>>,
    events: &Sender<ScanEvent>,
    control: &ScanControl,
) -> usize {
    let mut failed = 0;
    // One of these can take seconds: they must not hold up the others.
    let mut slow = Vec::new();
    while let Ok(first) = waiting.recv() {
        let (later, now): (Vec<_>, Vec<_>) = first
            .into_iter()
            .chain(waiting.try_iter().flatten())
            .partition(|(path, _, _)| thumbnail::made_one_at_a_time(path));
        slow.extend(later);
        failed += make(now, events, control);
    }
    failed + make(slow, events, control)
}

fn make(previews: Vec<Preview>, events: &Sender<ScanEvent>, control: &ScanControl) -> usize {
    let progress = events.clone();
    let results = thumbnail::create_many_cancellable(
        &previews,
        || control.is_cancelled(),
        |path| {
            let _ = progress.send(ScanEvent::ThumbnailCreated {
                path: PathBuf::from(path),
            });
        },
    );
    let mut failed = 0;
    for ((path, _, _), result) in previews.into_iter().zip(results) {
        if let Some(Err(error)) = result {
            failed += 1;
            send(
                Some(events),
                ScanEvent::Failed {
                    path: PathBuf::from(path),
                    error: format!("thumbnail: {error}"),
                },
            );
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn missing(name: &str) -> Preview {
        (format!("/none/{name}"), None, None)
    }

    fn created(event: ScanEvent) -> Option<PathBuf> {
        match event {
            ScanEvent::ThumbnailCreated { path } => Some(path),
            _ => None,
        }
    }

    #[test]
    fn previews_start_before_the_scan_is_done_and_slow_raws_come_last() {
        let (events, received) = channel();
        let mut maker = PreviewMaker::new(&events, &ScanControl::default());
        maker.add(vec![missing("a.dng"), missing("b.jpg")]);
        // Still open: more photos may come.
        let first = received.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(created(first), Some("/none/b.jpg".into()));
        maker.add(vec![missing("c.jpg")]);
        assert_eq!(maker.added(), 3);
        assert_eq!(maker.finish(), 3, "none of them exists");
        let rest: Vec<_> = received.try_iter().filter_map(created).collect();
        assert_eq!(rest, [PathBuf::from("/none/c.jpg"), "/none/a.dng".into()]);
    }

    #[test]
    fn a_stopped_or_failed_scan_starts_no_more_previews() {
        let (events, received) = channel();
        let control = ScanControl::default();
        control.cancel();
        let mut stopped = PreviewMaker::new(&events, &control);
        stopped.add(vec![missing("a.jpg")]);
        assert_eq!(stopped.finish(), 0);

        let control = ScanControl::default();
        let mut dropped = PreviewMaker::new(&events, &control);
        dropped.add((0..2000).map(|n| missing(&format!("{n}.dng"))).collect());
        drop(dropped);
        assert!(!control.is_cancelled(), "the scan reports its own end");
        assert!(received.try_iter().filter_map(created).count() < 2000);
    }
}
