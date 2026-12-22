//! Work that waits for the thread that writes the replica. The file may be
//! many messages behind what a person sees (REPLICA-51), so the backlog is
//! bounded by its bytes and a slow disk never delays a delivery.

use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc::{Receiver, Sender},
};

/// The bytes of deliveries that may wait.
const LIMIT: usize = 16 << 20;

#[derive(Clone)]
pub(super) struct Writer {
    jobs: Sender<(Work, usize)>,
    waiting: Arc<AtomicUsize>,
}

pub(super) struct Backlog {
    jobs: Receiver<(Work, usize)>,
    waiting: Arc<AtomicUsize>,
    current: usize,
}

pub(super) fn channel() -> (Writer, Backlog) {
    let (send, jobs) = mpsc::channel();
    let waiting = Arc::new(AtomicUsize::new(0));
    let writer = Writer {
        jobs: send,
        waiting: waiting.clone(),
    };
    let backlog = Backlog {
        jobs,
        waiting,
        current: 0,
    };
    (writer, backlog)
}

impl Writer {
    /// Queues the work. A delivery that does not fit is replaced by the
    /// removal of the windows that it would have updated. Returns false after
    /// the writer has stopped.
    pub(super) fn send(&self, work: Work) -> bool {
        let bytes = work.bytes();
        let fits = |waiting: usize| {
            let total = waiting.saturating_add(bytes);
            // One delivery always fits, whatever its size.
            (waiting == 0 || total <= LIMIT).then_some(total)
        };
        let order = Ordering::Relaxed;
        let job = if bytes == 0 || self.waiting.fetch_update(order, order, fits).is_ok() {
            (work, bytes)
        } else {
            (work.dropped(), 0)
        };
        self.jobs.send(job).is_ok()
    }
}

impl Backlog {
    /// Waits for the next work. The previous work counts until then.
    pub(super) fn next(&mut self) -> Option<Work> {
        self.waiting.fetch_sub(self.current, Ordering::Relaxed);
        let (work, bytes) = self.jobs.recv().ok()?;
        self.current = bytes;
        Some(work)
    }
}

impl Work {
    /// The size of a delivery. Any other work holds no rows, or its own
    /// permit allows one at a time.
    fn bytes(&self) -> usize {
        match self {
            Work::Frame(frame) => frame.bytes(),
            Work::Confirm(_, snapshot) => json_bytes(snapshot),
            _ => 0,
        }
    }

    fn dropped(self) -> Self {
        match self {
            Work::Frame(frame) => Work::Frame(frame.dropped()),
            Work::Confirm(hold, _) => Work::Remove(hold.id, None),
            work => work,
        }
    }
}

fn json_bytes(value: &Json) -> usize {
    let contents = match value {
        Json::String(text) => text.len(),
        Json::Array(items) => items.iter().map(json_bytes).sum(),
        Json::Object(fields) => fields.iter().map(|(k, v)| k.len() + json_bytes(v)).sum(),
        _ => 0,
    };
    size_of::<Json>() + contents
}
