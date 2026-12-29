//! Waits out a `busy` reply as the deployment asks, within a budget.
//!
//! A space that is moving, waking or over its quota answers `busy` with
//! the delay (`retry_after_ms`) after which to try again. A [`Client`]
//! retries for itself under its [`BusyRetry`] policy: a write is
//! journaled and confirmed once, then resent with the same event ID; a
//! read or subscription is asked again. It never retries sooner than the
//! deployment asked, and adds random jitter on top so that clients
//! refused together do not return together. The same policy limits how
//! long a write waits to connect again after its session ended.

use std::{
    future::Future,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{Client, ClientError, Failure, Result};

/// A client's own wait before it connects again: the first, and the longest
/// that it grows to (CONN-27).
pub(crate) const CONNECT_WAIT_MS: u32 = 250;
pub(crate) const MAX_CONNECT_WAIT_MS: u32 = 10_000;

/// The longest random time that a client adds before it connects again.
pub(crate) const MAX_CONNECT_JITTER: Duration = Duration::from_secs(60);

/// How a [`Client`] retries a request the deployment answers `busy`, and how
/// long a write goes on waiting for a server that ended its session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BusyRetry {
    /// How long one operation may spend waiting out `busy` replies, and
    /// waiting to connect again, in all. A wait that would end later is not
    /// made: the operation returns its last `busy` reply, or the reason why
    /// its session ended.
    pub max_wait: Duration,
    /// The shortest wait, even when the deployment asks for less.
    pub min_delay: Duration,
    /// The longest single wait for a `busy` reply, even when the deployment
    /// asks for more. A wait to connect again is never shorter than asked.
    pub max_delay: Duration,
    /// Random jitter added to each wait, as at most this percentage of
    /// it (capped at 100), never taking it past `max_delay`.
    pub jitter_pct: u8,
}

impl Default for BusyRetry {
    fn default() -> Self {
        Self {
            max_wait: Duration::from_secs(30),
            min_delay: Duration::from_millis(50),
            max_delay: Duration::from_secs(5),
            jitter_pct: 100,
        }
    }
}

impl BusyRetry {
    /// Retries nothing: the first `busy` reply is returned.
    pub fn none() -> Self {
        Self {
            max_wait: Duration::ZERO,
            ..Self::default()
        }
    }

    /// How long to wait before retrying after the deployment asked for
    /// `retry_after_ms`, `elapsed` into the operation's waiting, with
    /// `roll` a random number choosing the jitter; `None` to stop.
    ///
    /// Equivalent to [`delay_for_attempt`](Self::delay_for_attempt) at
    /// `attempt == 0`.
    pub fn delay(&self, retry_after_ms: u32, elapsed: Duration, roll: u64) -> Option<Duration> {
        self.delay_for_attempt(retry_after_ms, 0, elapsed, roll)
    }

    /// How long to wait before retry `attempt` (0-indexed) after the
    /// deployment asked for `retry_after_ms`, `elapsed` into the operation's
    /// waiting, with `roll` a random number choosing the jitter; `None` to stop.
    ///
    /// The base wait starts at `retry_after_ms` clamped to `[min_delay, max_delay]`
    /// (if `min_delay` is greater, it wins) and doubles on each subsequent
    /// attempt (`base * 2^attempt`, capped at `max_delay`), then adds up to
    /// `jitter_pct` percent of that grown base, all at most `max_delay`. So it
    /// is never less than the deployment asked for (unless that exceeds
    /// `max_delay`), spreads out herds that were refused together, and stops
    /// once the wait would end past `max_wait`.
    pub fn delay_for_attempt(
        &self,
        retry_after_ms: u32,
        attempt: u32,
        elapsed: Duration,
        roll: u64,
    ) -> Option<Duration> {
        let ceiling = self.max_delay.max(self.min_delay);
        let initial =
            Duration::from_millis(u64::from(retry_after_ms)).clamp(self.min_delay, ceiling);
        let shift = attempt.min(30);
        let base = initial.saturating_mul(1u32 << shift).min(ceiling);
        let span = base.as_nanos() * u128::from(self.jitter_pct.min(100)) / 100;
        // `span` is at most `base`, whose nanoseconds fit in a u64 for any
        // wait a u32 of milliseconds can ask for; a larger floor or ceiling
        // saturates.
        let span = u64::try_from(span).unwrap_or(u64::MAX);
        let jitter = Duration::from_nanos(roll % span.saturating_add(1));
        let wait = base.saturating_add(jitter).min(ceiling);
        (elapsed < self.max_wait && elapsed.saturating_add(wait) <= self.max_wait).then_some(wait)
    }

