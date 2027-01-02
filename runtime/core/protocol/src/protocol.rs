//! The CRAB v1 session envelope. Core payloads are opaque byte strings.

mod wire;

#[cfg(not(target_arch = "wasm32"))]
pub use crate::describe::{Describe, Described};
#[cfg(not(target_arch = "wasm32"))]
pub use crate::outcome_query::{OutcomeQuery, Settled, SettledState};
#[cfg(not(target_arch = "wasm32"))]
pub use crate::resolve::{Resolve, Resolved, ResolvedMessage};
#[cfg(not(target_arch = "wasm32"))]
pub use crate::space::{Create, CreateResult, Created, Genesis, Nonce, Review};

use std::{collections::HashSet, error::Error, fmt, hash::Hash};

#[cfg(not(target_arch = "wasm32"))]
pub use crate::outcome::{
    self as call, Disposition, Minted, Reason, ReasonClass, ReceivedReason, Shown, Unsupported,
};
use crate::statement::{FIELD, Provenance};
use wire::{Reader, Result, Writer};

pub use crate::MAX_IDENTIFIER_BYTES;

#[cfg(not(target_arch = "wasm32"))]
const _: () = {
    assert!(MAX_IDENTIFIER_BYTES >= commonfabric_core_identity::MIN_FOUR_DELEGATION_OPEN_BYTES);
};

/// Largest CRAB message accepted by either peer.
pub use crate::MAX_FRAME_BYTES;

/// Canonical byte identifiers are represented as lowercase hex by the browser.
pub type Identifier = Vec<u8>;

/// Text in the session protocol is a sequence of UTF-16 code units.
pub type Text = Vec<u16>;

/// A session message failed CRAB framing or validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CodecError(&'static str);

impl fmt::Display for CodecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl Error for CodecError {}

/// A directional decoder can skip an unknown kind only after checking its length.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodeError {
    Unknown { kind: u8 },
    Invalid(CodecError),
}

impl From<CodecError> for DecodeError {
    fn from(error: CodecError) -> Self {
        Self::Invalid(error)
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown { kind } => write!(formatter, "Unknown message kind {kind}"),
            Self::Invalid(error) => error.fmt(formatter),
        }
    }
}

impl Error for DecodeError {}

const BODY_START: usize = b"CRAB\x01".len() + 1 + 4;

impl Writer {
    fn kind(&mut self, kind: u8) -> Result<()> {
        self.u8(kind)?;
        self.u32(0)
    }

    fn finish_message(mut self) -> Result<Vec<u8>> {
        self.u32(0)?;
        self.finish_fields()
    }

    fn finish_fields(self) -> Result<Vec<u8>> {
        let mut bytes = self.finish();
        let length = (bytes.len() - BODY_START) as u32;
        bytes[BODY_START - 4..BODY_START].copy_from_slice(&length.to_le_bytes());
        Ok(bytes)
    }
}

/// The transport supplies exactly one envelope per frame. A kind we do not
/// understand has an opaque body, including its extension list.
fn decode<T>(
    bytes: &[u8],
    read: impl FnOnce(&mut Reader<'_>, u8) -> Result<T>,
) -> std::result::Result<T, DecodeError> {
    decode_with_generation(bytes, read).map(|(message, _)| message)
}

/// Subscription extensions are kept separate from the worker's view request.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReadOptions {
    /// Use the exported row interface even on a mounted engine session.
    pub rows: bool,
    pub generation: Option<u64>,
    pub once: bool,
    pub projection: Option<Vec<u32>>,
    /// Asks for the view that the instance shows on a page, which the server
    /// chooses. The message then carries view 0, and `first` says which view it
    /// holds.
    pub page: Option<Choice>,
    /// What the session states about the session values.
    pub provenance: Option<Provenance>,
}

/// Who may know what made a page show an instance.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum Choice {
    #[default]
    Public,
    /// Not everybody. The instances that this one shows are then opened by the
    /// page itself only if nobody sees who opens them.
    Private,
}

/// The export whose view a page shows, as a subscription names it.
const PAGE_EXPORT: &[u8] = b"[UI]";

