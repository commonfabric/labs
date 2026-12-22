//! The `browser-host` feature: a session of a person's device offers to host
//! browsing, a session that acts for the person and may browse reaches it,
//! and the server relays a channel's messages between them unread (agent
//! browsing, "The link").

use crate::{
    session::Routing,
    wire::{Reader, Writer},
};

pub const FEATURE: &str = "browser-host";
pub const HOST: u8 = 45;
pub const HOSTING: u8 = 46;
pub const REACH: u8 = 47;
pub const REACHED: u8 = 48;
pub const UNREACHED: u8 = 49;
pub const CHANNEL: u8 = 50;
pub const RELAY: u8 = 51;
pub const UNRELAY: u8 = 52;

/// Whether `kind` is one of this feature's.
pub fn is_kind(kind: u8) -> bool {
    (HOST..=UNRELAY).contains(&kind)
}

/// Why no channel was opened.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unreached {
    /// The principal has no host.
    NoHost,
    /// The host named has ended.
    Gone,
    /// The session may not reach its principal's hosts.
    Authority,
}

impl Unreached {
    fn word(self) -> &'static [u8] {
        match self {
            Self::NoHost => b"no-host",
            Self::Gone => b"gone",
            Self::Authority => b"authority",
        }
    }

    fn parse(word: &[u8]) -> Option<Self> {
        match word {
            b"no-host" => Some(Self::NoHost),
            b"gone" => Some(Self::Gone),
            b"authority" => Some(Self::Authority),
            _ => None,
        }
    }
}

/// One message of the feature.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Message {
    /// A client offers to host browsing for its session's principal.
    Host,
    /// The server accepts the offer.
    Hosting { host: [u8; 16] },
    /// A client asks for a channel to a host of its session's principal.
    Reach {
        request: u64,
        host: Option<[u8; 16]>,
    },
    /// The channel is open.
    Reached {
        request: u64,
        channel: u64,
        host: [u8; 16],
    },
    /// No channel was opened.
    Unreached { request: u64, why: Unreached },
    /// A channel to this host was opened.
    Channel { channel: u64 },
    /// One message of a channel, which the server sends on unchanged.
    Relay { channel: u64, bytes: Vec<u8> },
    /// The channel ended.
    Unrelay { channel: u64 },
}

impl Message {
    /// Writes the message, unrouted.
    pub fn encode(&self) -> Option<Vec<u8>> {
        let number = |n: u64| n.to_le_bytes();
        match self {
            Self::Host => Writer::message(HOST).tagged(&[]),
            Self::Hosting { host } => Writer::message(HOSTING).tagged(&[host]),
            Self::Reach { request, host } => {
                let request = number(*request);
                match host {
                    Some(host) => Writer::message(REACH).tagged(&[&request, host]),
                    None => Writer::message(REACH).tagged(&[&request]),
                }
            }
            Self::Reached {
                request,
                channel,
                host,
            } => Writer::message(REACHED).tagged(&[&number(*request), &number(*channel), host]),
            Self::Unreached { request, why } => {
                Writer::message(UNREACHED).tagged(&[&number(*request), why.word()])
            }
            Self::Channel { channel } => Writer::message(CHANNEL).tagged(&[&number(*channel)]),
            Self::Relay { channel, bytes } => {
                Writer::message(RELAY).tagged(&[&number(*channel), bytes])
            }
            Self::Unrelay { channel } => Writer::message(UNRELAY).tagged(&[&number(*channel)]),
        }
    }

    /// Reads a message, which may carry a route.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        Routing::decode(bytes)?;
        let (kind, r) = Reader::message(bytes).ok()?;
        let number = |v: Option<&[u8]>| v?.try_into().ok().map(u64::from_le_bytes);
        let id = |v: Option<&[u8]>| -> Option<[u8; 16]> { v?.try_into().ok() };
        let [one, two, three] = r.optional_fields().ok()?;
        let only = |count: usize| [one, two, three].iter().skip(count).all(Option::is_none);
        match kind {
            HOST if only(0) => Some(Self::Host),
            HOSTING if only(1) => Some(Self::Hosting { host: id(one)? }),
            REACH if only(2) => Some(Self::Reach {
                request: number(one)?,
                host: match two {
                    Some(_) => Some(id(two)?),
                    None => None,
                },
            }),
            REACHED => Some(Self::Reached {
                request: number(one)?,
                channel: number(two)?,
                host: id(three)?,
            }),
            UNREACHED if only(2) => Some(Self::Unreached {
                request: number(one)?,
                why: Unreached::parse(two?)?,
            }),
            CHANNEL if only(1) => Some(Self::Channel {
                channel: number(one)?,
            }),
            RELAY if only(2) => Some(Self::Relay {
                channel: number(one)?,
                bytes: two?.to_vec(),
            }),
            UNRELAY if only(1) => Some(Self::Unrelay {
                channel: number(one)?,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_round_trips_and_a_relay_keeps_its_bytes() {
        for message in [
            Message::Host,
            Message::Hosting { host: [1; 16] },
            Message::Reach {
                request: 7,
                host: None,
            },
            Message::Reach {
                request: 7,
                host: Some([2; 16]),
            },
            Message::Reached {
                request: 7,
                channel: 9,
                host: [2; 16],
            },
            Message::Unreached {
                request: 7,
                why: Unreached::Authority,
            },
            Message::Channel { channel: 9 },
            Message::Relay {
                channel: 9,
                bytes: vec![0, 255, 7],
            },
            Message::Unrelay { channel: 9 },
        ] {
            let bytes = message.encode().unwrap();
            assert_eq!(
                Message::decode(&bytes),
                Some(message.clone()),
                "{message:?}"
            );
            let routed = Routing {
                session: 3,
                ..Routing::default()
            }
            .attach(bytes)
            .unwrap();
            assert_eq!(Routing::decode(&routed).unwrap().session, 3);
            assert_eq!(Message::decode(&routed), Some(message));
        }
    }

    #[test]
    fn refuses_a_short_host_and_an_unknown_reason() {
        let short = Writer::message(HOSTING).tagged(&[&[1; 15]]).unwrap();
        assert_eq!(Message::decode(&short), None);
        let reason = Writer::message(UNREACHED)
            .tagged(&[&7u64.to_le_bytes(), b"later"])
            .unwrap();
        assert_eq!(Message::decode(&reason), None);
    }
}
