//! The notices of runs on their way to the callers that follow at that
//! moment (RUN-8). Nothing here is stored.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

use harness_loop::Notices;
use harness_records::{Notice, SessionId};
use tokio::sync::mpsc;

/// How many notices wait for one follow. A follow whose caller reads more
/// slowly loses the notices past them, and every event that says what they
/// said is in the log (RUN-8).
const WAITING: usize = 256;

type Followers = HashMap<SessionId, Vec<mpsc::Sender<Notice>>>;

/// The follows of every session.
#[derive(Default)]
pub(crate) struct Hub {
    followers: Mutex<Followers>,
}

/// One follow's place among those of its session, until it is dropped.
pub(crate) struct Listening {
    hub: Arc<Hub>,
    session: SessionId,
    pub(crate) notices: mpsc::Receiver<Notice>,
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, Followers> {
        self.followers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Sends the notices of `session` from now on to the returned value.
    pub(crate) fn listen(self: &Arc<Self>, session: &SessionId) -> Listening {
        let (sender, notices) = mpsc::channel(WAITING);
        self.lock().entry(session.clone()).or_default().push(sender);
        Listening {
            hub: self.clone(),
            session: session.clone(),
            notices,
        }
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.notices.close();
        let mut followers = self.hub.lock();
        if let Some(held) = followers.get_mut(&self.session) {
            held.retain(|sender| !sender.is_closed());
            if held.is_empty() {
                followers.remove(&self.session);
            }
        }
    }
}

impl Notices for Hub {
    fn notice(&self, notice: Notice) {
        if let Some(held) = self.lock().get(&notice.session) {
            for sender in held {
                let _ = sender.try_send(notice.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use harness_records::NoticeBody;

    use super::*;

    fn notice(session: &str, text: &str) -> Notice {
        Notice {
            session: session.into(),
            run: "run".into(),
            body: NoticeBody::ModelPart {
                attempt: "attempt".into(),
                text: text.into(),
            },
        }
    }

    #[test]
    fn a_notice_reaches_the_follows_of_its_session_and_no_other() {
        let hub = Arc::new(Hub::default());
        let mut one = hub.listen(&"one".into());
        let mut other = hub.listen(&"other".into());
        hub.notice(notice("one", "a"));
        assert_eq!(one.notices.try_recv().unwrap(), notice("one", "a"));
        assert!(other.notices.try_recv().is_err());
        drop((one, other));
        assert!(hub.lock().is_empty());
    }

    #[test]
    fn a_follow_that_reads_nothing_holds_a_bounded_number_of_notices() {
        let hub = Arc::new(Hub::default());
        let mut slow = hub.listen(&"one".into());
        for _ in 0..2 * WAITING {
            hub.notice(notice("one", "a"));
        }
        let mut held = 0;
        while slow.notices.try_recv().is_ok() {
            held += 1;
        }
        assert_eq!(held, WAITING);
    }
}