fn decode_with_generation<T>(
    bytes: &[u8],
    read: impl FnOnce(&mut Reader<'_>, u8) -> Result<T>,
) -> std::result::Result<(T, Option<u64>), DecodeError> {
    decode_extended(
        bytes,
        read,
        &mut Vec::new(),
        &mut None,
        &mut None,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .map(|(m, o)| (m, o.generation))
}

fn decode_extended<T>(
    bytes: &[u8],
    read: impl FnOnce(&mut Reader<'_>, u8) -> Result<T>,
    ended: &mut Vec<(u32, u32)>,
    branch: &mut Option<u64>,
    gap: &mut Option<u64>,
    live: &mut Vec<LiveChange>,
    session_values: &mut Vec<u8>,
) -> std::result::Result<(T, ReadOptions), DecodeError> {
    let mut r = Reader::new(bytes)?;
    let kind = r.u8()?;
    let len = r.u32()? as usize;
    if len != bytes.len() - BODY_START {
        return Err(CodecError("Invalid message length").into());
    }
    if kind > 12 {
        return Err(DecodeError::Unknown { kind });
    }
    let message = read(&mut r, kind)?;
    let mut options = ReadOptions::default();
    let mut once = None;
    if kind != 3 {
        for (tag, value) in r.list(|r| Ok((r.u8()?, r.blob()?)))? {
            if kind == 0 && tag == 6 {
                read_branch(branch, &value)?;
            } else if matches!(kind, 0 | 4 | 5) && tag == 2 {
                if options.generation.is_some() {
                    return Err(CodecError("Duplicate generation").into());
                }
                options.generation = Some(u64::from_le_bytes(
                    value
                        .try_into()
                        .map_err(|_| CodecError("Invalid generation"))?,
                ));
            } else if kind == 5 && tag == 8 {
                if !live.is_empty() {
                    return Err(CodecError("Duplicate live changes").into());
                }
                let mut r = Reader::payload(&value);
                *live = r.list(|r| {
                    let sub_id = r.u32()?;
                    let kind = match r.u8()? {
                        0 => LiveKind::Provisional,
                        1 => LiveKind::Sealed,
                        2 => LiveKind::Reverted,
                        _ => return Err(CodecError("Unknown live change")),
                    };
                    let revision = positive(r.u64()?)?;
                    let positions = read_positions(r)?;
                    let delta = r.blob()?;
                    if (kind == LiveKind::Provisional) == delta.is_empty() {
                        return Err(CodecError("Invalid live delta"));
                    }
                    Ok(LiveChange {
                        sub_id,
                        kind,
                        revision,
                        positions,
                        delta,
                    })
                })?;
                r.end()?;
                if live.is_empty() {
                    return Err(CodecError("Empty live changes").into());
                }
                distinct(live.iter().map(|c| c.sub_id))?;
            } else if kind == 4 && tag == 7 {
                if gap.is_some() {
                    return Err(CodecError("Duplicate restore gap").into());
                }
                *gap = Some(positive(u64::from_le_bytes(
                    value
                        .try_into()
                        .map_err(|_| CodecError("Invalid restore gap"))?,
                ))?);
            } else if kind == 5 && tag == 5 {
                if !ended.is_empty()
                    || value.is_empty()
                    || value.len() % 8 != 0
                    || value.len() > 65536 * 8
                {
                    return Err(CodecError("Invalid subscription refusals").into());
                }
                for &[sub, count] in value.as_chunks::<4>().0.as_chunks::<2>().0 {
                    ended.push((
                        u32::from_le_bytes(sub),
                        positive(u32::from_le_bytes(count))?,
                    ));
                }
                distinct(ended.iter().map(|p| p.0))?;
            } else if kind == 0 && tag == 9 {
                if options.rows || value.as_slice() != [1] {
                    return Err(CodecError("Invalid row delivery flag").into());
                }
                options.rows = true;
            } else if kind == 0 && tag == 11 {
                let choice = match value.split_first() {
                    Some((0, PAGE_EXPORT)) => Choice::Public,
                    Some((1, PAGE_EXPORT)) => Choice::Private,
                    _ => return Err(CodecError("Invalid export name").into()),
                };
                if options.page.replace(choice).is_some() {
                    return Err(CodecError("Invalid export name").into());
                }
            } else if kind == 0 && tag == 10 {
                if !session_values.is_empty() || value.is_empty() {
                    return Err(CodecError("Invalid session values").into());
                }
                *session_values = value;
            } else if kind == 0 && tag == FIELD {
                let provenance = Provenance::decode(&value).ok();
                if options.provenance.is_some() || provenance.is_none() {
                    return Err(CodecError("Invalid provenance").into());
                }
                options.provenance = provenance;
            } else if kind == 0 && tag == 3 {
                if once.is_some() || !matches!(value.as_slice(), [0] | [1]) {
                    return Err(CodecError("Invalid once flag").into());
                }
                once = Some(value[0] != 0);
            } else if kind == 0 && tag == 4 {
                if options.projection.is_some() || value.len() < 4 {
                    return Err(CodecError("Invalid projection").into());
                }
                let count = u32::from_le_bytes(value[..4].try_into().unwrap()) as usize;
                if count > 65536 || value.len() != 4 + 4 * count {
                    return Err(CodecError("Invalid projection size").into());
                }
                let fields = value[4..]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect::<Vec<_>>();
                distinct(fields.iter())?;
                options.projection = Some(fields);
            }
        }
    }
    if options.provenance.is_some() && session_values.is_empty() {
        return Err(CodecError("Provenance without session values").into());
    }
    if gap.is_some_and(|g| g > options.generation.unwrap_or_default()) {
        return Err(CodecError("Restore gap exceeds generation").into());
    }
    options.once = once.unwrap_or(false);
    r.end()?;
    Ok((message, options))
}

/// Adds the generation to a locally encoded subscribe, first or frame.
pub fn with_generation(bytes: Vec<u8>, generation: u64) -> Result<Vec<u8>> {
    with_extensions(bytes, generation, &[], 0, &[])
}

/// Carries the last forced restore across subsequent complete restores.
pub fn with_restore(bytes: Vec<u8>, generation: u64, gap: u64) -> Result<Vec<u8>> {
    with_extensions(bytes, generation, &[], gap, &[])
}

fn with_extensions(
    mut bytes: Vec<u8>,
    generation: u64,
    ended: &[(u32, u32)],
    gap: u64,
    live: &[LiveChange],
) -> Result<Vec<u8>> {
    if bytes.len() < BODY_START + 4
        || bytes.len() > MAX_FRAME_BYTES - 13
        || !matches!(bytes[5], 0 | 4 | 5)
        || !bytes.ends_with(&[0; 4])
    {
        return Err(CodecError("Expected unextended position message"));
    }
    let end = bytes.len() - 4;
    bytes[end..].copy_from_slice(
        &(1 + u32::from(!ended.is_empty()) + u32::from(gap != 0) + u32::from(!live.is_empty()))
            .to_le_bytes(),
    );
    bytes.push(2);
    bytes.extend_from_slice(&8u32.to_le_bytes());
    bytes.extend_from_slice(&generation.to_le_bytes());
    if gap != 0 {
        if bytes[5] != 4 || gap > generation || bytes.len() > MAX_FRAME_BYTES - 13 {
            return Err(CodecError("Invalid first restore gap"));
        }
        bytes.push(7);
        bytes.extend(8u32.to_le_bytes());
        bytes.extend(gap.to_le_bytes());
    }
    if !ended.is_empty() {
        if ended.len() > 65536 || bytes.len() + 5 + 8 * ended.len() > MAX_FRAME_BYTES {
            return Err(CodecError("Too many subscription refusals"));
        }
        bytes.push(5);
        bytes.extend(((8 * ended.len()) as u32).to_le_bytes());
        for &(sub, request) in ended {
            bytes.extend(sub.to_le_bytes());
            bytes.extend(positive(request)?.to_le_bytes());
        }
    }
    if !live.is_empty() {
        let mut w = Writer::payload();
        w.list(live, |w, c| {
            w.u32(c.sub_id)?;
            w.u8(c.kind as u8)?;
            w.u64(positive(c.revision)?)?;
            write_positions(w, c.positions)?;
            if (c.kind == LiveKind::Provisional) == c.delta.is_empty() {
                return Err(CodecError("Invalid live delta"));
            }
            w.blob(&c.delta)
        })?;
        let body = w.finish();
        if bytes.len() + 5 + body.len() > MAX_FRAME_BYTES {
            return Err(CodecError("Oversized live frame"));
        }
        bytes.push(8);
        bytes.extend((body.len() as u32).to_le_bytes());
        bytes.extend(body);
    }
    let len = (bytes.len() - BODY_START) as u32;
    bytes[BODY_START - 4..BODY_START].copy_from_slice(&len.to_le_bytes());
    Ok(bytes)
}

pub use crate::space::Positions;

/// An opaque seek cursor and a requested row count.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ViewWindow {
    pub cursor: Vec<u8>,
    pub count: u32,
}

/// Starts or resumes delivery of a view.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubscribeMessage {
    pub sub_id: u32,
    pub request_id: u32,
    pub space: Identifier,
    pub instance: Identifier,
    pub view: u32,
    pub parameters: Vec<u8>,
    pub window: ViewWindow,
    pub held_plan_hashes: Vec<[u8; 32]>,
    pub positions: Option<Positions>,
    pub include_changes: bool,
    /// The tab's values of the fields that the view reads, encoded as in an
    /// event. A new session starts without them (CLIENT-7).
    pub session_values: Vec<u8>,
}

/// Changes the requested window of a live subscription.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowMessage {
    pub sub_id: u32,
    pub request_id: u32,
    pub window: ViewWindow,
}

/// Releases a subscription.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnsubscribeMessage {
    pub sub_id: u32,
}

/// A client event and its stable retry identity.
#[derive(Clone, Debug, PartialEq)]
pub struct EventMessage {
    pub client_event_id: Identifier,
    pub space: Identifier,
    pub instance: Identifier,
    /// The executable version that supplied the binding, when sent by the client.
    pub plan: Option<[u8; 32]>,
    pub handler: u32,
    pub created_at_ms: f64,
    pub owning_row: Option<Vec<u8>>,
    pub arguments: Vec<u8>,
    pub session_values: Vec<u8>,
    pub dependencies: Vec<Identifier>,
    pub evidence: Option<Vec<u8>>,
    /// The encoded [`Statement`](crate::statement::Statement), or empty.
    pub statement: Vec<u8>,
}

#[cfg(not(target_arch = "wasm32"))]
impl EventMessage {
    /// Returns the fixed-size CALL-20 key for a concrete invocation site.
    pub fn outcome_target(&self) -> Option<[u8; 32]> {
        use commonfabric_core_ir::identity::{Cause, Derivation, IdentityKey, SpaceIdentity, mint};
        let instance = self.instance.as_slice().try_into().ok()?;
        let owning_row = match self.owning_row.as_deref() {
            None => None,
            Some(bytes) if bytes.len() == 32 => Some(bytes.try_into().ok()?),
            Some(bytes) => {
                // Match the queue's pre-allocation identity for a provisional owner.
                let cause = crate::payload::allocation_cause(bytes)?;
                if !self.dependencies.contains(&cause.event) {
                    return None;
                }
                Some(
                    *mint(
                        &SpaceIdentity::new(&instance),
                        &Cause::Derived {
                            site: cause.creation.site,
                            from: Derivation::Group(IdentityKey::Bytes(bytes)),
                        },
                    )
                    .as_bytes(),
                )
            }
        };
        Some(Self::target_for(instance, self.handler, owning_row))
    }

