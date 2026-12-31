//! Keeps what the last events left in their tabs, for an answer that gets lost.
//!
//! A connection can end between the commit of an event and its answer. The page
//! then asks for the outcome (CALL-18), which the space has stored. What the
//! event changed in the tab is in no store (DATA-24), so this table holds it for
//! a while in memory. Without it the page says that the event was saved and
//! that it could not get the values.

use super::*;
use std::{
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

/// Limits count the packed values, retained evidence and the entry itself.
const SESSION_BYTES: usize = 1024 * 1024;
const SERVER_BYTES: usize = 16 * 1024 * 1024;

/// Longer than a page needs to connect again after a short interruption.
const AGE: Duration = Duration::from_secs(600);

/// One event of one session. Only a session with the same key gets the values,
/// and only by asking for this event.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Asked {
    /// The key that signs for the session.
    pub signer: [u8; 32],
    pub space: [u8; 32],
    pub event: Retry,
    /// What the values say of the lists of the tab. A session that may learn
    /// less, or does not understand it, does not get them (CLIENT-143).
    pub told: client::Told,
}

impl Asked {
    /// Names `event` as the page names it when it asks for the outcome.
    pub(crate) fn by(
        session: &crate::lifecycle::chain::Verified,
        actor: PrincipalId,
        event: &EventMessage,
    ) -> Option<Self> {
        Some(Self {
            signer: session.signer().digest(),
            space: event.space.as_slice().try_into().ok()?,
            event: Retry::from_message(actor, event)?,
            told: session.told(),
        })
    }
}

/// What an event left in its tab.
#[derive(Clone)]
pub(crate) struct Kept {
    /// The view that sent the event, when the page stated one.
    pub subscription: Option<u32>,
    pub instance: [u8; 32],
    pub plan: PlanHash,
    pub event: Vec<u8>,
    /// For the instance of the event, and for each one whose verb it called.
    pub results: Vec<client::SessionResult>,
}

impl Kept {
    /// Uses the control only to choose among the session's current views.
    pub(crate) fn new(
        message: &EventMessage,
        (instance, plan): ([u8; 32], PlanHash),
        results: Vec<client::SessionResult>,
    ) -> Self {
        let subscription =
            commonfabric_core_protocol::statement::Statement::decode(&message.statement)
                .ok()
                .and_then(|statement| statement.control)
                .map(|control| control.sub_id);
        Self {
            subscription,
            instance,
            plan,
            event: message.client_event_id.clone(),
            results,
        }
    }

    /// Leaves out what the browser of `session` cannot read. One of an earlier
    /// build knows no result that names its instance, and would lose the rest of
    /// the frame with it.
    pub(crate) fn for_session(mut self, session: &crate::lifecycle::chain::Verified) -> Self {
        let named = session.called_values;
        self.results
            .retain(|result| named || result.called.is_none());
        self
    }
}

struct Entry {
    asked: Asked,
    kept: Kept,
    /// A call has no outcome yet. No query may read these values.
    pending: bool,
    bytes: usize,
    at: Instant,
}

/// The entries of one session.
#[derive(Default)]
struct Own {
    /// Their numbers, the oldest first.
    entries: BTreeSet<u64>,
    bytes: usize,
}

#[derive(Default)]
struct Entries {
    /// All entries by their numbers, which count up.
    entries: BTreeMap<u64, Entry>,
    sessions: BTreeMap<[u8; 32], Own>,
    bytes: usize,
    next: u64,
}

impl Entries {
    fn remove(&mut self, number: u64) {
        let Some(entry) = self.entries.remove(&number) else {
            return;
        };
        let signer = entry.asked.signer;
        let own = self
            .sessions
            .get_mut(&signer)
            .expect("session of an answer");
        own.entries.remove(&number);
        own.bytes -= entry.bytes;
        self.bytes -= entry.bytes;
        if own.entries.is_empty() {
            self.sessions.remove(&signer);
        }
    }

    /// The oldest entry of the server is also the oldest one of its session.
    fn oldest(&self) -> Option<(u64, Instant)> {
        let (&number, entry) = self.entries.first_key_value()?;
        Some((number, entry.at))
    }

    /// Removes entries, the oldest first, until the limits of the session and
    /// of the server admit `bytes` more.
    fn make_room(&mut self, signer: &[u8; 32], bytes: usize) {
        let full = |own: &Own| own.bytes + bytes > SESSION_BYTES;
        while let Some(own) = self.sessions.get(signer)
            && full(own)
            && let Some(&first) = own.entries.first()
        {
            self.remove(first);
        }
        while self.bytes + bytes > SERVER_BYTES
            && let Some((number, _)) = self.oldest()
        {
            self.remove(number);
        }
    }
}

/// A call has a place among the answers, subject to the same limits. The
/// caller holds only its number, so eviction also frees a stalled call's data.
pub(crate) struct Pending {
    answers: Weak<Answers>,
    number: u64,
}

