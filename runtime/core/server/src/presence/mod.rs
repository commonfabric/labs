//! A deployment-owned, in-memory relay. The session host supplies the union
//! of plan reads through subscription updates and polls only writable sockets
//! after draining frames. All times are monotonic since the same origin.

pub mod dispatch;

use commonfabric_core_protocol::presence::{
    Entry, Presence, PresenceLimits, Present, Room, Update,
};
use commonfabric_core_protocol::wire::MAX_POLICY_BYTES;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

/// A deployment-wide lease identity, private to the host.
pub type Session = [u8; 32];
pub type Principal = [u8; 32];

/// The core supplies decisions at the current policy and grant positions.
pub trait Policy {
    fn may_read(&self, session: Session, room: &Room) -> bool;
    fn may_write(&self, principal: Principal, room: &Room) -> bool;
    fn session_write(&self, _id: Session, principal: Principal, room: &Room) -> bool {
        self.may_write(principal, room)
    }
    fn flows(&self, room: &Room, label: &[u8]) -> bool;
    /// A room-wide label decision can be shared, but a writer's evidence
    /// belongs to its session.
    fn publisher_flows(&self, _id: Session, _room: &Room, _label: &[u8]) -> bool {
        true
    }
}

/// A publication has no effect on the session's event or delivery sequence.
#[derive(Debug, PartialEq, Eq)]
pub enum Publication {
    Applied,
    Dropped,
    NotRelayed,
}

struct Current {
    entry: Entry,
    label: Vec<u8>,
    revision: u64,
}

#[derive(Default)]
struct LiveRoom {
    members: BTreeSet<Session>,
    entries: BTreeMap<Session, Current>,
    last_number: u64,
    revision: u64,
}

#[derive(Default)]
struct Rate {
    start: Option<Duration>,
    count: u32,
}

impl Rate {
    fn admit(&mut self, now: Duration, limit: u32) -> bool {
        if self
            .start
            .is_none_or(|start| now.saturating_sub(start) >= Duration::from_secs(1))
        {
            self.start = Some(now);
            self.count = 0;
        }
        if self.count >= limit {
            return false;
        }
        self.count += 1;
        true
    }
}

#[derive(Default)]
struct Receiver {
    subscriptions: BTreeSet<u32>,
    readable: bool,
    writable: bool,
    rate: Rate,
    refusal: bool,
    not_relayed: bool,
    sent_notice: bool,
    last_send: Option<Duration>,
    // The dirty set is implicit. Compare current revisions with the numbers
    // delivered on the last successful send. Only those can need removals,
    // even if publishers join and leave indefinitely between two sends.
    delivered: BTreeMap<u64, u64>,
    initial: bool,
}

struct Client {
    principal: Principal,
    rooms: BTreeMap<Room, Receiver>,
}

/// Single-owner state. The caller maps connection loss, keepalive failure and
/// lease expiry to disconnect, and a window change to replace_subscription.
pub struct PresenceHub<P> {
    limits: PresenceLimits,
    policy: P,
    clients: BTreeMap<Session, Client>,
    rooms: BTreeMap<Room, LiveRoom>,
}

impl<P: Policy> PresenceHub<P> {
    /// Uses the same bounds that the deployment advertises to clients.
    pub fn new(limits: PresenceLimits, policy: P) -> Option<Self> {
        limits.valid().then(|| Self {
            limits,
            policy,
            clients: BTreeMap::new(),
            rooms: BTreeMap::new(),
        })
    }

    /// Records the authenticated acting principal once per lease.
    pub fn connect(&mut self, id: Session, principal: Principal) {
        self.disconnect(id);
        self.clients.insert(
            id,
            Client {
                principal,
                rooms: BTreeMap::new(),
            },
        );
    }