    /// How long to wait before attempt `attempt` (0-indexed) to connect again,
    /// when the server asked for `retry_after_ms`; `None` to stop. Waits at
    /// least as long as asked, and at least the client's own wait, which
    /// doubles with each attempt. `elapsed` and `roll` are as in
    /// [`delay_for_attempt`](Self::delay_for_attempt).
    fn delay_to_connect(
        &self,
        retry_after_ms: u32,
        attempt: u32,
        elapsed: Duration,
        roll: u64,
    ) -> Option<Duration> {
        let own = CONNECT_WAIT_MS
            .saturating_mul(1 << attempt.min(30))
            .min(MAX_CONNECT_WAIT_MS);
        let base = retry_after_ms.max(own);
        let policy = Self {
            max_delay: Duration::from_millis(base.into()) + MAX_CONNECT_JITTER,
            ..*self
        };
        policy.delay_for_attempt(base, 0, elapsed, roll)
    }
}

/// What kind of operation a [`BusyNotice`] is about.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BusyKind {
    /// A journaled write: a verb call, creation, save or root designation.
    Write,
    /// A resolution, description or read.
    Read,
    /// A subscription, opening or resuming.
    Follow,
}

/// A `busy` reply the client is about to wait out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct BusyNotice {
    pub kind: BusyKind,
    /// What the deployment asked for.
    pub retry_after_ms: u32,
    /// How long the client waits before trying again.
    pub wait: Duration,
    /// How many `busy` replies this operation has had, this one included.
    pub attempt: u32,
}

pub(crate) type BusyHook = Arc<dyn Fn(&BusyNotice) + Send + Sync>;

