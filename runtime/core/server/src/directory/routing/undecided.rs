//! Work whose session has ended, and that waits because nobody can say whether a
//! delegation of that session was revoked (IDENT-20).
use super::*;
use std::time::Duration;

/// The first pause between two lookups, in milliseconds.
const PAUSE_MS: u64 = if cfg!(test) { 20 } else { 30_000 };

/// The pause before lookup `n`. The answer can be missing until the delegation
/// expires, so the pauses grow from half a minute to ten minutes.
fn pause(n: usize) -> Duration {
    const GROWTH: [u64; 5] = [1, 2, 4, 8, 20];
    Duration::from_millis(PAUSE_MS * GROWTH[n.min(GROWTH.len() - 1)])
}

impl Shared {
    /// Waits until `at`, or until somebody can say whether a delegation of
    /// `limits` was revoked. Without either it waits without end.
    pub(super) async fn time_or_word(
        self: &Arc<Self>,
        at: Option<u64>,
        limits: Option<&Arc<SessionLimits>>,
    ) {
        let time = async {
            match at.map(|at| at.saturating_sub(crate::lifecycle::now())) {
                Some(delay) => tokio::time::sleep(Duration::from_millis(delay)).await,
                None => std::future::pending().await,
            }
        };
        let word = async {
            match limits {
                Some(limits) => self.word(limits).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = time => (),
            () = word => (),
        }
    }

    /// Waits until somebody can say whether a delegation of `limits` was revoked,
    /// or it has expired. A lookup opens no space that waits and evaluates no rule.
    /// When the space of a person who delegated comes to this server, the next
    /// lookup is made at once, and the pauses are short again.
    pub(in crate::directory) async fn word(self: &Arc<Self>, limits: &Arc<SessionLimits>) {
        let mut arrived = self.arrived.subscribe();
        let mut lookups = 0;
        loop {
            let home = async {
                // Whoever missed some of them asks too.
                while let Ok(space) = arrived.recv().await {
                    if limits.delegated_by(&space) {
                        break;
                    }
                }
            };
            tokio::select! {
                () = tokio::time::sleep(pause(lookups)) => lookups += 1,
                () = home => lookups = 0,
            }
            let (host, limits) = (self.clone(), limits.clone());
            let undecided = tokio::task::spawn_blocking(move || {
                let session = Peer::limited(&limits, Some(&host))?;
                HostResult::Ok(session.verified.undecided(crate::lifecycle::now()))
            });
            // The work itself reports an error.
            if !matches!(undecided.await, Ok(Ok(true))) {
                return;
            }
        }
    }

    /// A scan that has its turn and can decide the event no longer waits,
    /// even if it runs as part of reopening its space.
    pub(in crate::directory) fn end_wait(&self, space: SpaceId, ingress: u64) {
        if let Some(wait) = self
            .undecided_scans
            .lock()
            .unwrap()
            .remove(&(space, ingress))
        {
            wait.cancel();
        }
    }

    /// Evaluates the scan with this ingress in `space` again once there is word
    /// about the session with `limits`, or when an allowance `renews`. The scan has
    /// the deadline `at` until then. An earlier wait for the same scan ends.
    pub(in crate::directory) fn await_word(
        self: &Arc<Self>,
        (space, ingress, at): (SpaceId, u64, u64),
        limits: Arc<SessionLimits>,
        renews: Option<u64>,
    ) {
        let shared = self.clone();
        let replaced = self.stop.child_token();
        {
            let mut scans = self.undecided_scans.lock().unwrap();
            if let Some(earlier) = scans.insert((space, ingress), replaced.clone()) {
                earlier.cancel();
            }
        }
        self.tasks.spawn(async move {
            // The same wait owns the retry until it has the turn of the
            // space. A replacement can cancel either part.
            tokio::select! {
                _ = replaced.cancelled() => return,
                () = shared.time_or_word(renews, Some(&limits)) => (),
            }
            shared
                .retry_issue(space, HeldBy::Commit(ingress), at, Weak::new(), &replaced)
                .await;
            let mut scans = shared.undecided_scans.lock().unwrap();
            if !replaced.is_cancelled() {
                scans.remove(&(space, ingress));
            }
        });
    }
}
