//! The signal that a run is canceled, and the clock a run reads.

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use harness_records::Timestamp;
use tokio::sync::Notify;

use crate::session::lock;

/// A future that a trait's method returns. The traits of this crate are used
/// as objects, so their methods return a boxed future and are not `async`.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Default)]
struct Signal {
    set: AtomicBool,
    changed: Notify,
    superseded: AtomicBool,
    lease: Option<(Arc<dyn Clock>, Mutex<Timestamp>)>,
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

    /// Shares the request deadline with every call and child. Checking the
    /// clock at dispatch also covers a process suspended across expiry.
    pub fn leased(clock: Arc<dyn Clock>, until: Timestamp) -> Self {
        Self(Arc::new(Signal {
            lease: Some((clock, Mutex::new(until))),
            ..Default::default()
        }))
    }

    /// Advances a live lease only after the engine commits a renewal.
    pub fn renew(&self, until: Timestamp) -> bool {
        let Some((clock, deadline)) = &self.0.lease else {
            return false;
        };
        let mut held = lock(deadline);
        if clock.now().0 >= held.0 {
            self.supersede();
            return false;
        }
        if self.0.set.load(Ordering::Acquire) {
            return false;
        }
        *held = until;
        true
    }

    /// Stops a request whose worker no longer owns the claim.
    pub fn supersede(&self) {
        self.0.superseded.store(true, Ordering::Release);
        self.cancel();
    }

    pub(crate) fn superseded(&self) -> bool {
        if let Some((clock, deadline)) = &self.0.lease {
            // Observe expiry and latch it under the same lock as renewal.
            let held = lock(deadline);
            if clock.now().0 >= held.0 {
                self.supersede();
            }
        }
        self.0.superseded.load(Ordering::Acquire)
    }

    /// Sets the signal.
    pub fn cancel(&self) {
        self.0.set.store(true, Ordering::Release);
        self.0.changed.notify_waiters();
    }

    /// Whether the signal is set.
    pub fn is_canceled(&self) -> bool {
        self.0.set.load(Ordering::Acquire) || self.superseded()
    }

    /// Completes when the signal is set.
    pub async fn canceled(&self) {
        let changed = self.0.changed.notified();
        tokio::pin!(changed);
        // The wait is registered before the flag is read, so a signal set
        // between the two is not missed.
        changed.as_mut().enable();
        while !self.is_canceled() {
            let Some((clock, deadline)) = &self.0.lease else {
                return changed.await;
            };
            let until = *lock(deadline);
            tokio::select! {
                () = &mut changed => return,
                () = clock.at(until) => {}
            }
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
    /// The wall-clock time now, for event timestamps and lease deadlines.
    fn now(&self) -> Timestamp;

    /// A future that completes when the wall clock reaches `time` (for lease
    /// expiry and persisted pending-call deadlines).
    fn at(&self, time: Timestamp) -> BoxFuture<'static, ()>;

    /// Monotonic active runtime in milliseconds (pauses during system sleep on
    /// `SystemClock`). Used for run `elapsed_ms` budgets and retry backoff so
    /// laptop sleep does not kill active runs. Defaults to wall-clock `now()`
    /// for simple test clocks.
    fn active_ms(&self) -> u64 {
        self.now().0
    }

    /// A future that completes when [`Self::active_ms`] reaches `at_ms`.
    fn at_active(&self, at_ms: u64) -> BoxFuture<'static, ()> {
        self.at(Timestamp(at_ms))
    }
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

/// Polls `futures` together until one returns, and gives its place among
/// them with what it returned. The caller takes that future out before it
/// waits for the next.
pub(crate) async fn first<T>(futures: &mut [BoxFuture<'_, T>]) -> (usize, T) {
    std::future::poll_fn(|context| {
        for (place, future) in futures.iter_mut().enumerate() {
            if let std::task::Poll::Ready(value) = future.as_mut().poll(context) {
                return std::task::Poll::Ready((place, value));
            }
        }
        std::task::Poll::Pending
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    struct TestClock(AtomicU64);

    impl Clock for TestClock {
        fn now(&self) -> Timestamp {
            Timestamp(self.0.load(Ordering::Acquire))
        }

        fn at(&self, _: Timestamp) -> BoxFuture<'static, ()> {
            Box::pin(std::future::pending())
        }
    }

    #[test]
    fn run_27_expiry_stays_superseded_when_the_clock_moves_back() {
        let clock = Arc::new(TestClock(AtomicU64::new(10)));
        let signal = Canceled::leased(clock.clone(), Timestamp(10));
        assert!(signal.is_canceled());
        clock.0.store(9, Ordering::Release);
        assert!(!signal.renew(Timestamp(20)));
        assert!(signal.superseded());
    }
}
