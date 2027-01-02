//! Deployment control messages. Each body consists entirely of tagged fields.
//! Tags are local to the kind. Control traffic has no delivery sequence.

use crate::{
    Error, Result,
    presence::PresenceLimits,
    wire::{Reader, Writer, text},
};
use std::collections::BTreeMap;

mod routing;
pub use routing::Routing;

/// The server accepts the first view address in field 15 of an engine open.
pub const FIRST_VIEW: &str = "first-view";

/// The page draws the changes of a first message before its core has rendered.
pub const FIRST_DRAWING: &str = "first-drawing";

/// The server accepts, in field 17 of an engine open, the hashes of plans that
/// the client kept. It leaves the bytes of those plans out of each `first`.
pub const HELD_PLANS: &str = "held-plans";

/// Requests one more challenge on an authenticated connection.
pub const FURTHER: u8 = 30;

/// Connection-level request, outside the exhaustive session control enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Further;

impl Further {
    pub fn encode(self) -> Vec<u8> {
        Writer::message(FURTHER)
            .finish_message()
            .expect("empty control")
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        (kind(bytes)? == FURTHER && Routing::decode(bytes).is_some()).then_some(Self)
    }
}

/// Ends only the routed session on a shared connection.
pub const RELEASE: u8 = 44;
pub const RELEASE_SESSION: &str = "release-session";

/// The page opens the instances that it shows with subscriptions of their own,
/// so the server sends their addresses and draws none of them (CLIENT-41).
pub const PARTS: &str = "parts";

/// A browser can read placed updates and single-label fields in view edits.
pub const COMPACT_VIEWS: &str = "compact-views";

/// The feature name for the lists of a tab: an answer to an event states what
/// the run changed in them (CLIENT-143).
pub const TAB_LIST_CHANGES: &str = "tab-list-changes";

/// The feature name for a press before the page has the answer to an earlier one:
/// the event names that one, and the server fills in what it left (CLIENT-53).
pub const UNANSWERED_EVENTS: &str = "unanswered-events";

/// Encodes a release with just its session route.
pub fn release(session: u32) -> Option<Vec<u8>> {
    Routing {
        session,
        ..Default::default()
    }
    .attach(Writer::message(RELEASE).finish_message().ok()?)
}

/// Checks the envelope length even for a kind the receiver will skip.
pub fn kind(bytes: &[u8]) -> Option<u8> {
    Reader::message(bytes).ok().map(|(kind, _)| kind)
}

/// Space workers mint local session identifiers. A deployment exposes a
/// single public identifier on all baselines, separate from the bearer token.
pub fn bind_first_session(identifiers: &mut [u8], id: &[u8; 32]) -> Option<()> {
    let mut metadata = Reader::payload(identifiers);
    if metadata.u32().ok()? != 32 {
        return None;
    }
    identifiers.get_mut(4..36)?.copy_from_slice(id);
    Some(())
}

/// Size of an ML-DSA-65 public key in FIPS 204 `pkEncode` form.
pub const PUBLIC_KEY_BYTES: usize = crate::cose::KEY_BYTES;

/// Size of an ML-DSA-65 signature in FIPS 204 `sigEncode` form.
pub const SIGNATURE_BYTES: usize = crate::cose::SIGNATURE_BYTES;

/// Most keys one `open` presents beside its signing key: one for each of
/// the four links a chain may hold and one for a read grant.
pub const MAX_OPEN_KEYS: usize = 5;