    /// Computes the outcome key when the sender knows the invocation site
    /// but does not possess the event, as for a person's reviewed action.
    pub fn target_for(instance: [u8; 32], handler: u32, owning_row: Option<[u8; 32]>) -> [u8; 32] {
        let target = commonfabric_core_store::schema::admin::EventTarget {
            instance,
            handler,
            owning_row,
        };
        commonfabric_core_ir::bundle::content_hash(&target.encode())
    }
}

const EVENT_PLAN: u8 = 1;

/// The result of an event, identified by the client retry key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EventOutcome {
    pub client_event_id: Identifier,
    pub kind: Outcome,
}

/// The event outcome variants carried by a frame.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    #[cfg(not(target_arch = "wasm32"))]
    Receipt(Box<call::ReceivedOutcome>),
    /// An ephemeral browser instruction. The durable result stays a reference.
    #[cfg(not(target_arch = "wasm32"))]
    Opened(Box<call::ReceivedOutcome>, String),
    #[cfg(not(target_arch = "wasm32"))]
    Rejected {
        reason: ReceivedReason,
    },
    #[cfg(target_arch = "wasm32")]
    Payload(Vec<u8>),
    Committed {
        allocations: Vec<u8>,
    },
    #[cfg(not(target_arch = "wasm32"))]
    Refused {
        reason: ReceivedReason,
    },
    Fault,
    Busy {
        retry_after_ms: u32,
    },
    PlanChanged,
    /// The number of a kind that this build does not know. The event may have
    /// taken effect.
    #[cfg(not(target_arch = "wasm32"))]
    Unknown(u8),
}

/// Core-produced dictionaries for a particular session delivery.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Dictionaries {
    pub plans: Vec<u8>,
    pub identifiers: Vec<u8>,
    pub labels: Vec<u8>,
}

/// First or resumed delivery for a subscription.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FirstMessage {
    pub seq: u64,
    pub sub_id: u32,
    pub request_id: u32,
    pub positions: Positions,
    pub dictionaries: Dictionaries,
    pub rows: Vec<u8>,
    pub support_rows: Vec<u8>,
    pub changes: Option<Vec<u8>>,
}

/// A window response or a subscription's advance to new confirmed positions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubscriptionDelta {
    pub sub_id: u32,
    pub request_id: Option<u32>,
    pub positions: Positions,
    pub delta: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum LiveKind {
    Provisional,
    Sealed,
    Reverted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LiveChange {
    pub sub_id: u32,
    pub kind: LiveKind,
    pub revision: u64,
    pub positions: Positions,
    pub delta: Vec<u8>,
}

/// A session's deltas and event outcomes released together after a commit.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FrameMessage {
    pub seq: u64,
    pub dictionaries: Dictionaries,
    pub deltas: Vec<SubscriptionDelta>,
    /// Outgoing events or, on decode, the prediction summaries of `replies`.
    pub outcomes: Vec<EventOutcome>,
    /// Complete event replies, including results, positions and static reasons.
    pub replies: Vec<EventOutcome>,
}

/// A refusal correlated to a particular subscription request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefusalMessage {
    pub seq: u64,
    pub sub_id: u32,
    pub request_id: u32,
    pub reason: Refusal,
}

/// Refusals of subscription and request-scoped operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Refused,
    NotFound,
    Busy {
        retry_after_ms: u32,
    },
    /// The read reached a bound, and the session may be told which.
    #[cfg(not(target_arch = "wasm32"))]
    Limit {
        limit: call::Limit,
        value: u64,
    },
    /// The instance exists, and the server cannot run its plan.
    #[cfg(not(target_arch = "wasm32"))]
    Unavailable,
    /// A page subscription needs a connection to another server.
    NotSupported,
    /// The visible instance exports no presentation.
    NoView,
    /// The number of a reason that this build does not know. It is only read.
    Unknown(u8),
}

/// A display-only text update to an opaque hole reference.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StreamMessage {
    pub seq: u64,
    pub sub_id: u32,
    pub hole: Vec<u8>,
    pub text: Text,
}

/// Message kinds that let a session track a read without decoding its rows.
pub const SUBSCRIBE: u8 = 0;
pub const UNSUBSCRIBE: u8 = 2;

/// The client-to-server CRAB messages.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientMessage {
    /// A space owner sets or clears the root using the same instance
    /// identifier as a subscription. The session supplies the principal.
    DesignateRoot {
        client_event_id: Identifier,
        space: Identifier,
        instance: Option<Identifier>,
    },
    Subscribe(SubscribeMessage),
    Window(WindowMessage),
    Unsubscribe(UnsubscribeMessage),
    Event(EventMessage),
}

/// The server-to-client CRAB messages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ServerMessage {
    First(FirstMessage),
    Frame(FrameMessage),
    Refusal(RefusalMessage),
    Stream(StreamMessage),
}

/// Both directions of the CRAB session protocol.
#[derive(Clone, Debug, PartialEq)]
pub enum RowMessage {
    Client(ClientMessage),
    Server(ServerMessage),
}

impl SubscribeMessage {
    /// Encodes all requested read extensions in tag order.
    pub fn encode_read(&self, options: &ReadOptions) -> Result<Vec<u8>> {
        self.encode_scoped(options, None)
    }

    pub fn encode_scoped(&self, options: &ReadOptions, branch: Option<u64>) -> Result<Vec<u8>> {
        let mut base = self.clone();
        let session_values = std::mem::take(&mut base.session_values);
        let mut bytes = ClientMessage::Subscribe(base).encode()?;
        let mut fields = Vec::new();
        if let Some(g) = options.generation {
            if self.positions.is_none() {
                return Err(CodecError("Missing generation positions"));
            }
            fields.push((2, g.to_le_bytes().to_vec()));
        }
        if options.once {
            fields.push((3, vec![1]));
        }
        if let Some(ids) = &options.projection {
            if ids.len() > 65536 {
                return Err(CodecError("Oversized projection"));
            }
            distinct(ids.iter())?;
            let mut value = (ids.len() as u32).to_le_bytes().to_vec();
            for id in ids {
                value.extend_from_slice(&id.to_le_bytes());
            }
            fields.push((4, value));
        }
        if let Some(b) = branch {
            fields.push((6, b.to_le_bytes().to_vec()));
        }
        if options.rows {
            fields.push((9, vec![1]));
        }
        if !session_values.is_empty() {
            fields.push((10, session_values));
        }
        if let Some(choice) = options.page {
            fields.push((11, [&[choice as u8], PAGE_EXPORT].concat()));
        }
        if let Some(provenance) = &options.provenance {
            if self.session_values.is_empty() {
                return Err(CodecError("Provenance without session values"));
            }
            let provenance = provenance.encode();
            fields.push((FIELD, provenance.map_err(|_| CodecError("Provenance"))?));
        }
        bytes.truncate(bytes.len() - 4);
        bytes.extend_from_slice(&(fields.len() as u32).to_le_bytes());
        for (tag, value) in fields {
            bytes.push(tag);
            bytes.extend_from_slice(&(value.len() as u32).to_le_bytes());
            bytes.extend(value);
        }
        if bytes.len() > MAX_FRAME_BYTES {
            return Err(CodecError("Oversized frame"));
        }
        let length = (bytes.len() - BODY_START) as u32;
        bytes[6..10].copy_from_slice(&length.to_le_bytes());
        Ok(bytes)
    }
}