impl Pending {
    /// The committed receipt can be shown. Keep the original age and place.
    pub(crate) fn publish(mut self) {
        if let Some(answers) = std::mem::take(&mut self.answers).upgrade() {
            let mut entries = answers.0.lock().expect("kept answers");
            if let Some(entry) = entries.entries.get_mut(&self.number) {
                entry.pending = false;
            }
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let Some(answers) = self.answers.upgrade() else {
            return;
        };
        answers.0.lock().expect("kept answers").remove(self.number);
    }
}

/// The values of all sessions of this server.
#[derive(Default)]
pub(crate) struct Answers(Mutex<Entries>);

impl Answers {
    pub(crate) fn keep(&self, asked: Asked, kept: Kept) {
        self.keep_at(asked, kept, false, Instant::now());
    }

    /// Reserves space while a call waits for another space (CLIENT-144).
    pub(crate) fn pending(self: &Arc<Self>, asked: Asked, kept: Kept) -> Option<Pending> {
        let number = self.keep_at(asked, kept, true, Instant::now())?;
        Some(Pending {
            answers: Arc::downgrade(self),
            number,
        })
    }

    /// Finds what `asked` left. An answer can get lost again, so the values stay.
    /// The caller checks what the session may see now.
    pub(crate) fn find(&self, asked: &Asked) -> Option<Kept> {
        self.find_at(asked, Instant::now())
    }

    /// Removes what is too old, also from sessions that do nothing any more.
    pub(crate) fn sweep(&self) {
        self.sweep_at(Instant::now());
    }

    fn keep_at(&self, asked: Asked, kept: Kept, pending: bool, now: Instant) -> Option<u64> {
        let results = kept.results.iter();
        let bytes = results
            .map(commonfabric_core_abi::session_result_bytes)
            .sum::<Option<usize>>()?;
        // The key and the entry take memory too, also for an event that left
        // nothing.
        let bytes = bytes + kept.event.len() + size_of::<Entry>();
        if bytes > SESSION_BYTES {
            return None;
        }
        let mut entries = self.0.lock().expect("kept answers");
        entries.make_room(&asked.signer, bytes);
        let number = entries.next;
        entries.next += 1;
        entries.bytes += bytes;
        let own = entries.sessions.entry(asked.signer).or_default();
        own.entries.insert(number);
        own.bytes += bytes;
        let entry = Entry {
            asked,
            kept,
            pending,
            bytes,
            at: now,
        };
        entries.entries.insert(number, entry);
        Some(number)
    }

    fn find_at(&self, asked: &Asked, now: Instant) -> Option<Kept> {
        let entries = self.0.lock().expect("kept answers");
        let own = entries.sessions.get(&asked.signer)?.entries.iter().rev();
        let entry = (own.filter_map(|number| entries.entries.get(number))).find(|entry| {
            let before = entry.asked;
            !entry.pending
                && before.space == asked.space
                && before.event == asked.event
                && (before.told == asked.told
                    || before.told == client::Told::Nothing
                    || asked.told == client::Told::Places)
        })?;
        (now.duration_since(entry.at) <= AGE).then(|| entry.kept.clone())
    }

