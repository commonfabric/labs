//! The relay of the `browser-host` feature (agent browsing, "The link"). It
//! holds, in memory and outside every space, the sessions that may take
//! part, the hosts they offered and the channels between them, and sends a
//! channel's messages from one end to the other without reading them.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use commonfabric_core_protocol::browser::{Message, Unreached};
use tokio::sync::mpsc;

/// A session, by its public identifier.
type Session = [u8; 32];

/// The deployment's bounds on the relay.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// The most bytes held unsent for one session, over all its channels and
    /// the relay's own messages to it. A relay that would pass it ends its
    /// channel, and a reach of a host past it is refused.
    pub max_unsent_bytes: u32,
    /// The most channels one session takes part in at once.
    pub max_channels: u32,
}

/// A message on its way to a session, counted against what it holds unsent.
pub struct Queued {
    bytes: Vec<u8>,
    unsent: Arc<AtomicUsize>,
}

impl Queued {
    /// Returns the message, and stops counting it as unsent.
    pub fn take(self) -> Vec<u8> {
        self.unsent.fetch_sub(self.bytes.len(), Ordering::Relaxed);
        self.bytes
    }
}

/// What one session may do, fixed when it joins.
#[derive(Clone, Copy, Debug)]
pub struct Rights {
    /// Its chain holds no `acts-for` link.
    pub may_host: bool,
    /// Every link of its chain conveys browsing (IDENT-6).
    pub may_reach: bool,
}

struct Member {
    person: [u8; 32],
    rights: Rights,
    host: Option<[u8; 16]>,
    channels: usize,
    /// The bytes queued for it that it has not taken.
    unsent: Arc<AtomicUsize>,
    send: mpsc::UnboundedSender<Queued>,
}

struct Channel {
    host: Session,
    opener: Session,
}

#[derive(Default)]
struct State {
    members: BTreeMap<Session, Member>,
    /// Each host, with its session and the order it was offered in.
    hosts: BTreeMap<[u8; 16], (Session, u64)>,
    channels: BTreeMap<u64, Channel>,
    /// The order of the next host offered.
    next: u64,
}

/// The relay of one deployment.
#[derive(Clone)]
pub struct Hub {
    state: Arc<Mutex<State>>,
    limits: Limits,
}

/// A session's place in the relay. Dropping it ends its host and its
/// channels.
pub struct Joined {
    hub: Hub,
    session: Session,
    receive: mpsc::UnboundedReceiver<Queued>,
}

impl Joined {
    /// Returns the next message the relay sends this session.
    pub async fn next(&mut self) -> Option<Queued> {
        self.receive.recv().await
    }

    /// Handles a message this session sent, and returns the reply the
    /// session is sent at once, unrouted. The caller has checked that the
    /// session's authority still holds (IDENT-20).
    pub fn receive(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        self.hub.receive(self.session, bytes)
    }
}

impl Drop for Joined {
    fn drop(&mut self) {
        self.hub.leave(self.session);
    }
}

impl Hub {
    /// Constructs a relay with `limits`.
    pub fn new(limits: Limits) -> Self {
        Self {
            state: Arc::default(),
            limits,
        }
    }

    /// Adds a session of `person` that has `rights`.
    pub fn join(&self, session: Session, person: [u8; 32], rights: Rights) -> Joined {
        let (send, receive) = mpsc::unbounded_channel();
        self.state.lock().expect("relay").members.insert(
            session,
            Member {
                person,
                rights,
                host: None,
                channels: 0,
                unsent: Arc::default(),
                send,
            },
        );
        Joined {
            hub: self.clone(),
            session,
            receive,
        }
    }

    fn receive(&self, from: Session, bytes: &[u8]) -> Option<Vec<u8>> {
        let message = Message::decode(bytes)?;
        let mut state = self.state.lock().expect("relay");
        let reply = match message {
            Message::Host => state.host(from)?,
            Message::Reach { request, host } => state.reach(from, request, host, self.limits),
            Message::Relay { channel, bytes } => {
                return state.relay(from, channel, bytes, self.limits);
            }
            Message::Unrelay { channel } => {
                // A session ends only a channel it is an end of.
                if state
                    .channels
                    .get(&channel)
                    .is_some_and(|c| c.host == from || c.opener == from)
                {
                    state.end(channel, Some(from));
                }
                return None;
            }
            _ => return None,
        };
        reply.encode()
    }

