//! When a client connects again by itself, and how long it waits first.
//!
//! A session ends because its connection was lost, or because the deployment
//! says so with a reason. [`Ended`] reads which of these an error reports.
//! [`Waits`] keeps the waits of one session that a program keeps open: each
//! attempt waits longer than the one before it, until a session has stayed
//! open for a while.

use std::time::Duration;

use tokio::time::{Instant, sleep_until};

use crate::{ClientError, Failure};

/// The wait before the first attempt.
const FIRST: Duration = Duration::from_millis(250);
/// The longest wait of a client that connects again by itself.
const LONGEST: Duration = Duration::from_secs(10);
/// The longest wait between the requests of a program for a connection that
/// the client does not open by itself.
const LONGEST_ASKED: Duration = Duration::from_secs(60);
/// The most time that chance adds to a wait.
const MOST_ADDED: Duration = Duration::from_secs(60);
/// A session that stays open longer than this starts the waits again.
const SETTLED: Duration = Duration::from_secs(30);

/// How a session ended, or why one could not be opened.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Ended {
    /// Whether the client connects again without being asked.
    pub by_itself: bool,
    /// The deployment no longer accepts a delegation of the session.
    pub authority: bool,
    /// The time that the deployment asked the client to wait.
    pub stated: Duration,
}

impl Ended {
    /// A connection that was lost without a reason.
    pub const LOST: Self = Self {
        by_itself: true,
        authority: false,
        stated: Duration::ZERO,
    };

    /// Reads the error of a session that ended or was not opened.
    pub fn of(error: &(dyn std::error::Error + Send + Sync + 'static)) -> Self {
        let Some(Failure(reply)) = error.downcast_ref() else {
            return Self {
                by_itself: ClientError::is_lost_connection(error),
                ..Self::default()
            };
        };
        let stated = reply["retry_after_ms"].as_u64().map(Duration::from_millis);
        let reason = reply["reason"].as_str();
        Self {
            by_itself: match (reply["status"].as_str(), reason) {
                (Some("closing"), Some("restart" | "expired"))
                | (Some("refused"), Some("unavailable")) => true,
                (Some("closing" | "refused"), Some("unknown")) => stated.is_some(),
                _ => false,
            },
            authority: reason == Some("authority"),
            stated: stated.unwrap_or_default(),
        }
    }
}

/// The waits before the connections that replace one session.
#[derive(Clone, Debug, Default)]
pub struct Waits {
    /// How many waits there were since a session last stayed open.
    attempts: u32,
    /// When the present session opened.
    opened: Option<Instant>,
    /// When the next attempt may start.
    ready: Option<Instant>,
}

impl Waits {
    /// Records that a session opened.
    pub fn opened(&mut self) {
        self.opened = Some(Instant::now());
        self.ready = None;
    }

    /// Whether a session is open, as far as these waits were told.
    pub fn is_open(&self) -> bool {
        self.opened.is_some()
    }

    /// Records that the session ended or that an attempt failed. The next
    /// attempt waits from now.
    pub fn ended(&mut self, end: Ended) {
        let now = Instant::now();
        if let Some(opened) = self.opened.take()
            && now - opened > SETTLED
        {
            self.attempts = 0;
        }
        let roll = crate::random::<8>().map_or(0, u64::from_le_bytes);
        self.ready = now.checked_add(wait(self.attempts, end, roll));
        self.attempts = self.attempts.saturating_add(1);
    }

    /// When the next attempt may start, if it has to wait.
    pub fn ready(&self) -> Option<Instant> {
        self.ready
    }

