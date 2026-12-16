//! One deployment's unsequenced traffic. The core supplies the room set
//! and grants at the position of each checked subscription image.

use super::*;
use commonfabric_core_exec::client::presence::Grant;
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_protocol::{payload::evidence::Binary, wire::Reader};
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

pub(crate) type Reads = BTreeMap<u32, BTreeMap<Room, (PlanHash, Grant)>>;

#[derive(Default)]
struct Decisions {
    grants: BTreeMap<(Session, Room), Grant>,
    plans: BTreeMap<Room, PlanHash>,
}

impl Policy for Decisions {
    fn may_read(&self, id: Session, room: &Room) -> bool {
        self.grants.get(&(id, *room)).is_some_and(|g| g.readable)
    }
    fn may_write(&self, _: Principal, _: &Room) -> bool {
        false
    }
    fn session_write(&self, id: Session, _: Principal, room: &Room) -> bool {
        self.grants.get(&(id, *room)).is_some_and(|g| g.writable)
    }
    fn flows(&self, room: &Room, bytes: &[u8]) -> bool {
        let mut reader = Reader::payload(bytes);
        let Ok(label) = commonfabric_core_kernel::Label::read(&mut reader) else {
            return false;
        };
        reader.finish().is_ok()
            && self
                .grants
                .iter()
                .filter(|((_, r), g)| r == room && g.readable)
                .all(|(_, g)| g.flows(&label))
    }
}

struct State {
    hub: PresenceHub<Decisions>,
    start: Instant,
    subscriptions: BTreeMap<(Session, [u8; 32]), BTreeSet<u32>>,
}

/// The transport polls this relay only after draining sequenced frames.
#[derive(Clone)]
pub struct Relay(Arc<Mutex<State>>);

impl Relay {
    pub(crate) fn new(limits: PresenceLimits) -> Option<Self> {
        Some(Self(Arc::new(Mutex::new(State {
            hub: PresenceHub::new(limits, Decisions::default())?,
            start: Instant::now(),
            subscriptions: BTreeMap::new(),
        }))))
    }

    pub(crate) fn connect(&self, id: Session, principal: Principal) {
        self.0.lock().unwrap().hub.connect(id, principal);
    }

    pub(crate) fn disconnect(&self, id: Session) {
        let mut state = self.0.lock().unwrap();
        state.subscriptions.retain(|(session, _), _| *session != id);
        let hub = &mut state.hub;
        hub.disconnect(id);
        hub.policy.grants.retain(|(session, _), _| *session != id);
        hub.policy
            .plans
            .retain(|room, _| hub.rooms.contains_key(room));
    }

    pub(crate) fn replace(&self, id: Session, space: [u8; 32], reads: Reads) {
        let mut state = self.0.lock().unwrap();
        if !state.hub.clients.contains_key(&id) {
            return;
        }
        let old = state.subscriptions.remove(&(id, space)).unwrap_or_default();
        if !reads.is_empty() {
            state
                .subscriptions
                .insert((id, space), reads.keys().copied().collect());
        }
        let hub = &mut state.hub;
        hub.policy
            .grants
            .retain(|(session, r), _| *session != id || r.space != space);
        for rooms in reads.values() {
            for (&room, (plan, grant)) in rooms {
                if hub
                    .policy
                    .plans
                    .insert(room, *plan)
                    .is_some_and(|old| old != *plan)
                {
                    hub.reset_room(&room);
                }
                hub.policy.grants.insert((id, room), grant.clone());
            }
        }
        for sub in old {
            if !reads.contains_key(&sub) {
                hub.replace_subscription(id, sub, []);
            }
        }
        for (sub, rooms) in reads {
            hub.replace_subscription(id, sub, rooms.into_keys());
        }
        hub.policy
            .plans
            .retain(|room, _| hub.rooms.contains_key(room));
    }

    /// A busy or malformed publication is dropped before durable admission.
    pub fn publish(&self, id: Session, bytes: &[u8]) -> Publication {
        let Some(message) = Present::decode(bytes) else {
            return Publication::Dropped;
        };
        let Ok(mut state) = self.0.try_lock() else {
            return Publication::Dropped;
        };
        let now = state.start.elapsed();
        state.hub.publish(id, message, now)
    }