    /// Replaces one view's complete read set after its first or frame.
    /// An empty set unsubscribes it. Overlapping views share a receiver.
    pub fn replace_subscription(
        &mut self,
        id: Session,
        sub_id: u32,
        rooms: impl IntoIterator<Item = Room>,
    ) {
        let Some(client) = self.clients.get_mut(&id) else {
            return;
        };
        let reads: BTreeSet<_> = rooms.into_iter().collect();
        client.rooms.retain(|room, rx| {
            if !reads.contains(room)
                && rx.subscriptions.remove(&sub_id)
                && rx.subscriptions.is_empty()
            {
                leave(&mut self.rooms, room, id);
                return false;
            }
            true
        });
        for room in reads {
            let rx = client.rooms.entry(room).or_default();
            rx.subscriptions.insert(sub_id);
            reconcile(
                &self.policy,
                &mut self.rooms,
                room,
                id,
                client.principal,
                rx,
            );
        }
    }

    /// Rechecks reads, writes and the labels of live entries when grants or
    /// policy advance. The host refreshes changed view read sets separately.
    pub fn refresh_policy(&mut self, space: [u8; 32]) {
        for (&id, client) in &mut self.clients {
            for (&room, rx) in &mut client.rooms {
                if room.space == space {
                    reconcile(
                        &self.policy,
                        &mut self.rooms,
                        room,
                        id,
                        client.principal,
                        rx,
                    );
                }
            }
        }
    }

    /// Drops a lease and all its publications without waiting for a timer.
    pub fn disconnect(&mut self, id: Session) {
        if let Some(client) = self.clients.remove(&id) {
            for room in client.rooms.keys() {
                leave(&mut self.rooms, room, id);
            }
        }
    }

    /// Empties a room on a type change. Existing receivers retain the numbers
    /// they must remove. Replacements receive fresh numbers.
    pub fn reset_room(&mut self, room: &Room) {
        if let Some(live) = self.rooms.get_mut(room) {
            live.entries.clear();
            for id in &live.members {
                let rx = self
                    .clients
                    .get_mut(id)
                    .unwrap()
                    .rooms
                    .get_mut(room)
                    .unwrap();
                rx.rate = Rate::default();
                rx.not_relayed = false;
            }
        }
    }

    /// Accepts only a publication backed by the named subscription.
    pub fn publish(&mut self, id: Session, m: Present, now: Duration) -> Publication {
        use Publication::*;
        let Some(client) = self.clients.get_mut(&id) else {
            return Dropped;
        };
        let Some(rx) = client.rooms.get_mut(&m.room) else {
            return Dropped;
        };
        if !rx.readable
            || !rx.subscriptions.contains(&m.sub_id)
            || m.value
                .as_ref()
                .is_some_and(|v| v.len() > self.limits.max_presence_bytes as usize)
            || m.label.len() > MAX_POLICY_BYTES
            || !rx.rate.admit(now, self.limits.max_presence_rate_per_sec)
        {
            return Dropped;
        }
        let live = self.rooms.get_mut(&m.room).unwrap();
        let prior = live.entries.get(&id);
        // A live label is evidence of a successful flow check at the current
        // policy position. Forget the decision with the last such entry.
        if !rx.writable
            || !(prior.is_some_and(|e| e.label == m.label)
                || (self.policy.publisher_flows(id, &m.room, &m.label)
                    && (live.entries.values().any(|e| e.label == m.label)
                        || self.policy.flows(&m.room, &m.label))))
        {
            rx.not_relayed = true;
            return NotRelayed;
        }
        let Some(value) = m.value else {
            live.entries.remove(&id);
            rx.not_relayed = false;
            return Applied;
        };
        let principal = client.principal;
        let number = if let Some(previous) = prior {
            previous.entry.number
        } else {
            if live.entries.len() >= self.limits.max_room_entries as usize
                || live
                    .entries
                    .values()
                    .filter(|e| e.entry.principal == principal)
                    .count()
                    >= self.limits.max_principal_room_entries as usize
            {
                rx.not_relayed = true;
                return NotRelayed;
            }
            let Some(n) = live.last_number.checked_add(1) else {
                return Dropped;
            };
            live.last_number = n;
            n
        };
        let Some(revision) = live.revision.checked_add(1) else {
            return Dropped;
        };
        live.revision = revision;
        live.entries.insert(
            id,
            Current {
                entry: Entry {
                    number,
                    principal,
                    value,
                },
                label: m.label,
                revision,
            },
        );
        rx.not_relayed = false;
        Applied
    }