    fn leave(&self, session: Session) {
        let mut state = self.state.lock().expect("relay");
        let Some(member) = state.members.remove(&session) else {
            return;
        };
        if let Some(host) = member.host {
            state.hosts.remove(&host);
        }
        let ended: Vec<u64> = state
            .channels
            .iter()
            .filter(|(_, c)| c.host == session || c.opener == session)
            .map(|(id, _)| *id)
            .collect();
        for channel in ended {
            state.end(channel, Some(session));
        }
    }
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

impl State {
    fn host(&mut self, from: Session) -> Option<Message> {
        let order = self.next;
        let member = self.members.get_mut(&from)?;
        if !member.rights.may_host || member.host.is_some() {
            return None;
        }
        let host = random()?;
        member.host = Some(host);
        self.next += 1;
        self.hosts.insert(host, (from, order));
        Some(Message::Hosting { host })
    }

    fn reach(
        &mut self,
        from: Session,
        request: u64,
        named: Option<[u8; 16]>,
        limits: Limits,
    ) -> Message {
        let refuse = |why| Message::Unreached { request, why };
        let Some(member) = self.members.get(&from) else {
            return refuse(Unreached::Authority);
        };
        if !member.rights.may_reach || member.channels >= limits.max_channels as usize {
            return refuse(Unreached::Authority);
        }
        let person = member.person;
        let found = match named {
            Some(host) => self.hosts.get(&host).map(|(session, _)| (host, *session)),
            None => self
                .hosts
                .iter()
                .filter(|(_, (session, _))| self.members[session].person == person)
                .max_by_key(|(_, (_, order))| *order)
                .map(|(host, (session, _))| (*host, *session)),
        };
        let Some((host, host_session)) = found else {
            return refuse(if named.is_some() {
                Unreached::Gone
            } else {
                Unreached::NoHost
            });
        };
        let host_member = &self.members[&host_session];
        if host_member.person != person {
            // A host of another person is, to this session, one that does
            // not exist.
            return refuse(Unreached::Gone);
        }
        // Each end keeps room for the `Unrelay` that ends the channel, and the
        // host for the `Channel` that opens it.
        let opens = Message::Channel { channel: 0 }
            .encode()
            .map_or(0, |b| b.len());
        if host_session == from
            || host_member.channels >= limits.max_channels as usize
            || self.room(host_session, limits) < opens + unrelay_bytes()
            || self.room(from, limits) < unrelay_bytes()
        {
            return refuse(Unreached::Authority);
        }
        // A channel's number is drawn at random, so that no session learns
        // another's channels by counting.
        let channel = loop {
            let Some(drawn) = random().map(u64::from_le_bytes) else {
                return refuse(Unreached::Gone);
            };
            if !self.channels.contains_key(&drawn) {
                break drawn;
            }
        };
        self.channels.insert(
            channel,
            Channel {
                host: host_session,
                opener: from,
            },
        );
        for session in [from, host_session] {
            if let Some(member) = self.members.get_mut(&session) {
                member.channels += 1;
            }
        }
        self.send(host_session, Message::Channel { channel });
        Message::Reached {
            request,
            channel,
            host,
        }
    }

    fn relay(
        &mut self,
        from: Session,
        channel: u64,
        bytes: Vec<u8>,
        limits: Limits,
    ) -> Option<Vec<u8>> {
        let Some(c) = self.channels.get(&channel) else {
            return Message::Unrelay { channel }.encode();
        };
        let to = if c.host == from {
            c.opener
        } else if c.opener == from {
            c.host
        } else {
            // A session names only the channels it is an end of.
            return Message::Unrelay { channel }.encode();
        };
        if !self.send_within(to, Message::Relay { channel, bytes }, limits) {
            self.end(channel, None);
            return Message::Unrelay { channel }.encode();
        }
        None
    }

    /// Ends `channel`, telling each end but `quiet` that it ended.
    fn end(&mut self, channel: u64, quiet: Option<Session>) {
        let Some(c) = self.channels.remove(&channel) else {
            return;
        };
        for session in [c.host, c.opener] {
            if let Some(member) = self.members.get_mut(&session) {
                member.channels -= 1;
            }
            if Some(session) != quiet {
                self.send(session, Message::Unrelay { channel });
            }
        }
    }

    /// The bytes `session` may still be sent: its bound, less what it holds
    /// unsent and the `Unrelay` each of its channels may yet need.
    fn room(&self, session: Session, limits: Limits) -> usize {
        self.members.get(&session).map_or(0, |member| {
            let held = member.unsent.load(Ordering::Relaxed) + member.channels * unrelay_bytes();
            (limits.max_unsent_bytes as usize).saturating_sub(held)
        })
    }

    /// Sends `message` to `to` where it fits the room `to` has left.
    fn send_within(&self, to: Session, message: Message, limits: Limits) -> bool {
        let Some(bytes) = message.encode() else {
            return false;
        };
        bytes.len() <= self.room(to, limits) && self.queue(to, bytes)
    }

