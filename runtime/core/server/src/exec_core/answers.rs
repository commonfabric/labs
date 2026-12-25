//! Keeps what the last events left in their tabs, for an answer that gets lost.
//!
//! A connection can end between the commit of an event and its answer. The page
//! then asks for the outcome (CALL-18), which the space has stored. What the
//! event changed in the tab is in no store (DATA-24), so this table holds it for
//! a while in memory. Without it the page says that the event was saved and
//! that it could not get the values.

use super::*;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

/// Limits count the bytes that the values take in a frame.
const SESSION_BYTES: usize = 1024 * 1024;
const SERVER_BYTES: usize = 16 * 1024 * 1024;

/// Longer than a page needs to connect again after a short interruption.
const AGE: Duration = Duration::from_secs(600);

/// One event of one session. Only this session gets the values, and only by
/// asking for this event.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Asked {
    /// The key that signs for the session.
    pub signer: [u8; 32],
    pub space: [u8; 32],
    pub event: Retry,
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
        })
    }
}

/// What an event left in its tab.
#[derive(Clone)]
pub(crate) struct Kept {
    pub instance: [u8; 32],
    pub result: client::SessionResult,
}

struct Entry {
    asked: Asked,
    kept: Kept,
    bytes: usize,
    at: Instant,
}

#[derive(Default)]
struct Entries {
    /// The entries of each session, the oldest first.
    sessions: BTreeMap<[u8; 32], VecDeque<Entry>>,
    bytes: usize,
}

impl Entries {
    /// Removes the oldest entry of a session.
    fn drop_first(&mut self, signer: &[u8; 32]) {
        let Some(entries) = self.sessions.get_mut(signer) else {
            return;
        };
        if let Some(entry) = entries.pop_front() {
            self.bytes -= entry.bytes;
        }
        if entries.is_empty() {
            self.sessions.remove(signer);
        }
    }

    fn oldest(&self) -> Option<([u8; 32], Instant)> {
        let first =
            |(signer, entries): (&[u8; 32], &VecDeque<Entry>)| Some((*signer, entries.front()?.at));
        (self.sessions.iter().filter_map(first)).min_by_key(|(_, at)| *at)
    }

    /// Removes entries, the oldest first, until the limits of the session and
    /// of the server admit `bytes` more.
    fn make_room(&mut self, signer: &[u8; 32], bytes: usize, now: Instant) {
        while let Some(entries) = self.sessions.get(signer)
            && let Some(first) = entries.front()
            && (now.duration_since(first.at) > AGE
                || entries.iter().map(|entry| entry.bytes).sum::<usize>() + bytes > SESSION_BYTES)
        {
            self.drop_first(signer);
        }
        while self.bytes + bytes > SERVER_BYTES
            && let Some((signer, _)) = self.oldest()
        {
            self.drop_first(&signer);
        }
    }
}

/// The values of all sessions of this server.
#[derive(Default)]
pub(crate) struct Answers(Mutex<Entries>);

impl Answers {
    pub(crate) fn keep(&self, asked: Asked, kept: Kept) {
        self.keep_at(asked, kept, Instant::now());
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

    fn keep_at(&self, asked: Asked, kept: Kept, now: Instant) {
        let Some(bytes) = commonfabric_core_abi::session_result_bytes(&kept.result) else {
            return;
        };
        // The key and the entry take memory too, also for an event that left
        // nothing.
        let bytes = bytes + size_of::<Entry>();
        if bytes > SESSION_BYTES {
            return;
        }
        let mut entries = self.0.lock().expect("kept answers");
        entries.make_room(&asked.signer, bytes, now);
        entries.bytes += bytes;
        let entry = Entry {
            asked,
            kept,
            bytes,
            at: now,
        };
        (entries.sessions.entry(asked.signer).or_default()).push_back(entry);
    }

    fn find_at(&self, asked: &Asked, now: Instant) -> Option<Kept> {
        let entries = self.0.lock().expect("kept answers");
        let mut session = entries.sessions.get(&asked.signer)?.iter().rev();
        let entry = session.find(|entry| entry.asked == *asked)?;
        (now.duration_since(entry.at) <= AGE).then(|| entry.kept.clone())
    }

    fn sweep_at(&self, now: Instant) {
        let mut entries = self.0.lock().expect("kept answers");
        while let Some((signer, at)) = entries.oldest()
            && now.duration_since(at) > AGE
        {
            entries.drop_first(&signer);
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
        }
    }

    /// A text of `size` bytes.
    fn kept(size: usize) -> Kept {
        let slot = FieldUse {
            relation: RelationId(1),
            field: FieldId(1),
        };
        let text = client::views::Field {
            wrapped: false,
            reason: None,
            value: Some(Value::Text("x".repeat(size).into())),
            labels: vec![],
            references: Default::default(),
        };
        Kept {
            instance: [3; 32],
            result: client::SessionResult {
                event: vec![9; 24],
                plan: PlanHash([4; 32]),
                changes: client::TabChanges {
                    fields: Some(vec![(slot, text)]),
                    ..Default::default()
                },
            },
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
    fn the_server_drops_the_oldest_values_of_all_sessions() {
        let answers = Answers::default();
        let now = Instant::now();
        let full = SERVER_BYTES / SESSION_BYTES;
        for signer in 0..=full {
            let at = now + Duration::from_millis(signer as u64);
            answers.keep_at(asked(signer as u8, 1), kept(SESSION_BYTES - 1024), at);
        }
        assert!(answers.find(&asked(0, 1)).is_none());
        assert!(answers.find(&asked(1, 1)).is_some());
        assert!(answers.0.lock().unwrap().bytes <= SERVER_BYTES);
    }

    #[test]
    fn old_values_are_not_given_and_leave_the_memory() {
        let answers = Answers::default();
        let now = Instant::now();
        answers.keep_at(asked(1, 1), kept(8), now);
        let later = now + AGE + Duration::from_secs(1);
        assert!(answers.find_at(&asked(1, 1), now + AGE).is_some());
        assert!(answers.find_at(&asked(1, 1), later).is_none());
        answers.sweep_at(later);
        let entries = answers.0.lock().unwrap();
        assert!(entries.sessions.is_empty());
        assert_eq!(entries.bytes, 0);
    }
}