/// Size of a key's thumbprint (RFC 9679), which names a key the connection
/// has presented.
pub const THUMBPRINT_BYTES: usize = 32;
pub type Nonce = [u8; 16];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreSupport {
    pub formats: Vec<u32>,
    pub profiles: Vec<[u8; 32]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientKind {
    Row,
    Engine(CoreSupport),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientInfo {
    pub name: String,
    pub build: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    pub kind: ClientKind,
    pub understands: Vec<String>,
    pub requires: Vec<String>,
    pub client_nonce: Nonce,
    /// The signer's public key, [`PUBLIC_KEY_BYTES`] long, from which the
    /// server derives the signer's identifier. Where the connection has
    /// presented that key before, this is the key's thumbprint,
    /// [`THUMBPRINT_BYTES`] long.
    pub signing_key: Vec<u8>,
    /// A `COSE_Sign1` that [`crate::cose::sign1`] wrote, whose signature
    /// that key made.
    pub signature: Vec<u8>,
    /// Delegations without their issuers' keys. Each names its issuer by
    /// identifier, and the connection presents that issuer's key once.
    pub chain: Vec<Vec<u8>>,
    /// The public keys of issuers that the chain and the read grant name
    /// and that this connection has not presented before, each
    /// [`PUBLIC_KEY_BYTES`] long and in strictly increasing order.
    pub keys: Vec<Vec<u8>>,
    pub scope: Option<Vec<u8>>,
    pub client: Option<ClientInfo>,
}

impl Open {
    /// Adds a public key to `keys`, which stay distinct and in order.
    pub fn present(&mut self, key: &[u8]) {
        if let Err(at) = self.keys.binary_search_by(|held| held.as_slice().cmp(key)) {
            self.keys.insert(at, key.to_vec());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    /// Maximum message size including the envelope.
    pub message: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_event_bytes: Option<u32>,
    /// Text counts one unit per UTF-16 code unit, before wire encoding.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_value_bytes: Option<u32>,
    pub window: u32,
    pub events_per_second: u32,
}

fn unknown<S: serde::Serializer>(_: &u8, s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str("unknown")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refused {
    Features,
    UpdateRequired,
    Authentication,
    Unavailable,
    /// The number of a reason that this build does not know. It is only read.
    #[serde(untagged, serialize_with = "unknown")]
    Unknown(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Closing {
    Restart,
    Expired,
    Authority,
    Features,
    Protocol,
    /// The number of a reason that this build does not know. It is only read.
    #[serde(untagged, serialize_with = "unknown")]
    Unknown(u8),
}

impl Refused {
    fn number(self) -> Result<u8> {
        Ok(match self {
            Self::Features => 0,
            Self::UpdateRequired => 1,
            Self::Authentication => 2,
            Self::Unavailable => 3,
            Self::Unknown(_) => return Err(Error::Encoding),
        })
    }
}

impl Closing {
    fn number(self) -> Result<u8> {
        Ok(match self {
            Self::Restart => 0,
            Self::Expired => 1,
            Self::Authority => 2,
            Self::Features => 3,
            Self::Protocol => 4,
            Self::Unknown(_) => return Err(Error::Encoding),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    Challenge {
        nonce: Nonce,
        identity: String,
        time: u64,
        offers: Vec<String>,
        requires: Vec<String>,
    },
    Open(Open),
    Welcome {
        offers: Vec<String>,
        principal: String,
        expires: u64,
        renewal_nonce: Nonce,
        retry_window_ms: u64,
        limits: Limits,
        token: [u8; 32],
        /// The deployment's public key, [`PUBLIC_KEY_BYTES`] long. A
        /// connection's first `welcome` carries it and a later one does not.
        server_key: Option<Vec<u8>>,
        /// A `COSE_Sign1` that [`crate::cose::sign1`] wrote, whose signature
        /// that key made. Its payload is detached: it is the statement of
        /// the `welcome`.
        server_signature: Vec<u8>,
    },
    Refused {
        reason: Refused,
        features: Vec<String>,
        retry_after_ms: Option<u32>,
    },
    Renew {
        signature: Vec<u8>,
    },
    Renewed {
        expires: u64,
        renewal_nonce: Nonce,
    },
    Closing {
        reason: Closing,
        retry_after_ms: Option<u32>,
    },
}

fn read_text(r: &mut Reader<'_>) -> Result<String> {
    String::from_utf16(&text(r.text_bytes()?)).map_err(|_| Error::Encoding)
}
fn write_text(w: &mut Writer, s: &str) -> Result<()> {
    w.text(&s.encode_utf16().collect::<Vec<_>>())
}

fn features(names: &[String]) -> Result<Vec<u8>> {
    let mut w = Writer::payload();
    w.len(names.len())?;
    for name in names {
        write_text(&mut w, name)?;
    }
    Ok(w.finish())
}

struct Fields<'a>(BTreeMap<u8, &'a [u8]>);
impl<'a> Fields<'a> {
    fn get(&self, tag: u8) -> Result<&'a [u8]> {
        self.0.get(&tag).copied().ok_or(Error::Encoding)
    }
    fn read<T>(&self, tag: u8, read: impl FnOnce(&mut Reader<'a>) -> Result<T>) -> Result<T> {
        let mut r = Reader::payload(self.get(tag)?);
        let value = read(&mut r)?;
        r.finish()?;
        Ok(value)
    }
    fn array<const N: usize>(&self, tag: u8) -> Result<[u8; N]> {
        self.get(tag)?.try_into().map_err(|_| Error::Encoding)
    }
    fn exact(&self, tag: u8, len: usize) -> Result<Vec<u8>> {
        let bytes = self.get(tag)?;
        if bytes.len() != len {
            return Err(Error::Encoding);
        }
        Ok(bytes.to_vec())
    }
    /// A public key, or the thumbprint of a key the connection holds.
    fn signing_key(&self, tag: u8) -> Result<Vec<u8>> {
        let bytes = self.get(tag)?;
        if bytes.len() != PUBLIC_KEY_BYTES && bytes.len() != THUMBPRINT_BYTES {
            return Err(Error::Encoding);
        }
        Ok(bytes.to_vec())
    }
    /// An absent field holds no keys. A present one holds at least one.
    fn keys(&self, tag: u8) -> Result<Vec<Vec<u8>>> {
        let Some(bytes) = self.0.get(&tag) else {
            return Ok(vec![]);
        };
        let keys: Vec<_> = bytes.chunks(PUBLIC_KEY_BYTES).map(<[u8]>::to_vec).collect();
        if bytes.is_empty()
            || bytes.len() % PUBLIC_KEY_BYTES != 0
            || keys.len() > MAX_OPEN_KEYS
            || keys.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(Error::Encoding);
        }
        Ok(keys)
    }
    fn names(&self, tag: u8) -> Result<Vec<String>> {
        self.read(tag, |r| {
            let mut names = vec![];
            for _ in 0..r.count(256, 4)? {
                let name = read_text(r)?;
                if name.is_empty() || names.contains(&name) {
                    return Err(Error::Encoding);
                }
                names.push(name);
            }
            Ok(names)
        })
    }
    fn did(&self, tag: u8) -> Result<String> {
        let bytes = self.array::<57>(tag)?;
        if !bytes.is_ascii() {
            return Err(Error::Encoding);
        }
        String::from_utf8(bytes.to_vec()).map_err(|_| Error::Encoding)
    }
    fn optional_u32(&self, tag: u8) -> Result<Option<u32>> {
        self.0
            .get(&tag)
            .map(|_| self.read(tag, Reader::u32))
            .transpose()
    }
}

impl Control {
    /// Decodes one known kind, rejecting duplicate fields and trailing bytes.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        Self::decode_with_presence(bytes).map(|(message, _)| message)
    }

    /// Returns the negotiated welcome extension alongside the base control.
    pub fn decode_with_presence(bytes: &[u8]) -> Option<(Self, Option<PresenceLimits>)> {
        let message = Self::parse(bytes).ok()?;
        Routing::decode(bytes)?;
        Some(message)
    }

    fn parse(bytes: &[u8]) -> Result<(Self, Option<PresenceLimits>)> {
        let (kind, mut reader) = Reader::message(bytes)?;
        let last_tag = match kind {
            13 => 5,
            14 => 16,
            15 => 15,
            16 => 3,
            17 => 1,
            18 | 19 => 2,
            _ => return Err(Error::Encoding),
        };
        let mut f = Fields(BTreeMap::new());
        for _ in 0..reader.count(65536, 5)? {
            let tag = reader.byte()?;
            let len = reader.u32()? as usize;
            let value = reader.take(len)?;
            if (1..=last_tag).contains(&tag) && f.0.insert(tag, value).is_some() {
                return Err(Error::Encoding);
            }
        }
        reader.finish()?;
        let presence = if kind == 15 && f.0.contains_key(&12) {
            Some(f.read(12, PresenceLimits::read)?)
        } else {
            None
        };
        let message = match kind {
            13 => Self::Challenge {
                nonce: f.array(1)?,
                identity: f.did(2)?,
                time: f.read(3, Reader::u64)?,
                offers: f.names(4)?,
                requires: f.names(5)?,
            },
            14 => {
                let kind = match f.array(1)? {
                    [0] if !f.0.contains_key(&9) => ClientKind::Row,
                    [1] => ClientKind::Engine(f.read(9, |r| {
                        let formats = (0..r.count(256, 4)?)
                            .map(|_| r.u32())
                            .collect::<Result<_>>()?;
                        let profiles = (0..r.count(256, 32)?)
                            .map(|_| r.fixed())
                            .collect::<Result<_>>()?;
                        Ok(CoreSupport { formats, profiles })
                    })?),
                    _ => return Err(Error::Encoding),
                };
                Self::Open(Open {
                    kind,
                    understands: f.names(2)?,
                    requires: f.names(3)?,
                    client_nonce: f.array(4)?,
                    signing_key: f.signing_key(5)?,
                    signature: {
                        let proof = f.get(6)?;
                        crate::cose::read_sign1(proof).ok_or(Error::Encoding)?;
                        proof.to_vec()
                    },
                    keys: f.keys(16)?,
                    chain: f.read(7, |r| {
                        (0..r.count(4, 4)?)
                            .map(|_| {
                                let n = r.u32()? as usize;
                                Ok(r.take(n)?.to_vec())
                            })
                            .collect()
                    })?,
                    scope: f.0.get(&8).map(|v| v.to_vec()),
                    client: f
                        .0
                        .get(&10)
                        .map(|_| {
                            f.read(10, |r| {
                                Ok(ClientInfo {
                                    name: read_text(r)?,
                                    build: read_text(r)?,
                                })
                            })
                        })
                        .transpose()?,
                })
            }
            15 => Self::Welcome {
                offers: if f.0.contains_key(&9) {
                    f.names(9)?
                } else {
                    vec![]
                },
                principal: f.did(1)?,
                expires: f.read(2, Reader::u64)?,
                renewal_nonce: f.array(3)?,
                retry_window_ms: f.read(4, Reader::u64)?,
                limits: f.read(5, |r| {
                    Ok(Limits {
                        message: r.u32()?,
                        max_event_bytes: f.optional_u32(10)?,
                        max_value_bytes: f.optional_u32(11)?,
                        window: r.u32()?,
                        events_per_second: r.u32()?,
                    })
                })?,
                token: f.array(6)?,
                server_key: f
                    .0
                    .contains_key(&15)
                    .then(|| f.exact(15, PUBLIC_KEY_BYTES))
                    .transpose()?,
                server_signature: {
                    let proof = f.get(7)?;
                    crate::cose::read_sign1(proof).ok_or(Error::Encoding)?;
                    proof.to_vec()
                },
            },
            16 => Self::Refused {
                reason: match f.array(1)? {
                    [0] => Refused::Features,
                    [1] => Refused::UpdateRequired,
                    [2] => Refused::Authentication,
                    [3] => Refused::Unavailable,
                    [number] => Refused::Unknown(number),
                },
                features: f.names(2)?,
                retry_after_ms: f.optional_u32(3)?,
            },
            17 => Self::Renew {
                signature: f.exact(1, SIGNATURE_BYTES)?,
            },
            18 => Self::Renewed {
                expires: f.read(1, Reader::u64)?,
                renewal_nonce: f.array(2)?,
            },
            19 => Self::Closing {
                reason: match f.array(1)? {
                    [0] => Closing::Restart,
                    [1] => Closing::Expired,
                    [2] => Closing::Authority,
                    [3] => Closing::Features,
                    [4] => Closing::Protocol,
                    [number] => Closing::Unknown(number),
                },
                retry_after_ms: f.optional_u32(2)?,
            },
            _ => return Err(Error::Encoding),
        };
        Ok((message, presence))
    }

    /// Emits the fields in ascending tag order.
    pub fn encode(&self) -> Option<Vec<u8>> {
        self.encode_with_presence(None)
    }

    /// Includes field 12 only on a welcome for a client that listed presence.
    pub fn encode_with_presence(&self, limits: Option<PresenceLimits>) -> Option<Vec<u8>> {
        if limits.is_some() && !matches!(self, Self::Welcome { .. }) {
            return None;
        }
        self.write(limits).ok()
    }
    fn write(&self, presence: Option<PresenceLimits>) -> Result<Vec<u8>> {
        let mut fields = Vec::new();
        let mut add = |tag, bytes: &[u8]| fields.push((tag, bytes.to_vec()));
        let tag = match self {
            Self::Challenge {
                nonce,
                identity,
                time,
                offers,
                requires,
            } => {
                add(1, nonce);
                add(2, identity.as_bytes());
                add(3, &time.to_le_bytes());
                add(4, &features(offers)?);
                add(5, &features(requires)?);
                13
            }
            Self::Open(m) => {
                add(1, &[u8::from(matches!(m.kind, ClientKind::Engine(_)))]);
                add(2, &features(&m.understands)?);
                add(3, &features(&m.requires)?);
                add(4, &m.client_nonce);
                add(5, &m.signing_key);
                add(6, &m.signature);
                let mut w = Writer::payload();
                w.len(m.chain.len())?;
                for link in &m.chain {
                    w.len(link.len())?;
                    w.bytes(link)?;
                }
                add(7, &w.finish());
                if let Some(scope) = &m.scope {
                    add(8, scope);
                }
                if let ClientKind::Engine(core) = &m.kind {
                    let mut w = Writer::payload();
                    w.len(core.formats.len())?;
                    for format in &core.formats {
                        w.u32(*format)?;
                    }
                    w.len(core.profiles.len())?;
                    for profile in &core.profiles {
                        w.bytes(profile)?;
                    }
                    add(9, &w.finish());
                }
                if let Some(client) = &m.client {
                    let mut w = Writer::payload();
                    write_text(&mut w, &client.name)?;
                    write_text(&mut w, &client.build)?;
                    add(10, &w.finish());
                }
                if !m.keys.is_empty() {
                    // The field holds the keys end to end with no lengths,
                    // so two keys of other sizes could add up to a length
                    // that a reader accepts.
                    if m.keys.iter().any(|key| key.len() != PUBLIC_KEY_BYTES) {
                        return Err(Error::Encoding);
                    }
                    add(16, &m.keys.concat());
                }
                14
            }
            Self::Welcome {
                offers,
                principal,
                expires,
                renewal_nonce,
                retry_window_ms,
                limits,
                token,
                server_key,
                server_signature,
            } => {
                add(1, principal.as_bytes());
                add(2, &expires.to_le_bytes());
                add(3, renewal_nonce);
                add(4, &retry_window_ms.to_le_bytes());
                let mut w = Writer::payload();
                w.u32(limits.message)?;
                w.u32(limits.window)?;
                w.u32(limits.events_per_second)?;
                add(5, &w.finish());
                add(6, token);
                add(7, server_signature);
                if !offers.is_empty() {
                    add(9, &features(offers)?);
                }
                if let Some(bytes) = limits.max_event_bytes {
                    add(10, &bytes.to_le_bytes());
                }
                if let Some(bytes) = limits.max_value_bytes {
                    add(11, &bytes.to_le_bytes());
                }
                if let Some(p) = presence {
                    add(12, &p.encode()?);
                }
                if let Some(key) = server_key {
                    add(15, key);
                }
                15
            }
            Self::Refused {
                reason,
                features: names,
                retry_after_ms,
            } => {
                add(1, &[reason.number()?]);
                add(2, &features(names)?);
                if let Some(ms) = retry_after_ms {
                    add(3, &ms.to_le_bytes());
                }
                16
            }
            Self::Renew { signature } => {
                add(1, signature);
                17
            }
            Self::Renewed {
                expires,
                renewal_nonce,
            } => {
                add(1, &expires.to_le_bytes());
                add(2, renewal_nonce);
                18
            }
            Self::Closing {
                reason,
                retry_after_ms,
            } => {
                add(1, &[reason.number()?]);
                if let Some(ms) = retry_after_ms {
                    add(2, &ms.to_le_bytes());
                }
                19
            }
        };
        let mut w = Writer::message(tag);
        w.len(fields.len())?;
        for (tag, value) in fields {
            w.byte(tag)?;
            w.len(value.len())?;
            w.bytes(&value)?;
        }
        let bytes = w.finish_fields();
        Self::parse(&bytes)?;
        Ok(bytes)
    }
}