    /// Waits until the next attempt may start.
    pub async fn pause(&self) {
        if let Some(ready) = self.ready {
            sleep_until(ready).await;
        }
    }
}

/// The wait before an attempt that `attempts` waits came before. `roll` is a
/// random number that chooses the added time.
fn wait(attempts: u32, end: Ended, roll: u64) -> Duration {
    let longest = if end.by_itself {
        LONGEST
    } else {
        LONGEST_ASKED
    };
    let own = FIRST.saturating_mul(1 << attempts.min(16)).min(longest);
    let base = own.max(end.stated);
    let most = u64::try_from(base.min(MOST_ADDED).as_nanos()).unwrap_or(u64::MAX);
    base.saturating_add(Duration::from_nanos(roll % most.saturating_add(1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    const MS: Duration = Duration::from_millis(1);

    fn asked(ms: u32) -> Ended {
        Ended {
            stated: ms * MS,
            ..Ended::LOST
        }
    }

    #[test]
    fn t_conn_17_a_client_connects_by_itself_only_where_the_reason_allows_it() {
        let end = |status: &str, reason: &str, ms: Option<u64>| {
            Ended::of(&Failure(
                json!({"status":status,"reason":reason,"retry_after_ms":ms}),
            ))
        };
        for (status, reason, without, with) in [
            ("closing", "restart", true, true),
            ("closing", "expired", true, true),
            ("closing", "authority", false, false),
            ("closing", "features", false, false),
            ("closing", "protocol", false, false),
            ("closing", "unknown", false, true),
            ("refused", "features", false, false),
            ("refused", "update-required", false, false),
            ("refused", "authentication", false, false),
            ("refused", "unavailable", true, true),
            ("refused", "unknown", false, true),
        ] {
            assert_eq!(end(status, reason, None).by_itself, without, "{reason}");
            let stated = end(status, reason, Some(700));
            assert_eq!(stated.by_itself, with, "{reason}");
            assert_eq!(stated.stated, 700 * MS);
            assert_eq!(stated.authority, reason == "authority");
        }
        // The answer to one request says nothing about the session.
        let request = Failure(json!({"status":"refused","class":"unavailable"}));
        assert!(!Ended::of(&request).by_itself);
        assert_eq!(Ended::of(&ClientError::Timeout), Ended::LOST);
        let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        assert_eq!(Ended::of(&reset), Ended::LOST);
        assert!(!Ended::of(&ClientError::Protocol("damaged".into())).by_itself);
    }

    #[test]
    fn t_conn_17_the_own_wait_doubles_between_its_bounds() {
        let waits = |end| [0, 1, 2, 5, 6, 8, 9, u32::MAX].map(|n| wait(n, end, 0).as_millis());
        let own = waits(Ended::LOST);
        assert_eq!(own, [250, 500, 1000, 8000, 10000, 10000, 10000, 10000]);
        let asked = waits(Ended::default());
        assert_eq!(asked, [250, 500, 1000, 8000, 16000, 60000, 60000, 60000]);
    }

    #[test]
    fn t_conn_17_a_wait_is_the_longer_one_and_at_most_as_much_again() {
        for (attempts, stated, base) in [
            (0, 0, 250),
            (0, 249, 250),
            (0, 700, 700),
            (2, 700, 1_000),
            (9, 45_000, 45_000),
        ] {
            let least = wait(attempts, asked(stated), 0);
            assert_eq!(least, base * MS);
            let most = u64::from(base) * 1_000_000;
            assert_eq!(wait(attempts, asked(stated), most), 2 * least);
            assert_eq!(wait(attempts, asked(stated), most + 1), least);
        }
        // Chance adds no more than a minute.
        let hour = asked(3_600_000);
        let minute = Duration::from_secs(60);
        assert_eq!(wait(0, hour, 60_000_000_000), hour.stated + minute);
        for roll in [0, 1, u64::MAX / 3, u64::MAX] {
            let wait = wait(0, hour, roll);
            assert!(hour.stated <= wait && wait <= hour.stated + minute);
        }
    }

    #[test]
    fn t_conn_17_only_a_session_that_stayed_open_starts_the_waits_again() {
        let mut waits = Waits::default();
        let mut next = |open: Option<Duration>| {
            waits.opened = open.and_then(|open| Instant::now().checked_sub(open));
            waits.ended(Ended::LOST);
            waits.attempts
        };
        assert_eq!(next(None), 1);
        assert_eq!(next(None), 2);
        assert_eq!(next(Some(Duration::from_secs(29))), 3);
        assert_eq!(next(Some(Duration::from_secs(31))), 1);
    }
}
