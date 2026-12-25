//! Bounds how long the events of rules keep the other users of a space waiting
//! (VIEW-112).
use super::*;
use crate::directory::application::Worker;
use std::time::Duration;

/// How long a round for which nobody waits sends events at least.
const LEAST: Duration = Duration::from_millis(50);

/// How much longer than everything else that it does such a round sends events.
/// It evaluates each trigger query at least twice, so a shorter one would mostly
/// run queries.
const SHARE: u32 = 4;

/// How long such a round sends events at most.
const MOST: Duration = Duration::from_millis(500);

/// One turn of a space in which its rules send events.
pub(super) struct Round {
    began: Instant,
    /// How long it sends events, where its other work does not decide it.
    limit: Option<Duration>,
    sending: Duration,
    /// The rules that have sent an event, each with its instance.
    served: BTreeSet<([u8; 32], RuleId)>,
    tries: u32,
}

impl Drop for Round {
    fn drop(&mut self) {
        println!(
            "TRACE round {:?} sending {:?} tries {}",
            self.began.elapsed(),
            self.sending,
            self.tries
        );
    }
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
            sending: Duration::ZERO,
            served: BTreeSet::new(),
            tries: 0,
        }
    }

    /// Records the time since `began`, in which `rule` has `sent` an event or
    /// found that it was sent before.
    pub(super) fn tried(&mut self, rule: ([u8; 32], RuleId), began: Instant, sent: bool) {
        if sent {
            self.served.insert(rule);
            self.tries += 1;
        }
        self.sending += began.elapsed();
    }

    /// Whether the round has sent events for long enough.
    pub(super) fn is_over(&self) -> bool {
        if self.served.is_empty() {
            return false;
        }
        let limit = self.limit.unwrap_or_else(|| {
            let other = self.began.elapsed().saturating_sub(self.sending);
            (other * SHARE).clamp(LEAST, MOST)
        });
        self.sending >= limit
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