/// The `retry_after_ms` of a `busy` reply, if `error` is one.
pub(crate) fn busy_after(error: &(dyn std::error::Error + 'static)) -> Option<u32> {
    if let Some(error) = error.downcast_ref::<ClientError>() {
        return error.is_busy().then(|| error.retry_after_ms().unwrap_or(0));
    }
    let reply = &error.downcast_ref::<Failure>()?.0;
    (reply["status"] == "busy").then(|| retry_after(reply))
}

/// A `busy` reply's `retry_after_ms`: absent is zero, too large the most.
pub(crate) fn retry_after(reply: &serde_json::Value) -> u32 {
    reply["retry_after_ms"]
        .as_u64()
        .map_or(0, |ms| u32::try_from(ms).unwrap_or(u32::MAX))
}

/// One operation's waiting: its policy, how long it has waited, and how
/// many `busy` replies it has had.
pub(crate) struct Outage {
    policy: Option<BusyRetry>,
    hook: Option<BusyHook>,
    kind: BusyKind,
    start: Instant,
    attempt: u32,
}

impl Outage {
    /// How long to wait for `retry_after_ms`, if this operation is to
    /// retry at all.
    pub(crate) fn plan(&self, retry_after_ms: u32) -> Option<Duration> {
        let roll = crate::random::<8>().map_or(0, u64::from_le_bytes);
        self.policy?
            .delay_for_attempt(retry_after_ms, self.attempt, self.start.elapsed(), roll)
    }

    /// How long to wait before attempt `attempt` to connect again, if this
    /// operation is to go on at all.
    pub(crate) fn plan_connection(&self, retry_after_ms: u32, attempt: u32) -> Option<Duration> {
        let roll = crate::random::<8>().map_or(0, u64::from_le_bytes);
        self.policy?
            .delay_to_connect(retry_after_ms, attempt, self.start.elapsed(), roll)
    }

    /// How long this operation may still go on waiting.
    pub(crate) fn left(&self) -> Duration {
        self.policy.map_or(Duration::ZERO, |policy| {
            policy.max_wait.saturating_sub(self.start.elapsed())
        })
    }

    /// Reports the wait to the client's observer, then waits.
    pub(crate) async fn pause(&mut self, retry_after_ms: u32, wait: Duration) {
        self.attempt = self.attempt.saturating_add(1);
        if let Some(hook) = &self.hook {
            hook(&BusyNotice {
                kind: self.kind,
                retry_after_ms,
                wait,
                attempt: self.attempt,
            });
        }
        tokio::time::sleep(wait).await;
    }

    /// Waits out a `busy` reply asking for `retry_after_ms`: false, without
    /// waiting, when the policy says to stop.
    pub(crate) async fn wait(&mut self, retry_after_ms: u32) -> bool {
        let Some(wait) = self.plan(retry_after_ms) else {
            return false;
        };
        self.pause(retry_after_ms, wait).await;
        true
    }

    /// Runs `op` until it returns anything but a `busy` error, or this
    /// outage is over.
    pub(crate) async fn retrying<T, Fut>(&mut self, op: impl Fn() -> Fut) -> Result<T>
    where
        Fut: Future<Output = Result<T>>,
    {
        loop {
            let result = op().await;
            if let Err(error) = &result
                && let Some(after) = busy_after(error.as_ref())
                && self.wait(after).await
            {
                continue;
            }
            return result;
        }
    }
}

impl Client {
    /// Sets how this client, and the handles taken from it afterwards,
    /// retry a request the deployment answers `busy`. `None`, or
    /// [`BusyRetry::none`], returns the first `busy` reply.
    pub fn set_busy_retry(&mut self, policy: Option<BusyRetry>) {
        self.busy_retry = policy;
    }

    /// The current busy retry policy.
    pub fn busy_retry(&self) -> Option<BusyRetry> {
        self.busy_retry
    }

    /// Calls `hook` before each wait for a `busy` reply, on this client and
    /// the handles taken from it afterwards.
    pub fn on_busy(&mut self, hook: impl Fn(&BusyNotice) + Send + Sync + 'static) {
        self.busy_hook = Some(Arc::new(hook));
    }

    pub(crate) fn outage(&self, kind: BusyKind) -> Outage {
        Outage {
            policy: self.busy_retry,
            hook: self.busy_hook.clone(),
            kind,
            start: Instant::now(),
            attempt: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    fn policy(jitter_pct: u8) -> BusyRetry {
        BusyRetry {
            jitter_pct,
            ..BusyRetry::default()
        }
    }

    #[test]
    fn a_wait_is_never_shorter_than_asked_within_the_bounds() {
        let p = policy(0);
        for (asked, expected) in [
            (0, 50 * MS),
            (1, 50 * MS),
            (50, 50 * MS),
            (250, 250 * MS),
            (5_000, 5_000 * MS),
            (5_001, 5_000 * MS),
            (u32::MAX, 5_000 * MS),
        ] {
            assert_eq!(p.delay(asked, Duration::ZERO, u64::MAX), Some(expected));
        }
    }

    #[test]
    fn jitter_only_adds_up_to_its_share_and_never_past_the_ceiling() {
        let rolls = [
            0,
            1,
            7,
            12_500_000,
            62_500_000,
            62_500_001,
            u64::MAX / 3,
            u64::MAX,
        ];
        for (pct, share) in [(0, 0), (25, 25), (100, 100), (101, 100), (u8::MAX, 100)] {
            let p = policy(pct);
            for asked in [0, 1, 250, 4_000, 5_000, u32::MAX] {
                let base = Duration::from_millis(asked.into()).clamp(p.min_delay, p.max_delay);
                let most = (base + base * share / 100).min(p.max_delay);
                for roll in rolls {
                    let wait = p.delay(asked, Duration::ZERO, roll).unwrap();
                    assert!(
                        base <= wait && wait <= most,
                        "{pct} {asked} {roll}: {wait:?}"
                    );
                }
            }
        }
        // The roll picks evenly within the share, both ends included.
        let p = policy(25);
        assert_eq!(p.delay(250, Duration::ZERO, 0), Some(250 * MS));
        let span = (62_500_000_u64) + 1;
        assert_eq!(
            p.delay(250, Duration::ZERO, span - 1),
            Some(250 * MS + 62_500_000 * Duration::from_nanos(1))
        );
        assert_eq!(p.delay(250, Duration::ZERO, span), Some(250 * MS));
    }

    #[test]
    fn a_floor_above_the_ceiling_wins_without_panicking() {
        let p = BusyRetry {
            min_delay: Duration::from_secs(2),
            max_delay: Duration::from_secs(1),
            ..policy(25)
        };
        for asked in [0, 1_500, 3_000, u32::MAX] {
            assert_eq!(
                p.delay(asked, Duration::ZERO, u64::MAX),
                Some(Duration::from_secs(2))
            );
        }
        let huge = BusyRetry {
            max_wait: Duration::MAX,
            min_delay: Duration::MAX,
            max_delay: Duration::MAX,
            jitter_pct: 100,
        };
        assert_eq!(huge.delay(u32::MAX, Duration::MAX, u64::MAX), None);
        assert_eq!(huge.delay(0, Duration::ZERO, u64::MAX), Some(Duration::MAX));
    }

    #[test]
    fn the_budget_is_never_overshot() {
        let p = BusyRetry {
            max_wait: Duration::from_millis(1_000),
            ..policy(0)
        };
        assert_eq!(p.delay(250, 750 * MS, 0), Some(250 * MS));
        assert_eq!(p.delay(250, 751 * MS, 0), None);
        assert_eq!(p.delay(0, 1_000 * MS, 0), None);
        assert_eq!(p.delay(0, Duration::MAX, 0), None);
        // Jitter that would overshoot stops the retry rather than shrink.
        let jittered = BusyRetry {
            jitter_pct: 100,
            ..p
        };
        assert_eq!(jittered.delay(250, 600 * MS, 0), Some(250 * MS));
        assert_eq!(jittered.delay(250, 600 * MS, 250_000_000), None);
        for elapsed in [0, 1, 500, 999, 1_000] {
            for roll in [0, 1, u64::MAX] {
                if let Some(wait) = jittered.delay(u32::MAX, elapsed * MS, roll) {
                    assert!(elapsed * MS + wait <= p.max_wait);
                }
            }
        }
    }

    #[test]
    fn no_budget_retries_nothing() {
        for p in [
            BusyRetry::none(),
            BusyRetry {
                min_delay: Duration::ZERO,
                ..BusyRetry::none()
            },
        ] {
            for asked in [0, 1, 250, u32::MAX] {
                assert_eq!(p.delay(asked, Duration::ZERO, 0), None);
            }
        }
    }

    #[test]
    fn a_wait_to_connect_is_as_long_as_asked_and_grows_to_ten_seconds() {
        let p = policy(0);
        let wait = |asked, attempt| p.delay_to_connect(asked, attempt, Duration::ZERO, 0);
        assert_eq!(wait(0, 0), Some(250 * MS));
        assert_eq!(wait(1_000, 0), Some(1_000 * MS));
        assert_eq!(wait(1_000, 3), Some(2_000 * MS));
        assert_eq!(wait(0, u32::MAX), Some(10_000 * MS));
        // Longer than the longest wait for a `busy` reply.
        assert_eq!(wait(20_000, 0), Some(20_000 * MS));
        // The wait is not shortened to fit the budget.
        assert_eq!(wait(30_000, 0), Some(30_000 * MS));
        assert_eq!(wait(30_001, 0), None);
        assert_eq!(p.delay_to_connect(1_000, 0, 29_001 * MS, 0), None);
        assert_eq!(
            BusyRetry::none().delay_to_connect(0, 0, Duration::ZERO, 0),
            None
        );
    }

    #[test]
    fn clients_that_wait_to_connect_spread_out_by_a_minute_at_most() {
        let p = BusyRetry {
            max_wait: Duration::MAX,
            ..policy(100)
        };
        let latest = |asked: u32| {
            let base = u64::from(asked) * 1_000_000;
            p.delay_to_connect(asked, 0, Duration::ZERO, base)
        };
        assert_eq!(latest(1_000), Some(2_000 * MS));
        assert_eq!(latest(600_000), Some(660_000 * MS));
    }

    #[test]
    fn busy_replies_are_recognized_as_errors_and_failures() {
        use serde_json::json;
        let failure = |reply| -> Box<dyn std::error::Error + Send + Sync> { Failure(reply).into() };
        assert_eq!(
            busy_after(failure(json!({"status":"busy","retry_after_ms":40})).as_ref()),
            Some(40)
        );
        assert_eq!(
            busy_after(failure(json!({"status":"busy"})).as_ref()),
            Some(0)
        );
        assert_eq!(
            busy_after(failure(json!({"status":"busy","retry_after_ms":u64::MAX})).as_ref()),
            Some(u32::MAX)
        );
        assert_eq!(
            busy_after(failure(json!({"status":"refused"})).as_ref()),
            None
        );
        let classified: Box<dyn std::error::Error + Send + Sync> =
            ClientError::classify(failure(json!({"status":"busy","retry_after_ms":7}))).into();
        assert_eq!(busy_after(classified.as_ref()), Some(7));
        let other: Box<dyn std::error::Error + Send + Sync> = ClientError::Timeout.into();
        assert_eq!(busy_after(other.as_ref()), None);
    }

    #[test]
    fn backoff_grows_per_attempt_up_to_max_delay_with_default_jitter() {
        let p = policy(0);
        assert_eq!(
            p.delay_for_attempt(100, 0, Duration::ZERO, 0),
            Some(100 * MS)
        );
        assert_eq!(
            p.delay_for_attempt(100, 1, Duration::ZERO, 0),
            Some(200 * MS)
        );
        assert_eq!(
            p.delay_for_attempt(100, 2, Duration::ZERO, 0),
            Some(400 * MS)
        );
        assert_eq!(
            p.delay_for_attempt(100, 3, Duration::ZERO, 0),
            Some(800 * MS)
        );
        assert_eq!(
            p.delay_for_attempt(100, 4, Duration::ZERO, 0),
            Some(1_600 * MS)
        );
        assert_eq!(
            p.delay_for_attempt(100, 5, Duration::ZERO, 0),
            Some(3_200 * MS)
        );
        assert_eq!(
            p.delay_for_attempt(100, 6, Duration::ZERO, 0),
            Some(5_000 * MS)
        );
        assert_eq!(
            p.delay_for_attempt(100, u32::MAX, Duration::ZERO, 0),
            Some(5_000 * MS)
        );

        // Default policy uses 100% additive jitter (doubling the spread up to max_delay).
        let def = BusyRetry::default();
        assert_eq!(def.jitter_pct, 100);
        assert_eq!(
            def.delay_for_attempt(100, 1, Duration::ZERO, 0),
            Some(200 * MS)
        );
        let max_wait = def
            .delay_for_attempt(100, 1, Duration::ZERO, 200_000_000)
            .unwrap();
        assert_eq!(max_wait, 400 * MS);
    }
}