impl ClientMessage {
    /// Encodes a complete client message.
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.encode_scoped(None)
    }

    pub fn encode_scoped(&self, branch: Option<u64>) -> Result<Vec<u8>> {
        if let Self::Subscribe(m) = self
            && (branch.is_some() || !m.session_values.is_empty())
        {
            return m.encode_scoped(&ReadOptions::default(), branch);
        }
        if branch.is_some() && !matches!(self, Self::Event(_)) {
            return Err(CodecError("Unexpected branch"));
        }
        let mut w = Writer::new();
        match self {
            Self::DesignateRoot {
                client_event_id,
                space,
                instance,
            } => {
                w.kind(12)?;
                w.identifier(client_event_id)?;
                w.identifier(space)?;
                w.optional(instance.as_deref(), Writer::identifier)?;
            }
            Self::Subscribe(m) => {
                w.kind(SUBSCRIBE)?;
                w.u32(m.sub_id)?;
                w.u32(positive(m.request_id)?)?;
                w.identifier(&m.space)?;
                if m.instance.is_empty() {
                    w.blob(&[])?;
                } else {
                    w.identifier(&m.instance)?;
                }
                w.u32(m.view)?;
                w.blob(&m.parameters)?;
                write_window(&mut w, &m.window)?;
                let mut hashes = m.held_plan_hashes.clone();
                distinct(hashes.iter())?;
                hashes.sort_unstable();
                w.list(&hashes, |w, hash| w.bytes(hash))?;
                w.optional(m.positions, write_positions)?;
                w.bool(m.include_changes)?;
            }
            Self::Window(m) => {
                w.kind(1)?;
                w.u32(m.sub_id)?;
                w.u32(positive(m.request_id)?)?;
                write_window(&mut w, &m.window)?;
            }
            Self::Unsubscribe(m) => {
                w.kind(UNSUBSCRIBE)?;
                w.u32(m.sub_id)?;
            }
            Self::Event(m) => {
                w.kind(3)?;
                w.identifier(&m.client_event_id)?;
                w.identifier(&m.space)?;
                w.identifier(&m.instance)?;
                w.u32(m.handler)?;
                w.u64(event_time(m.created_at_ms)?.to_bits())?;
                w.optional(m.owning_row.as_deref(), Writer::blob)?;
                w.blob(&m.arguments)?;
                w.blob(&m.session_values)?;
                distinct(m.dependencies.iter())?;
                w.list(&m.dependencies, |w, id| w.identifier(id))?;
                w.optional(m.evidence.as_deref(), Writer::blob)?;
                let fields = [m.plan.is_some(), branch.is_some(), !m.statement.is_empty()];
                w.u32(fields.into_iter().map(u32::from).sum())?;
                if let Some(plan) = m.plan {
                    w.u8(EVENT_PLAN)?;
                    w.blob(&plan)?;
                }
                if let Some(id) = branch {
                    w.u8(6)?;
                    w.blob(&id.to_le_bytes())?;
                }
                if !m.statement.is_empty() {
                    w.u8(FIELD)?;
                    w.blob(&m.statement)?;
                }
                return w.finish_fields();
            }
        }
        w.finish_message()
    }

    /// Reads the generation carried by a position-bearing message.
    pub fn decode_positioned(
        bytes: &[u8],
    ) -> std::result::Result<(Self, Option<u64>), DecodeError> {
        Self::decode_read(bytes).map(|(m, o)| (m, o.generation))
    }

    /// Retains the row options for the session dispatcher.
    pub fn decode_read(bytes: &[u8]) -> std::result::Result<(Self, ReadOptions), DecodeError> {
        Self::decode_scoped(bytes).map(|(m, o, _)| (m, o))
    }

    pub fn decode_scoped(
        bytes: &[u8],
    ) -> std::result::Result<(Self, ReadOptions, Option<u64>), DecodeError> {
        let mut event_branch = None;
        let mut branch = None;
        let mut session_values = Vec::new();
        let (mut message, options) = decode_extended(
            bytes,
            |r, k| read_client_scoped(r, k, &mut event_branch),
            &mut Vec::new(),
            &mut branch,
            &mut None,
            &mut Vec::new(),
            &mut session_values,
        )?;
        if options.generation.is_some()
            && matches!(
                message,
                Self::Subscribe(SubscribeMessage {
                    positions: None,
                    ..
                })
            )
        {
            return Err(CodecError("Missing generation positions").into());
        }
        if let Self::Subscribe(m) = &mut message {
            if options.page.is_some() && m.view != 0 {
                return Err(CodecError("A view beside an export name").into());
            }
            m.session_values = session_values;
        }
        Ok((message, options, branch.or(event_branch)))
    }

    /// Decodes one client message or signals an opaque kind to skip.
    pub fn decode(bytes: &[u8]) -> std::result::Result<Self, DecodeError> {
        Self::decode_positioned(bytes).map(|(message, _)| message)
    }
}

impl FrameMessage {
    /// Returns the single event list carried on the wire. A frame carrying
    /// both views must agree on every summary, including order and event ID.
    pub fn wire_events(&self) -> Result<&[EventOutcome]> {
        match (self.outcomes.as_slice(), self.replies.as_slice()) {
            (events, []) | ([], events) => Ok(events),
            (summaries, replies)
                if replies.len() == summaries.len()
                    && replies
                        .iter()
                        .zip(summaries)
                        .all(|(reply, summary)| &reply.summary() == summary) =>
            {
                Ok(replies)
            }
            _ => Err(CodecError("Conflicting frame outcomes and replies")),
        }
    }

    /// VIEW-93 changes travel separately from confirmed deltas so a reader
    /// without live-root support cannot apply an unsealed row as durable.
    pub fn encode_live(
        self,
        generation: u64,
        ended: &[(u32, u32)],
        changes: &[LiveChange],
    ) -> Result<Vec<u8>> {
        distinct(
            self.deltas
                .iter()
                .map(|d| d.sub_id)
                .chain(ended.iter().map(|p| p.0))
                .chain(changes.iter().map(|c| c.sub_id)),
        )?;
        with_extensions(
            ServerMessage::Frame(self).encode()?,
            generation,
            ended,
            0,
            changes,
        )
    }

    /// Tag five ends demand at the same delivery ordinal as the batch.
    pub fn encode_batch(self, generation: u64, ended: &[(u32, u32)]) -> Result<Vec<u8>> {
        self.encode_live(generation, ended, &[])
    }

    pub fn decode_live(bytes: &[u8]) -> std::result::Result<(Self, Vec<LiveChange>), DecodeError> {
        let mut live = Vec::new();
        let mut ended = Vec::new();
        let (ServerMessage::Frame(frame), _) = decode_extended(
            bytes,
            read_server,
            &mut ended,
            &mut None,
            &mut None,
            &mut live,
            &mut Vec::new(),
        )?
        else {
            return Err(CodecError("Expected live frame").into());
        };
        distinct(
            frame
                .deltas
                .iter()
                .map(|d| d.sub_id)
                .chain(ended.iter().map(|p| p.0))
                .chain(live.iter().map(|c| c.sub_id)),
        )?;
        Ok((frame, live))
    }

    /// Decodes subscription refusals alongside the surviving deltas.
    pub fn decode_batch(
        bytes: &[u8],
    ) -> std::result::Result<(Self, Vec<RefusalMessage>), DecodeError> {
        let mut ended = Vec::new();
        let (ServerMessage::Frame(frame), _) = decode_extended(
            bytes,
            read_server,
            &mut ended,
            &mut None,
            &mut None,
            &mut Vec::new(),
            &mut Vec::new(),
        )?
        else {
            return Err(CodecError("Expected a frame").into());
        };
        distinct(
            frame
                .deltas
                .iter()
                .map(|d| d.sub_id)
                .chain(ended.iter().map(|p| p.0)),
        )?;
        let refusals = ended
            .into_iter()
            .map(|(sub_id, request_id)| RefusalMessage {
                seq: frame.seq,
                sub_id,
                request_id,
                reason: Refusal::NotFound,
            })
            .collect();
        Ok((frame, refusals))
    }
}