    /// Returns rooms to poll for this receiver, including pending refusals.
    pub fn subscriptions(&self, id: Session) -> impl Iterator<Item = Room> + '_ {
        self.clients
            .get(&id)
            .into_iter()
            .flat_map(|c| c.rooms.keys().copied())
    }

    /// Calls a nonblocking sender at most once. A false return preserves all
    /// pending changes for the next writable opportunity.
    pub fn flush(
        &mut self,
        id: Session,
        room: Room,
        now: Duration,
        frames_pending: bool,
        send: impl FnOnce(Presence) -> bool,
    ) -> bool {
        if frames_pending {
            return false;
        }
        let Some(rx) = self
            .clients
            .get_mut(&id)
            .and_then(|c| c.rooms.get_mut(&room))
        else {
            return false;
        };
        let interval = Duration::from_millis(self.limits.presence_flush_interval_ms.into());
        if rx
            .last_send
            .is_some_and(|last| now.saturating_sub(last) < interval)
        {
            return false;
        }
        // Deliver a queued revocation even if the grant was restored while
        // blocked. The client must discard its old snapshot before reentry.
        let update = if rx.refusal {
            Update::Refused
        } else if !rx.readable {
            return false;
        } else if rx.not_relayed && !rx.sent_notice {
            Update::NotRelayed
        } else {
            let live = &self.rooms[&room];
            let mut delivered = BTreeMap::new();
            let mut changed = vec![];
            for (publisher, current) in &live.entries {
                if *publisher == id {
                    continue;
                }
                let n = current.entry.number;
                delivered.insert(n, current.revision);
                if rx.delivered.get(&n) != Some(&current.revision) {
                    changed.push(current.entry.clone());
                }
            }
            let removed: Vec<_> = rx
                .delivered
                .keys()
                .filter(|n| !delivered.contains_key(n))
                .copied()
                .collect();
            if rx.initial || !changed.is_empty() || !removed.is_empty() {
                if !send(Presence {
                    room,
                    update: Update::Delta { changed, removed },
                }) {
                    return false;
                }
                rx.initial = false;
                rx.delivered = delivered;
                rx.sent_notice = false;
                rx.last_send = Some(now);
                return true;
            }
            if !rx.not_relayed {
                return false;
            }
            Update::NotRelayed
        };
        if !send(Presence { room, update }) {
            return false;
        }
        if rx.refusal {
            rx.refusal = false;
        } else {
            rx.not_relayed = false;
        }
        rx.sent_notice = true;
        rx.last_send = Some(now);
        true
    }

    /// Live room count for host accounting.
    pub fn room_count(&self) -> usize {
        self.rooms.len()
    }

    /// Number of entry numbers retained for removal and change detection.
    pub fn tracked_entries(&self, id: Session) -> usize {
        self.clients
            .get(&id)
            .map_or(0, |c| c.rooms.values().map(|rx| rx.delivered.len()).sum())
    }
}

fn leave(rooms: &mut BTreeMap<Room, LiveRoom>, room: &Room, id: Session) {
    if let Some(live) = rooms.get_mut(room) {
        live.entries.remove(&id);
        live.members.remove(&id);
        if live.members.is_empty() {
            rooms.remove(room);
        }
    }
}

fn reconcile(
    policy: &impl Policy,
    rooms: &mut BTreeMap<Room, LiveRoom>,
    room: Room,
    id: Session,
    principal: Principal,
    rx: &mut Receiver,
) {
    if !policy.may_read(id, &room) {
        leave(rooms, &room, id);
        rx.readable = false;
        rx.delivered.clear();
        rx.refusal = true;
        rx.not_relayed = false;
        return;
    }
    let live = rooms.entry(room).or_default();
    if live.members.insert(id) {
        rx.initial = true;
        rx.not_relayed = false;
    }
    rx.readable = true;
    rx.writable = policy.session_write(id, principal, &room);
    if live.entries.get(&id).is_some_and(|e| {
        !rx.writable
            || !policy.publisher_flows(id, &room, &e.label)
            || !policy.flows(&room, &e.label)
    }) {
        live.entries.remove(&id);
        rx.not_relayed = true;
    }
}