    fn sweep_at(&self, now: Instant) {
        let mut entries = self.0.lock().expect("kept answers");
        while let Some((number, at)) = entries.oldest()
            && now.duration_since(at) > AGE
        {
            entries.remove(number);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(signer: u8, event: u8) -> Asked {
        Asked {
            signer: [signer; 32],
            space: [7; 32],
            event: Retry {
                principal: [1; 32],
                event: [event; 32],
                target: [2; 32],
            },
            told: client::Told::Places,
        }
    }

    /// A value of `size` bytes.
    fn kept(size: usize) -> Kept {
        let slot = FieldUse {
            relation: RelationId(1),
            field: FieldId(1),
        };
        let value = client::views::Field {
            wrapped: false,
            reason: None,
            value: Some(Stored::Bytes(vec![7; size])),
            labels: vec![],
            references: Default::default(),
        };
        Kept {
            subscription: None,
            instance: [3; 32],
            plan: PlanHash([4; 32]),
            event: vec![9; 24],
            results: vec![client::SessionResult {
                event: vec![9; 24],
                called: None,
                plan: PlanHash([4; 32]),
                changes: client::TabChanges {
                    fields: Some(vec![(slot, value)]),
                    ..Default::default()
                },
            }],
        }
    }

    #[test]
    fn values_belong_to_one_event_of_one_session() {
        let answers = Answers::default();
        answers.keep(asked(1, 1), kept(8));
        let found = |asked| answers.find(&asked).is_some();
        assert!(found(asked(1, 1)));
        // An answer can get lost twice.
        assert!(found(asked(1, 1)));
        assert!(!found(asked(1, 2)));
        assert!(!found(asked(2, 1)));
        let mut elsewhere = asked(1, 1);
        elsewhere.space = [8; 32];
        assert!(!found(elsewhere));
        let mut other_person = asked(1, 1);
        other_person.event.principal = [5; 32];
        assert!(!found(other_person));
        let mut limited = asked(1, 1);
        limited.told = client::Told::Rows;
        assert!(!found(limited));
        let mut narrower = asked(1, 3);
        narrower.told = client::Told::Rows;
        answers.keep(narrower, kept(8));
        assert!(found(asked(1, 3)));
        narrower.told = client::Told::Nothing;
        assert!(!found(narrower));
    }

    #[test]
    fn a_session_loses_its_own_oldest_values_first() {
        let answers = Answers::default();
        answers.keep(asked(2, 1), kept(8));
        for event in 1..=3 {
            answers.keep(asked(1, event), kept(SESSION_BYTES / 2 - 1024));
        }
        assert!(answers.find(&asked(1, 1)).is_none());
        assert!(answers.find(&asked(1, 2)).is_some());
        assert!(answers.find(&asked(1, 3)).is_some());
        assert!(answers.find(&asked(2, 1)).is_some());
        // Values above the limit of the session push nothing out.
        answers.keep(asked(1, 4), kept(SESSION_BYTES));
        assert!(answers.find(&asked(1, 4)).is_none());
        assert!(answers.find(&asked(1, 3)).is_some());
    }

    #[test]
    fn a_kept_event_counts_toward_the_limit_of_its_session() {
        let answers = Answers::default();
        let with_event = |bytes| Kept {
            event: vec![0; bytes],
            ..kept(8)
        };
        answers.keep(asked(1, 1), with_event(SESSION_BYTES));
        assert!(answers.find(&asked(1, 1)).is_none());
        for event in 2..=4 {
            answers.keep(asked(1, event), with_event(SESSION_BYTES / 2 - 1024));
        }
        assert!(answers.find(&asked(1, 2)).is_none());
        assert!(answers.find(&asked(1, 4)).is_some());
    }

    #[test]
    fn the_server_drops_the_oldest_values_of_all_sessions() {
        let answers = Answers::default();
        let now = Instant::now();
        let full = SERVER_BYTES / SESSION_BYTES;
        for signer in 0..=full {
            let at = now + Duration::from_millis(signer as u64);
            answers.keep_at(
                asked(signer as u8, 1),
                kept(SESSION_BYTES - 1024),
                false,
                at,
            );
        }
        assert!(answers.find(&asked(0, 1)).is_none());
        assert!(answers.find(&asked(1, 1)).is_some());
        assert!(answers.0.lock().unwrap().bytes <= SERVER_BYTES);
    }

    #[test]
    fn a_call_returns_values_only_after_a_visible_commit() {
        let answers = Arc::new(Answers::default());
        let sent = asked(1, 1);
        let first = answers.pending(sent, kept(8)).unwrap();
        let refused = answers.pending(asked(1, 2), kept(8)).unwrap();
        assert!(answers.find(&sent).is_none());
        drop(refused);
        first.publish();
        assert!(answers.find(&sent).is_some());
        assert!(answers.find(&asked(1, 2)).is_none());
        assert_eq!(answers.0.lock().unwrap().entries.len(), 1);
        drop(answers.pending(asked(2, 1), kept(8)));
        assert_eq!(answers.0.lock().unwrap().sessions.len(), 1);
    }

    #[test]
    fn stalled_calls_share_the_age_and_byte_limits_of_answers() {
        let answers = Arc::new(Answers::default());
        let sent = asked(1, 1);
        assert!(answers.pending(sent, kept(SESSION_BYTES)).is_none());
        let evicted = answers.pending(sent, kept(SESSION_BYTES - 1024)).unwrap();
        let expired = answers.pending(asked(1, 2), kept(2048)).unwrap();
        evicted.publish();
        assert!(answers.find(&sent).is_none());
        answers.sweep_at(Instant::now() + AGE + Duration::from_secs(1));
        expired.publish();
        assert!(answers.find(&asked(1, 2)).is_none());
        let entries = answers.0.lock().unwrap();
        assert!(entries.sessions.is_empty());
        assert_eq!(entries.bytes, 0);
    }

    #[test]
    fn old_values_are_not_given_and_leave_the_memory() {
        let answers = Answers::default();
        let now = Instant::now();
        answers.keep_at(asked(1, 1), kept(8), false, now);
        let later = now + AGE + Duration::from_secs(1);
        assert!(answers.find_at(&asked(1, 1), now + AGE).is_some());
        assert!(answers.find_at(&asked(1, 1), later).is_none());
        answers.sweep_at(later);
        let entries = answers.0.lock().unwrap();
        assert!(entries.sessions.is_empty());
        assert_eq!(entries.bytes, 0);
    }
}