impl ServerMessage {
    /// Encodes a complete server message.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut w = Writer::new();
        match self {
            Self::First(m) => {
                w.kind(4)?;
                w.u64(positive(m.seq)?)?;
                w.u32(m.sub_id)?;
                w.u32(positive(m.request_id)?)?;
                write_positions(&mut w, m.positions)?;
                write_dictionaries(&mut w, &m.dictionaries)?;
                w.blob(&m.rows)?;
                w.blob(&m.support_rows)?;
                w.optional(m.changes.as_deref(), Writer::blob)?;
            }
            Self::Frame(m) => {
                w.kind(5)?;
                w.u64(positive(m.seq)?)?;
                write_dictionaries(&mut w, &m.dictionaries)?;
                distinct(m.deltas.iter().map(|delta| delta.sub_id))?;
                w.list(&m.deltas, |w, delta| {
                    w.u32(delta.sub_id)?;
                    w.u32(delta.request_id.map(positive).transpose()?.unwrap_or(0))?;
                    write_positions(w, delta.positions)?;
                    w.blob(&delta.delta)
                })?;
                let replies = m.wire_events()?;
                distinct(replies.iter().map(|outcome| &outcome.client_event_id))?;
                w.list(replies, write_outcome)?;
            }
            Self::Refusal(m) => {
                w.kind(6)?;
                w.u64(positive(m.seq)?)?;
                w.u32(m.sub_id)?;
                w.u32(positive(m.request_id)?)?;
                match m.reason {
                    Refusal::Refused => w.u8(0)?,
                    Refusal::Busy { retry_after_ms } => {
                        w.u8(1)?;
                        w.u32(retry_after_ms)?;
                    }
                    Refusal::NotFound if m.sub_id == 0 => w.u8(2)?,
                    Refusal::NotFound => w.u8(3)?,
                    #[cfg(not(target_arch = "wasm32"))]
                    Refusal::Limit { limit, value } => {
                        w.u8(4)?;
                        w.u8(limit as u8)?;
                        w.u64(value)?;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    Refusal::Unavailable => w.u8(5)?,
                    Refusal::NotSupported => w.u8(6)?,
                    Refusal::NoView => w.u8(7)?,
                    Refusal::Unknown(_) => return Err(CodecError("Unknown refusal reason")),
                }
            }
            Self::Stream(m) => {
                w.kind(7)?;
                w.u64(positive(m.seq)?)?;
                w.u32(m.sub_id)?;
                w.blob(&m.hole)?;
                w.text(&m.text)?;
            }
        }
        w.finish_message()
    }

    /// Reads the generation carried by a position-bearing message.
    pub fn decode_positioned(
        bytes: &[u8],
    ) -> std::result::Result<(Self, Option<u64>), DecodeError> {
        decode_with_generation(bytes, read_server)
    }

    /// Reads the durable generation and forced gap from a first response.
    pub fn decode_restore(
        bytes: &[u8],
    ) -> std::result::Result<(Self, crate::outcome_query::RestoreGeneration), DecodeError> {
        let mut journal_gap_gen = None;
        let (message, options) = decode_extended(
            bytes,
            read_server,
            &mut Vec::new(),
            &mut None,
            &mut journal_gap_gen,
            &mut Vec::new(),
            &mut Vec::new(),
        )?;
        if !matches!(message, Self::First(_)) {
            return Err(CodecError("Expected first").into());
        }
        let generation = options.generation.ok_or(CodecError("Missing generation"))?;
        Ok((
            message,
            crate::outcome_query::RestoreGeneration {
                generation,
                journal_gap_gen,
            },
        ))
    }

    /// Decodes one server message or signals an opaque kind to skip.
    pub fn decode(bytes: &[u8]) -> std::result::Result<Self, DecodeError> {
        decode(bytes, read_server)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_sequence(&mut self, seq: u64) {
        match self {
            Self::First(m) => m.seq = seq,
            Self::Frame(m) => m.seq = seq,
            Self::Refusal(m) => m.seq = seq,
            Self::Stream(m) => m.seq = seq,
        }
    }
}

impl RowMessage {
    /// Decodes a complete message in either direction, skipping unknown kinds.
    pub fn decode(bytes: &[u8]) -> Result<Option<Self>> {
        let mut session_values = Vec::new();
        match decode_extended(
            bytes,
            |r, kind| match kind {
                0..=3 | 12 => read_client(r, kind).map(Self::Client),
                _ => read_server(r, kind).map(Self::Server),
            },
            &mut Vec::new(),
            &mut None,
            &mut None,
            &mut Vec::new(),
            &mut session_values,
        ) {
            Ok((mut message, _)) => {
                if let Self::Client(ClientMessage::Subscribe(m)) = &mut message {
                    m.session_values = session_values;
                }
                Ok(Some(message))
            }
            Err(DecodeError::Unknown { .. }) => Ok(None),
            Err(DecodeError::Invalid(error)) => Err(error),
        }
    }

    /// Encodes a complete message in either direction.
    pub fn encode(&self) -> Result<Vec<u8>> {
        match self {
            Self::Client(m) => m.encode(),
            Self::Server(m) => m.encode(),
        }
    }
}

fn read_branch(branch: &mut Option<u64>, bytes: &[u8]) -> Result<()> {
    if branch.is_some() {
        return Err(CodecError("Duplicate branch"));
    }
    *branch = Some(u64::from_le_bytes(
        bytes.try_into().map_err(|_| CodecError("Invalid branch"))?,
    ));
    Ok(())
}

fn read_client(r: &mut Reader<'_>, tag: u8) -> Result<ClientMessage> {
    read_client_scoped(r, tag, &mut None)
}
fn read_client_scoped(
    r: &mut Reader<'_>,
    tag: u8,
    branch: &mut Option<u64>,
) -> Result<ClientMessage> {
    Ok(match tag {
        12 => ClientMessage::DesignateRoot {
            client_event_id: r.identifier()?,
            space: r.identifier()?,
            instance: r.optional(Reader::identifier)?,
        },
        SUBSCRIBE => ClientMessage::Subscribe(SubscribeMessage {
            sub_id: r.u32()?,
            request_id: positive(r.u32()?)?,
            space: r.identifier()?,
            instance: r.instance(true)?,
            view: r.u32()?,
            parameters: r.blob()?,
            window: read_window(r)?,
            held_plan_hashes: read_hashes(r)?,
            positions: r.optional(read_positions)?,
            include_changes: r.bool()?,
            session_values: vec![],
        }),
        1 => ClientMessage::Window(WindowMessage {
            sub_id: r.u32()?,
            request_id: positive(r.u32()?)?,
            window: read_window(r)?,
        }),
        UNSUBSCRIBE => ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: r.u32()? }),
        3 => {
            let mut event = EventMessage {
                plan: None,
                client_event_id: r.identifier()?,
                space: r.identifier()?,
                instance: r.identifier()?,
                handler: r.u32()?,
                created_at_ms: event_time(f64::from_bits(r.u64()?))?,
                owning_row: r.optional(Reader::blob)?,
                arguments: r.blob()?,
                session_values: r.blob()?,
                dependencies: r.list(Reader::identifier)?,
                evidence: r.optional(Reader::blob)?,
                statement: vec![],
            };
            distinct(event.dependencies.iter())?;
            for (tag, bytes) in r.list(|r| Ok((r.u8()?, r.blob()?)))? {
                if tag == 6 {
                    read_branch(branch, &bytes)?;
                } else if tag == EVENT_PLAN {
                    if event.plan.is_some() {
                        return Err(CodecError("Duplicate event plan"));
                    }
                    event.plan = Some(
                        bytes
                            .try_into()
                            .map_err(|_| CodecError("Invalid event plan"))?,
                    );
                } else if tag == FIELD {
                    if !event.statement.is_empty() || bytes.is_empty() {
                        return Err(CodecError("Invalid event statement"));
                    }
                    event.statement = bytes;
                }
            }
            ClientMessage::Event(event)
        }
        4..=7 | 10..=11 => return Err(CodecError("Expected a client message")),
        _ => return Err(CodecError("Expected a view message")),
    })
}

