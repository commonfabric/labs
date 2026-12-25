//! Bounds how long the events of rules keep the other users of a space waiting
//! (VIEW-112).
use super::*;
use crate::directory::application::Worker;
use std::time::Duration;

/// How long a round for which nobody waits sends events at least.
const LEAST: Duration = Duration::from_millis(50);

/// How much longer than its trigger queries such a round sends events. A round
/// evaluates each query twice, so a shorter one would mostly run queries.
const SHARE: u32 = 4;

/// One turn of a space in which its rules send events.
pub(super) struct Round {
    began: Instant,
    /// How long it sends events, where the queries do not decide it.
    limit: Option<Duration>,
    queries: Duration,
    sending: Duration,
    /// The rules that have sent an event, each with its instance.
    served: BTreeSet<([u8; 32], RuleId)>,
}

impl Round {
    /// A round whose events belong to a commit or a read that is `awaited`, or
    /// one for which nobody waits.
    pub(super) fn new(application: &Worker, awaited: bool) -> Self {
        let limit = match awaited {
            true => Some(Duration::MAX),
            false => application.round_limit(),
        };
        Self {
            began: Instant::now(),
            limit,
            queries: Duration::ZERO,
            sending: Duration::ZERO,
            served: BTreeSet::new(),
        }
    }

    /// Runs a trigger query.
    pub(super) fn query<T>(&mut self, run: impl FnOnce() -> T) -> T {
        let began = Instant::now();
        let result = run();
        self.queries += began.elapsed();
        result
    }

    /// Records that `rule` has sent an event, which it began at `began`.
    pub(super) fn sent(&mut self, rule: ([u8; 32], RuleId), began: Instant) {
        self.served.insert(rule);
        self.sending += began.elapsed();
    }

    /// Whether the round has sent events for long enough.
    pub(super) fn is_over(&self) -> bool {
        let limit = self
            .limit
            .unwrap_or_else(|| LEAST.max(self.queries * SHARE));
        !self.served.is_empty() && self.sending >= limit
    }

    /// Whether `rule` leaves its other events to the next round. Every rule can
    /// send one event in each round, so no rule waits for another one to finish.
    pub(super) fn holds(&self, rule: ([u8; 32], RuleId)) -> bool {
        self.is_over() && self.served.contains(&rule)
    }

    /// The earliest time of the next round. The space is free until then for as
    /// long as this round has held it.
    pub(super) fn next(&self) -> u64 {
        now() + self.began.elapsed().as_millis() as u64
    }
}
