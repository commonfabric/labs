//! The signal that a run is canceled, and the clock a run reads.

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use harness_records::Timestamp;
use tokio::sync::Notify;

/// A future that a trait's method returns. The traits of this crate are used
/// as objects, so their methods return a boxed future and are not `async`.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Default)]
struct Signal {
    set: AtomicBool,
    changed: Notify,
}

/// The signal that a run is canceled (AGENT-18, TOOL-5). A clone is the same
/// signal. A run's model requests, its tool calls, and its children hold it,
/// and it is set once and never cleared.
#[derive(Clone, Default)]
pub struct Canceled(Arc<Signal>);

impl Canceled {
    /// A signal that is not set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the signal.
    pub fn cancel(&self) {
        self.0.set.store(true, Ordering::Release);
        self.0.changed.notify_waiters();
    }

    /// Whether the signal is set.
    pub fn is_canceled(&self) -> bool {
        self.0.set.load(Ordering::Acquire)
    }

    /// Completes when the signal is set.
    pub async fn canceled(&self) {
        let changed = self.0.changed.notified();
        tokio::pin!(changed);
        // The wait is registered before the flag is read, so a signal set
        // between the two is not missed.
        changed.as_mut().enable();
        if !self.is_canceled() {
            changed.await;
        }
    }
}

impl std::fmt::Debug for Canceled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Canceled({})", self.is_canceled())
    }
}

/// The clock a run reads. The binary supplies the machine's clock, and a
/// test supplies one it moves.
pub trait Clock: Send + Sync {
    /// The time now.
    fn now(&self) -> Timestamp;

    /// A future that completes when the clock reaches `time`. A run waits on
    /// it for the limit on its elapsed time, for the deadline of a pending
    /// call, and for the wait a gateway states before a request is sent
    /// again.
    fn at(&self, time: Timestamp) -> BoxFuture<'static, ()>;
}

/// Polls calls together until they all return or one fails (AGENT-13).
/// The caller owns the slots so completed outcomes survive cancellation of
/// the wait, including when an earlier call is still pending (AGENT-18).
pub(crate) async fn try_join_all<T, E>(
    mut futures: Vec<BoxFuture<'_, Result<T, E>>>,
    results: &mut [Option<T>],
) -> Result<(), E> {
    assert_eq!(futures.len(), results.len());
    std::future::poll_fn(|context| {
        let mut waiting = false;
        for (future, result) in futures.iter_mut().zip(results.iter_mut()) {
            if result.is_none() {
                match future.as_mut().poll(context) {
                    std::task::Poll::Ready(value) => *result = Some(value?),
                    std::task::Poll::Pending => waiting = true,
                }
            }
        }
        if waiting {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(Ok(()))
        }
    })
    .await
}