fn read_first_prefix(r: &mut Reader<'_>) -> Result<(u64, u32, u32, Positions)> {
    Ok((
        positive(r.u64()?)?,
        r.u32()?,
        positive(r.u32()?)?,
        read_positions(r)?,
    ))
}

/// Leaves out the bytes of plans the session holds in a locally encoded
/// first delivery. The remaining dictionaries, rows and extensions pass
/// through unchanged. Returns nothing when no plan bytes can be omitted.
pub fn omit_held_plans(bytes: &[u8], held: &[[u8; 32]]) -> Option<Vec<u8>> {
    if held.is_empty() {
        return None;
    }
    let mut r = Reader::new(bytes).ok()?;
    if r.u8().ok()? != 4 || r.u32().ok()? as usize != bytes.len() - BODY_START {
        return None;
    }
    read_first_prefix(&mut r).ok()?;
    let prefix = &bytes[BODY_START..bytes.len() - r.remaining().len()];
    let table = r.borrowed_blob().ok()?;
    let mut plans = Reader::payload(table);
    let entries = plans
        .list(|r| Ok((r.fixed::<32>()?, r.borrowed_blob()?)))
        .ok()?;
    plans.end().ok()?;
    let mut smaller = Writer::payload();
    smaller
        .list(&entries, |w, (hash, plan)| {
            w.bytes(hash)?;
            w.blob(if held.binary_search(hash).is_ok() {
                &[]
            } else {
                plan
            })
        })
        .ok()?;
    let smaller = smaller.finish();
    if smaller.len() == table.len() {
        return None;
    }
    let mut message = Writer::new();
    message.kind(4).ok()?;
    message.bytes(prefix).ok()?;
    message.blob(&smaller).ok()?;
    message.bytes(r.remaining()).ok()?;
    message.finish_fields().ok()
}

fn read_server(r: &mut Reader<'_>, tag: u8) -> Result<ServerMessage> {
    Ok(match tag {
        4 => {
            let (seq, sub_id, request_id, positions) = read_first_prefix(r)?;
            ServerMessage::First(FirstMessage {
                seq,
                sub_id,
                request_id,
                positions,
                dictionaries: read_dictionaries(r)?,
                rows: r.blob()?,
                support_rows: r.blob()?,
                changes: r.optional(Reader::blob)?,
            })
        }
        5 => {
            let frame = FrameMessage {
                seq: positive(r.u64()?)?,
                dictionaries: read_dictionaries(r)?,
                deltas: r.list(|r| {
                    let sub_id = r.u32()?;
                    let request_id = r.u32()?;
                    Ok(SubscriptionDelta {
                        sub_id,
                        request_id: (request_id != 0).then_some(request_id),
                        positions: read_positions(r)?,
                        delta: r.blob()?,
                    })
                })?,
                ..Default::default()
            };
            let replies = r.list(read_outcome)?;
            distinct(replies.iter().map(|reply| &reply.client_event_id))?;
            distinct(frame.deltas.iter().map(|delta| delta.sub_id))?;
            ServerMessage::Frame(FrameMessage {
                outcomes: replies.iter().map(EventOutcome::summary).collect(),
                replies,
                ..frame
            })
        }
        6 => {
            let seq = positive(r.u64()?)?;
            let sub_id = r.u32()?;
            let request_id = positive(r.u32()?)?;
            let reason = match r.u8()? {
                0 => Refusal::Refused,
                1 => Refusal::Busy {
                    retry_after_ms: r.u32()?,
                },
                2 if sub_id == 0 => Refusal::NotFound,
                3 if sub_id != 0 => Refusal::NotFound,
                4 => {
                    let code = r.u8()?;
                    let value = r.u64()?;
                    #[cfg(target_arch = "wasm32")]
                    let _ = (code, value);
                    #[cfg(target_arch = "wasm32")]
                    let reason = Refusal::Refused;
                    // A later bound has no name in this client.
                    #[cfg(not(target_arch = "wasm32"))]
                    let reason = match call::Limit::ALL.get(code as usize) {
                        Some(&limit) => Refusal::Limit { limit, value },
                        None => Refusal::Refused,
                    };
                    reason
                }
                #[cfg(target_arch = "wasm32")]
                5 => Refusal::Refused,
                #[cfg(not(target_arch = "wasm32"))]
                5 => Refusal::Unavailable,
                6 => Refusal::NotSupported,
                7 => Refusal::NoView,
                2 | 3 => return Err(CodecError("Invalid refusal reason")),
                number => Refusal::Unknown(number),
            };
            ServerMessage::Refusal(RefusalMessage {
                seq,
                sub_id,
                request_id,
                reason,
            })
        }
        7 => ServerMessage::Stream(StreamMessage {
            seq: positive(r.u64()?)?,
            sub_id: r.u32()?,
            hole: r.blob()?,
            text: r.text()?,
        }),
        0..=3 | 8..=9 | 12 => return Err(CodecError("Expected a server message")),
        _ => return Err(CodecError("Expected a view message")),
    })
}

fn read_hashes(r: &mut Reader<'_>) -> Result<Vec<[u8; 32]>> {
    let hashes = r.list(Reader::fixed::<32>)?;
    distinct(hashes.iter())?;
    if hashes.windows(2).any(|pair| pair[0] > pair[1]) {
        return Err(CodecError("Unsorted plan hashes"));
    }
    Ok(hashes)
}

fn read_window(r: &mut Reader<'_>) -> Result<ViewWindow> {
    Ok(ViewWindow {
        cursor: r.blob()?,
        count: r.u32()?,
    })
}

fn write_window(w: &mut Writer, window: &ViewWindow) -> Result<()> {
    w.blob(&window.cursor)?;
    w.u32(window.count)
}

fn read_positions(r: &mut Reader<'_>) -> Result<Positions> {
    Ok(Positions {
        space: r.u64()?,
        user: r.optional(Reader::u64)?,
    })
}

fn write_positions(w: &mut Writer, positions: Positions) -> Result<()> {
    w.u64(positions.space)?;
    w.optional(positions.user, Writer::u64)
}

fn read_dictionaries(r: &mut Reader<'_>) -> Result<Dictionaries> {
    Ok(Dictionaries {
        plans: r.blob()?,
        identifiers: r.blob()?,
        labels: r.blob()?,
    })
}

fn write_dictionaries(w: &mut Writer, tables: &Dictionaries) -> Result<()> {
    w.blob(&tables.plans)?;
    w.blob(&tables.identifiers)?;
    w.blob(&tables.labels)
}

impl EventOutcome {
    /// Projects the native prediction status. Encoding a decoded frame always
    /// uses its complete replies.
    pub fn summary(&self) -> Self {
        #[cfg(target_arch = "wasm32")]
        return self.clone();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let denied = |reason: &ReceivedReason| Outcome::Refused {
                reason: reason.clone(),
            };
            let kind = match &self.kind {
                Outcome::Receipt(receipt) | Outcome::Opened(receipt, _) => {
                    match &receipt.disposition {
                        Disposition::Committed { minted, result, .. } => {
                            let mut allocations = Vec::new();
                            if let Shown::Value(call::Value::Bytes(bytes)) = result
                                && minted.is_empty()
                            {
                                allocations.clone_from(bytes);
                            } else {
                                allocations.extend((minted.len() as u32).to_le_bytes());
                                for row in minted {
                                    allocations.extend(row.site);
                                    allocations.extend(row.ordinal.to_le_bytes());
                                    allocations.extend(row.id);
                                }
                            }
                            Outcome::Committed { allocations }
                        }
                        Disposition::Refused { reason } => denied(reason),
                        Disposition::Fault => Outcome::Fault,
                        Disposition::PlanChanged => Outcome::PlanChanged,
                        Disposition::Undisclosed => self.kind.clone(),
                    }
                }
                Outcome::Rejected { reason } => denied(reason),
                _ => self.kind.clone(),
            };
            Self {
                client_event_id: self.client_event_id.clone(),
                kind,
            }
        }
    }
}