    fn send(&self, to: Session, message: Message) -> bool {
        message.encode().is_some_and(|bytes| self.queue(to, bytes))
    }

    fn queue(&self, to: Session, bytes: Vec<u8>) -> bool {
        let Some(member) = self.members.get(&to) else {
            return false;
        };
        member.unsent.fetch_add(bytes.len(), Ordering::Relaxed);
        let unsent = member.unsent.clone();
        member.send.send(Queued { bytes, unsent }).is_ok()
    }
}

/// The bytes of the `Unrelay` that ends a channel, which each end of it
/// keeps room for.
fn unrelay_bytes() -> usize {
    Message::Unrelay { channel: 0 }
        .encode()
        .map_or(0, |b| b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        max_unsent_bytes: 200,
        max_channels: 2,
    };
    const HOST_RIGHTS: Rights = Rights {
        may_host: true,
        may_reach: false,
    };
    const AGENT_RIGHTS: Rights = Rights {
        may_host: false,
        may_reach: true,
    };

    fn reply(joined: &Joined, message: Message) -> Option<Message> {
        joined
            .receive(&message.encode().unwrap())
            .map(|bytes| Message::decode(&bytes).unwrap())
    }

    fn pushed(joined: &mut Joined) -> Option<Message> {
        joined
            .receive
            .try_recv()
            .ok()
            .map(|q| Message::decode(&q.take()).unwrap())
    }

    #[test]
    fn relays_a_channel_between_a_host_and_a_session_of_its_person() {
        let hub = Hub::new(LIMITS);
        let mut weaver = hub.join([1; 32], [9; 32], HOST_RIGHTS);
        let mut agent = hub.join([2; 32], [9; 32], AGENT_RIGHTS);
        let Some(Message::Hosting { host }) = reply(&weaver, Message::Host) else {
            panic!("no host");
        };
        let Some(Message::Reached {
            channel,
            host: reached,
            ..
        }) = reply(
            &agent,
            Message::Reach {
                request: 5,
                host: None,
            },
        )
        else {
            panic!("no channel");
        };
        assert_eq!(reached, host);
        assert_eq!(pushed(&mut weaver), Some(Message::Channel { channel }));
        assert_eq!(
            reply(
                &agent,
                Message::Relay {
                    channel,
                    bytes: vec![1, 2]
                }
            ),
            None
        );
        assert_eq!(
            pushed(&mut weaver),
            Some(Message::Relay {
                channel,
                bytes: vec![1, 2]
            })
        );
        reply(
            &weaver,
            Message::Relay {
                channel,
                bytes: vec![3],
            },
        );
        assert_eq!(
            pushed(&mut agent),
            Some(Message::Relay {
                channel,
                bytes: vec![3]
            })
        );
        drop(weaver);
        assert_eq!(pushed(&mut agent), Some(Message::Unrelay { channel }));
        assert_eq!(
            reply(
                &agent,
                Message::Relay {
                    channel,
                    bytes: vec![4]
                }
            ),
            Some(Message::Unrelay { channel })
        );
    }

    #[test]
    fn what_a_session_is_sent_fits_its_bound_with_the_message_that_ends_each_channel() {
        let hub = Hub::new(LIMITS);
        let mut weaver = hub.join([1; 32], [9; 32], HOST_RIGHTS);
        let agent = hub.join([2; 32], [9; 32], AGENT_RIGHTS);
        reply(&weaver, Message::Host);
        let Some(Message::Reached { channel, .. }) = reply(
            &agent,
            Message::Reach {
                request: 1,
                host: None,
            },
        ) else {
            panic!("no channel");
        };
        // The host reads nothing while the agent relays until it is refused.
        let relayed = |bytes: Vec<u8>| reply(&agent, Message::Relay { channel, bytes });
        while relayed(vec![7; 10]).is_none() {}
        assert_eq!(relayed(vec![7]), Some(Message::Unrelay { channel }));
        let mut held = 0;
        let mut ended = false;
        while let Some(message) = pushed(&mut weaver) {
            held += message.encode().unwrap().len();
            ended |= message == Message::Unrelay { channel };
        }
        assert!(ended, "the host is told the channel ended");
        assert!(held <= LIMITS.max_unsent_bytes as usize, "{held}");
    }

    #[test]
    fn refuses_an_agent_host_a_session_without_browsing_and_another_persons_host() {
        let hub = Hub::new(LIMITS);
        let agent = hub.join([2; 32], [9; 32], AGENT_RIGHTS);
        assert_eq!(reply(&agent, Message::Host), None);
        let unauthorized = hub.join([3; 32], [9; 32], HOST_RIGHTS);
        assert_eq!(
            reply(
                &unauthorized,
                Message::Reach {
                    request: 1,
                    host: None
                }
            ),
            Some(Message::Unreached {
                request: 1,
                why: Unreached::Authority
            })
        );
        assert_eq!(
            reply(
                &agent,
                Message::Reach {
                    request: 2,
                    host: None
                }
            ),
            Some(Message::Unreached {
                request: 2,
                why: Unreached::NoHost
            })
        );
        let stranger = hub.join([4; 32], [8; 32], HOST_RIGHTS);
        let Some(Message::Hosting { host }) = reply(&stranger, Message::Host) else {
            panic!("no host");
        };
        assert_eq!(
            reply(
                &agent,
                Message::Reach {
                    request: 3,
                    host: Some(host)
                }
            ),
            Some(Message::Unreached {
                request: 3,
                why: Unreached::Gone
            })
        );
        assert_eq!(
            reply(
                &agent,
                Message::Reach {
                    request: 4,
                    host: None
                }
            ),
            Some(Message::Unreached {
                request: 4,
                why: Unreached::NoHost
            })
        );
    }

    #[test]
    fn ends_a_channel_whose_end_falls_behind_and_bounds_the_channels_of_a_session() {
        let hub = Hub::new(LIMITS);
        let mut weaver = hub.join([1; 32], [9; 32], HOST_RIGHTS);
        let agent = hub.join([2; 32], [9; 32], AGENT_RIGHTS);
        reply(&weaver, Message::Host);
        let reach = |request| Message::Reach {
            request,
            host: None,
        };
        let Some(Message::Reached { channel, .. }) = reply(&agent, reach(1)) else {
            panic!("no channel");
        };
        assert!(matches!(
            reply(&agent, reach(2)),
            Some(Message::Reached { .. })
        ));
        assert_eq!(
            reply(&agent, reach(3)),
            Some(Message::Unreached {
                request: 3,
                why: Unreached::Authority
            })
        );
        // Each frame counts whole against what the host holds unsent: two
        // channel notices of 27 bytes, and relays of 92.
        let relay = Message::Relay {
            channel,
            bytes: vec![0; 60],
        };
        assert_eq!(reply(&agent, relay.clone()), None);
        assert_eq!(reply(&agent, relay), Some(Message::Unrelay { channel }));
        assert_eq!(pushed(&mut weaver), Some(Message::Channel { channel }));
        pushed(&mut weaver);
        assert!(matches!(pushed(&mut weaver), Some(Message::Relay { .. })));
        assert_eq!(pushed(&mut weaver), Some(Message::Unrelay { channel }));
        assert!(matches!(
            reply(&agent, reach(4)),
            Some(Message::Reached { .. })
        ));
        drop(agent);
    }

    #[test]
    fn a_host_that_falls_behind_is_reached_no_more_until_it_catches_up() {
        let hub = Hub::new(LIMITS);
        let mut weaver = hub.join([1; 32], [9; 32], HOST_RIGHTS);
        let agent = hub.join([2; 32], [9; 32], AGENT_RIGHTS);
        reply(&weaver, Message::Host);
        let reach = |request| Message::Reach {
            request,
            host: None,
        };
        let mut reached = 0;
        for request in 0..20 {
            match reply(&agent, reach(request)) {
                Some(Message::Reached { channel, .. }) => {
                    reached += 1;
                    reply(&agent, Message::Unrelay { channel });
                }
                Some(Message::Unreached { why, .. }) => {
                    assert_eq!(why, Unreached::Authority);
                    break;
                }
                other => panic!("{other:?}"),
            }
        }
        assert!((1..20).contains(&reached), "{reached}");
        while pushed(&mut weaver).is_some() {}
        assert!(matches!(
            reply(&agent, reach(99)),
            Some(Message::Reached { .. })
        ));
    }

    #[test]
    fn only_an_end_of_a_channel_ends_it() {
        let hub = Hub::new(LIMITS);
        let mut weaver = hub.join([1; 32], [9; 32], HOST_RIGHTS);
        let agent = hub.join([2; 32], [9; 32], AGENT_RIGHTS);
        let stranger = hub.join([3; 32], [8; 32], AGENT_RIGHTS);
        reply(&weaver, Message::Host);
        let Some(Message::Reached { channel, .. }) = reply(
            &agent,
            Message::Reach {
                request: 1,
                host: None,
            },
        ) else {
            panic!("no channel");
        };
        pushed(&mut weaver);
        assert_eq!(reply(&stranger, Message::Unrelay { channel }), None);
        assert_eq!(pushed(&mut weaver), None, "the channel goes on");
        assert_eq!(
            reply(
                &agent,
                Message::Relay {
                    channel,
                    bytes: vec![1]
                }
            ),
            None
        );
        assert!(matches!(pushed(&mut weaver), Some(Message::Relay { .. })));
    }
}