    /// Advances delivery bookkeeping only for accepted nonblocking sends.
    pub fn flush(&self, id: Session, mut send: impl FnMut(Vec<u8>) -> bool) {
        let Ok(mut state) = self.0.try_lock() else {
            return;
        };
        let now = state.start.elapsed();
        let rooms = state.hub.subscriptions(id).collect::<Vec<_>>();
        for room in rooms {
            state.hub.flush(id, room, now, false, |delta| {
                delta.encode().is_some_and(&mut send)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::Label;
    use commonfabric_core_protocol::{
        presence::{Channel, Owner},
        wire::Writer,
    };
    use commonfabric_core_store::schema::Role;
    use futures_util::{SinkExt, StreamExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::{accept_async, connect_async, tungstenite::Message};

    const ROOM: Room = Room {
        space: [3; 32],
        owner: Owner::Instance([4; 32]),
        field: 1,
        channel: Channel::Field,
    };
    fn relay() -> Relay {
        Relay::new(PresenceLimits {
            max_presence_bytes: 64,
            max_presence_rate_per_sec: 30,
            max_room_entries: 8,
            max_principal_room_entries: 2,
            presence_flush_interval_ms: 1,
        })
        .unwrap()
    }
    fn subscribe(relay: &Relay, id: Session, role: Role, version: u8) {
        let grant = Grant::resolve(role, "viewer", true, Label::default(), &[]);
        relay.replace(
            id,
            ROOM.space,
            [(1, [(ROOM, (PlanHash([version; 32]), grant))].into())].into(),
        );
    }
    fn present() -> Vec<u8> {
        let mut label = Writer::payload();
        Label::default().write(&mut label).unwrap();
        Present {
            room: ROOM,
            sub_id: 1,
            label: label.finish(),
            value: Some(vec![42]),
        }
        .encode()
        .unwrap()
    }

    #[test]
    fn t_server_17_window_policy_and_upgrade_remove_entries() {
        let relay = relay();
        let id = [1; 32];
        relay.connect(id, [5; 32]);
        subscribe(&relay, id, Role::Reader, 1);
        assert_eq!(relay.publish(id, &present()), Publication::NotRelayed);
        subscribe(&relay, id, Role::Writer, 1);
        assert_eq!(relay.publish(id, &present()), Publication::Applied);
        subscribe(&relay, id, Role::Reader, 1);
        assert!(relay.0.lock().unwrap().hub.rooms[&ROOM].entries.is_empty());
        subscribe(&relay, id, Role::Writer, 1);
        assert_eq!(relay.publish(id, &present()), Publication::Applied);
        subscribe(&relay, id, Role::Writer, 2);
        assert!(relay.0.lock().unwrap().hub.rooms[&ROOM].entries.is_empty());
        relay.replace(id, ROOM.space, Reads::new());
        assert_eq!(relay.publish(id, &present()), Publication::Dropped);
        assert!(relay.0.lock().unwrap().hub.rooms.is_empty());
    }

    /// Exercise the relay over two binary sockets with explicit test leases.
    #[tokio::test]
    async fn t_server_17_socket_relay_removes_a_disconnected_writer() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let server = async {
            let relay = relay();
            let writer = [1; 32];
            let reader = [2; 32];
            let mut a = accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            let mut b = accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            relay.connect(writer, [5; 32]);
            relay.connect(reader, [6; 32]);
            subscribe(&relay, writer, Role::Writer, 1);
            subscribe(&relay, reader, Role::Reader, 1);
            let bytes = a.next().await.unwrap().unwrap().into_data();
            assert_eq!(relay.publish(writer, &bytes), Publication::Applied);
            for disconnected in [false, true] {
                if disconnected {
                    assert!(a.next().await.unwrap().unwrap().is_close());
                    relay.disconnect(writer);
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
                let mut packet = None;
                relay.flush(reader, |bytes| {
                    packet = Some(bytes);
                    true
                });
                b.send(Message::Binary(packet.unwrap().into()))
                    .await
                    .unwrap();
            }
            relay.disconnect(reader);
            assert!(relay.0.lock().unwrap().hub.rooms.is_empty());
        };
        let clients = async {
            let (mut writer, _) = connect_async(&url).await.unwrap();
            let (mut reader, _) = connect_async(&url).await.unwrap();
            writer
                .send(Message::Binary(present().into()))
                .await
                .unwrap();
            let bytes = reader.next().await.unwrap().unwrap().into_data();
            let Update::Delta { changed, removed } = Presence::decode(&bytes).unwrap().update
            else {
                panic!("expected initial snapshot")
            };
            assert!(removed.is_empty());
            assert_eq!(changed.len(), 1);
            assert_eq!(changed[0].principal, [5; 32]);
            assert_eq!(changed[0].value, [42]);
            writer.close(None).await.unwrap();
            let bytes = reader.next().await.unwrap().unwrap().into_data();
            assert_eq!(
                Presence::decode(&bytes).unwrap().update,
                Update::Delta {
                    changed: vec![],
                    removed: vec![changed[0].number]
                }
            );
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(server, clients)
        })
        .await
        .unwrap();
    }
}