fn read_outcome(r: &mut Reader<'_>) -> Result<EventOutcome> {
    let client_event_id = r.identifier()?;
    let bytes = r.blob()?;
    #[cfg(target_arch = "wasm32")]
    let kind = Outcome::Payload(bytes);
    #[cfg(not(target_arch = "wasm32"))]
    let kind = Outcome::from_response(
        call::Response::decode(Some(client_event_id.clone()), &bytes)
            .ok_or(CodecError("Invalid event outcome"))?,
    );
    Ok(EventOutcome {
        client_event_id,
        kind,
    })
}

#[cfg(target_arch = "wasm32")]
fn write_outcome(w: &mut Writer, outcome: &EventOutcome) -> Result<()> {
    w.identifier(&outcome.client_event_id)?;
    let Outcome::Payload(bytes) = &outcome.kind else {
        return Err(CodecError("Expected an ABI reply"));
    };
    w.blob(bytes)
}

#[cfg(not(target_arch = "wasm32"))]
fn write_outcome(w: &mut Writer, outcome: &EventOutcome) -> Result<()> {
    w.identifier(&outcome.client_event_id)?;
    let opened = match &outcome.kind {
        Outcome::Opened(_, address) => Some(address.as_str()),
        _ => None,
    };
    w.blob(
        &outcome
            .kind
            .clone()
            .response()
            .encode_opened(opened)
            .ok_or(CodecError("Invalid event outcome"))?,
    )
}

#[cfg(not(target_arch = "wasm32"))]
impl Outcome {
    pub fn receipt(receipt: call::Outcome) -> Self {
        Self::Receipt(Box::new(receipt.into()))
    }

    pub fn rejected(reason: Reason) -> Self {
        Self::Rejected {
            reason: reason.into(),
        }
    }

    fn from_response(response: call::Response) -> Self {
        match response {
            call::Response::Settled(receipt) => Self::Receipt(Box::new(receipt)),
            call::Response::Rejected { reason } => Self::Rejected { reason },
            call::Response::Busy { retry_after_ms } => Self::Busy { retry_after_ms },
            call::Response::Unknown(kind) => Self::Unknown(kind),
        }
    }

    fn response(self) -> call::Response {
        let disposition = match self {
            Self::Opened(receipt, _) | Self::Receipt(receipt) => {
                return call::Response::Settled(*receipt);
            }
            Self::Rejected { reason } => return call::Response::Rejected { reason },
            Self::Busy { retry_after_ms } => return call::Response::Busy { retry_after_ms },
            Self::Unknown(kind) => return call::Response::Unknown(kind),
            Self::Committed { allocations } => Disposition::Committed {
                positions: call::Positions::default(),
                result: Shown::Value(call::Value::Bytes(allocations)),
                minted: vec![],
            },
            Self::Refused { reason } => Disposition::Refused { reason },
            Self::Fault => Disposition::Fault,
            Self::PlanChanged => Disposition::PlanChanged,
        };
        call::Response::Settled(call::Outcome {
            not_kept: vec![],
            observation: None,
            event: None,
            request: None,
            generation: 0,
            disposition,
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl FrameMessage {
    /// Records the complete replies and prediction summaries a decoder sees.
    /// Call after encoding to preserve ephemeral browser instructions on the wire.
    pub fn normalize_replies(&mut self) {
        if self.replies.is_empty() {
            self.replies = std::mem::take(&mut self.outcomes);
        }
        self.replies = std::mem::take(&mut self.replies)
            .into_iter()
            .map(|mut reply| {
                let mut response = reply.kind.response();
                if let call::Response::Settled(receipt) = &mut response {
                    receipt.event = Some(reply.client_event_id.clone());
                }
                reply.kind = Outcome::from_response(response);
                reply
            })
            .collect();
        self.outcomes = self.replies.iter().map(EventOutcome::summary).collect();
    }
}

fn distinct<T: Eq + Hash>(values: impl IntoIterator<Item = T>) -> Result<()> {
    let mut seen = HashSet::new();
    if values.into_iter().all(|value| seen.insert(value)) {
        Ok(())
    } else {
        Err(CodecError("Duplicate frame field"))
    }
}

fn positive<T: Default + PartialEq>(value: T) -> Result<T> {
    if value == T::default() {
        Err(CodecError("Invalid sequence or request number"))
    } else {
        Ok(value)
    }
}

fn event_time(ms: f64) -> Result<f64> {
    if ms.is_finite() && ms.is_sign_positive() {
        Ok(ms)
    } else {
        Err(CodecError("Invalid event creation time"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::Stated;

    fn plan_table(plans: &[(u8, &[u8])]) -> Vec<u8> {
        let mut table = (plans.len() as u32).to_le_bytes().to_vec();
        for (hash, bytes) in plans {
            table.extend([*hash; 32]);
            table.extend((bytes.len() as u32).to_le_bytes());
            table.extend(*bytes);
        }
        table
    }

    fn first_with_plans(plans: &[(u8, &[u8])], user: Option<u64>) -> Vec<u8> {
        let message = ServerMessage::First(FirstMessage {
            seq: 7,
            sub_id: 3,
            request_id: 9,
            positions: Positions { space: 5, user },
            dictionaries: Dictionaries {
                plans: plan_table(plans),
                identifiers: vec![1; 40],
                labels: vec![2; 5],
            },
            rows: vec![3; 6],
            support_rows: vec![4; 7],
            changes: Some(vec![5; 8]),
        });
        with_restore(message.encode().unwrap(), 11, 10).unwrap()
    }

    #[test]
    fn leaves_out_only_the_bytes_of_held_plans_that_the_message_carries() {
        for user in [None, Some(6)] {
            let whole = first_with_plans(&[(2, b"two"), (1, b"one"), (4, b"four")], user);
            // The page does not use the plans 3 and 9.
            let shorter = omit_held_plans(&whole, &[[1; 32], [2; 32], [3; 32], [9; 32]]).unwrap();
            assert_eq!(
                shorter,
                first_with_plans(&[(2, b""), (1, b""), (4, b"four")], user)
            );
            assert_eq!(
                ServerMessage::decode_restore(&shorter).unwrap().1,
                ServerMessage::decode_restore(&whole).unwrap().1
            );
        }
    }

    #[test]
    fn a_plan_that_the_message_does_not_carry_changes_nothing() {
        let whole = first_with_plans(&[(1, b"one")], None);
        assert_eq!(omit_held_plans(&whole, &[[3; 32]]), None);
        assert_eq!(omit_held_plans(&whole, &[]), None);
        assert_eq!(
            omit_held_plans(&first_with_plans(&[], None), &[[1; 32]]),
            None
        );
    }

    #[test]
    fn a_message_of_another_kind_stays_as_it_is() {
        let frame = ServerMessage::Frame(FrameMessage {
            seq: 7,
            dictionaries: Dictionaries {
                plans: plan_table(&[(1, b"one")]),
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(omit_held_plans(&frame.encode().unwrap(), &[[1; 32]]), None);
    }

    #[test]
    fn the_first_delivery_keeps_the_public_session_and_the_remaining_identifiers() {
        use crate::session::bind_first_session;

        let mut identifiers = 32u32.to_le_bytes().to_vec();
        identifiers.extend([3; 32]);
        identifiers.extend([4; 8]);
        for end in 0..36 {
            assert_eq!(bind_first_session(&mut identifiers[..end], &[9; 32]), None);
        }
        bind_first_session(&mut identifiers, &[9; 32]).unwrap();
        assert_eq!(&identifiers[4..36], &[9; 32]);
        assert_eq!(&identifiers[36..], &[4; 8]);
        identifiers[0] = 31;
        assert_eq!(bind_first_session(&mut identifiers, &[7; 32]), None);
        assert_eq!(&identifiers[4..36], &[9; 32]);
    }

    #[test]
    fn a_partial_first_delivery_is_never_shortened() {
        let whole = first_with_plans(&[(1, b"one")], Some(6));
        for end in 0..whole.len() {
            assert_eq!(omit_held_plans(&whole[..end], &[[1; 32]]), None);
        }
    }

    #[test]
    fn a_refusal_keeps_its_reason() {
        for (sub_id, reason) in [
            (0, Refusal::Refused),
            (0, Refusal::NotFound),
            (7, Refusal::NotFound),
            (0, Refusal::Unavailable),
            (7, Refusal::Unavailable),
            (7, Refusal::NotSupported),
            (7, Refusal::NoView),
        ] {
            let sent = ServerMessage::Refusal(RefusalMessage {
                seq: 1,
                sub_id,
                request_id: 3,
                reason,
            });
            let bytes = sent.encode().unwrap();
            assert_eq!(ServerMessage::decode(&bytes).unwrap(), sent);
        }
    }

    #[test]
    fn a_subscription_carries_the_values_of_its_tab() {
        let mut message = SubscribeMessage {
            sub_id: 1,
            request_id: 2,
            space: vec![1; 32],
            instance: vec![2; 32],
            view: 3,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: true,
            session_values: vec![],
        };
        let plain = ClientMessage::Subscribe(message.clone()).encode().unwrap();
        message.session_values = vec![7, 8, 9];
        let options = ReadOptions {
            rows: true,
            provenance: Some(Provenance {
                fields: vec![Stated::default()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let bytes = message.encode_scoped(&options, Some(4)).unwrap();
        // An older server skips the provenance of the values, which comes last.
        let end = [&[12, 17, 0, 0, 0][..], &[0; 12], &[1, 0, 0, 0, 0]].concat();
        assert!(bytes.ends_with(&end));
        let malformed = [&bytes[..bytes.len() - 1], &[255]].concat();
        assert!(ClientMessage::decode_scoped(&malformed).is_err());
        assert_eq!(
            ClientMessage::decode_scoped(&bytes).unwrap(),
            (ClientMessage::Subscribe(message.clone()), options, Some(4))
        );
        let subscribe = ClientMessage::Subscribe(message);
        let bytes = subscribe.encode().unwrap();
        assert_eq!(ClientMessage::decode(&bytes).unwrap(), subscribe);
        assert_eq!(
            RowMessage::decode(&bytes).unwrap(),
            Some(RowMessage::Client(subscribe))
        );
        // Without values the message is the one that an older server knows.
        // With them it has a single field more: a tag, a length and 3 bytes.
        assert_eq!(bytes.len(), plain.len() + 8);
        assert_eq!(bytes[bytes.len() - 8..], [10, 3, 0, 0, 0, 7, 8, 9]);
    }

    /// A subscription that leaves the view to the server.
    fn page_request() -> SubscribeMessage {
        SubscribeMessage {
            sub_id: 1,
            request_id: 2,
            space: vec![1; 32],
            instance: vec![2; 32],
            view: 0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        }
    }

    #[test]
    fn a_subscription_names_a_view_or_the_page() {
        let mut message = page_request();
        for choice in [Choice::Public, Choice::Private] {
            let options = ReadOptions {
                page: Some(choice),
                ..Default::default()
            };
            let subscribe = ClientMessage::Subscribe(message.clone());
            let bytes = message.encode_read(&options).unwrap();
            assert_eq!(
                ClientMessage::decode_scoped(&bytes).unwrap(),
                (subscribe, options.clone(), None)
            );
            message.view = 3;
            let bytes = message.encode_read(&options).unwrap();
            assert!(ClientMessage::decode_scoped(&bytes).is_err());
            message.view = 0;
        }
    }

    #[test]
    fn a_subscription_with_a_malformed_or_repeated_field_is_invalid() {
        type Fields<'a> = &'a [(u8, &'a [u8])];
        let plain = ClientMessage::Subscribe(page_request()).encode().unwrap();
        let cases: [(Fields, &str); 20] = [
            (&[(2, &[0; 7])], "Invalid generation"),
            (&[(2, &[0; 8]), (2, &[0; 8])], "Duplicate generation"),
            (&[(2, &[0; 8])], "Missing generation positions"),
            (&[(3, &[2])], "Invalid once flag"),
            (&[(3, &[1]), (3, &[1])], "Invalid once flag"),
            (&[(4, &[0; 3])], "Invalid projection"),
            (&[(4, &[0; 4]), (4, &[0; 4])], "Invalid projection"),
            (&[(4, &[1, 0, 0, 0])], "Invalid projection size"),
            (
                &[(4, &[2, 0, 0, 0, 7, 0, 0, 0, 7, 0, 0, 0])],
                "Duplicate frame field",
            ),
            (&[(6, &[0; 7])], "Invalid branch"),
            (&[(6, &[0; 8]), (6, &[0; 8])], "Duplicate branch"),
            (&[(9, &[0])], "Invalid row delivery flag"),
            (&[(9, &[1]), (9, &[1])], "Invalid row delivery flag"),
            (&[(10, &[])], "Invalid session values"),
            (&[(10, &[1]), (10, &[1])], "Invalid session values"),
            (&[(FIELD, &[0; 16])], "Provenance without session values"),
            (&[(11, &[])], "Invalid export name"),
            (&[(11, b"\x02[UI]")], "Invalid export name"),
            (&[(11, b"\x00name")], "Invalid export name"),
            (
                &[(11, b"\x00[UI]"), (11, b"\x01[UI]")],
                "Invalid export name",
            ),
        ];
        for (fields, reason) in cases {
            // The message ends with the number of its fields.
            let mut bytes = plain[..plain.len() - 4].to_vec();
            bytes.extend((fields.len() as u32).to_le_bytes());
            for (tag, value) in fields {
                bytes.push(*tag);
                bytes.extend((value.len() as u32).to_le_bytes());
                bytes.extend(*value);
            }
            let length = (bytes.len() - BODY_START) as u32;
            bytes[6..10].copy_from_slice(&length.to_le_bytes());
            assert_eq!(
                ClientMessage::decode_scoped(&bytes),
                Err(DecodeError::Invalid(CodecError(reason))),
                "{fields:?}"
            );
        }
    }

    #[test]
    fn frame_rejects_a_summary_that_disagrees_with_its_reply() {
        let reply = EventOutcome {
            client_event_id: vec![1],
            kind: Outcome::Rejected {
                reason: ReceivedReason::plain(ReasonClass::Label),
            },
        };
        let frame = FrameMessage {
            seq: 1,
            replies: vec![reply.clone()],
            ..Default::default()
        };
        let bytes = ServerMessage::Frame(frame).encode().unwrap();
        let (mut decoded, _) = FrameMessage::decode_batch(&bytes).unwrap();
        assert_eq!(decoded.outcomes, [reply.summary()]);
        assert_eq!(decoded.wire_events().unwrap(), [reply]);
        assert_eq!(
            ServerMessage::Frame(decoded.clone()).encode().unwrap(),
            bytes
        );
        decoded.outcomes[0].kind = Outcome::Fault;
        assert!(decoded.encode_batch(1, &[]).is_err());
    }
}
