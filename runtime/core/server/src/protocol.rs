//! The CRAB v1 session envelope. Core payloads are opaque byte strings.

mod wire;

use std::{collections::HashSet, error::Error, fmt, hash::Hash};

use wire::{Reader, Result, Writer};

/// Largest CRAB message accepted by either peer.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024 + 64;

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
    if kind != 3 {
        r.list(|r| {
            let _tag = r.u8()?;
            r.blob()?;
            Ok(())
        })?;
    }
    r.end()?;
    Ok(message)
}

/// Durable positions for a space and the viewer's optional user partition.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Positions {
    pub space: u64,
    pub user: Option<u64>,
}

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
    pub handler: u32,
    pub created_at_ms: f64,
    pub owning_row: Option<Vec<u8>>,
    pub arguments: Vec<u8>,
    pub session_values: Vec<u8>,
    pub dependencies: Vec<Identifier>,
    pub evidence: Option<Vec<u8>>,
}

const EVENT_PLAN: u8 = 1;

// The queue carries the core's opaque argument packet. Reserve a count
// outside the argument limit and distinct from the routed target marker.
const VERSIONED: [u8; 4] = (u32::MAX - 1).to_le_bytes();

impl EventMessage {
    /// Returns the client's executable version and the original core arguments.
    pub fn invocation(&self) -> (Option<[u8; 32]>, &[u8]) {
        if let Some(packet) = self.arguments.strip_prefix(&VERSIONED)
            && let Some((plan, args)) = packet.split_first_chunk::<32>()
        {
            return (Some(*plan), args);
        }
        (None, &self.arguments)
    }

    /// Attaches the version of the plan that supplied the event binding.
    pub fn with_plan(mut self, plan: [u8; 32]) -> Self {
        self.arguments = [VERSIONED.as_slice(), &plan, self.invocation().1].concat();
        self
    }
}

/// The result of an event, identified by the client retry key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EventOutcome {
    pub client_event_id: Identifier,
    pub kind: Outcome,
}

/// The event outcome variants carried by a frame.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Committed { allocations: Vec<u8> },
    Refused { reason: Text },
    Fault,
    Busy { retry_after_ms: u32 },
    PlanChanged,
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

/// A session's deltas and event outcomes released together after a commit.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FrameMessage {
    pub seq: u64,
    pub dictionaries: Dictionaries,
    pub deltas: Vec<SubscriptionDelta>,
    pub outcomes: Vec<EventOutcome>,
}

/// A refusal correlated to a particular subscription request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefusalMessage {
    pub seq: u64,
    pub sub_id: u32,
    pub request_id: u32,
    pub reason: Refusal,
}

/// The refusal variants available for a subscription request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Refused,
    Busy { retry_after_ms: u32 },
}

/// A display-only text update to an opaque hole reference.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StreamMessage {
    pub seq: u64,
    pub sub_id: u32,
    pub hole: Vec<u8>,
    pub text: Text,
}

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

impl ClientMessage {
    /// Encodes a complete client message.
    pub fn encode(&self) -> Result<Vec<u8>> {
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
                w.kind(0)?;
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
                w.kind(2)?;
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
                let (plan, arguments) = m.invocation();
                w.blob(arguments)?;
                w.blob(&m.session_values)?;
                distinct(m.dependencies.iter())?;
                w.list(&m.dependencies, |w, id| w.identifier(id))?;
                w.optional(m.evidence.as_deref(), Writer::blob)?;
                if let Some(plan) = plan {
                    w.u32(1)?;
                    w.u8(EVENT_PLAN)?;
                    w.blob(&plan)?;
                    return w.finish_fields();
                }
            }
        }
        w.finish_message()
    }

    /// Decodes one client message or signals an opaque kind to skip.
    pub fn decode(bytes: &[u8]) -> std::result::Result<Self, DecodeError> {
        decode(bytes, read_client)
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
                distinct(m.outcomes.iter().map(|outcome| &outcome.client_event_id))?;
                w.list(&m.outcomes, write_outcome)?;
            }
            Self::Refusal(m) => {
                w.kind(6)?;
                w.u64(positive(m.seq)?)?;
                w.u32(m.sub_id)?;
                w.u32(positive(m.request_id)?)?;
                w.bool(matches!(m.reason, Refusal::Busy { .. }))?;
                if let Refusal::Busy { retry_after_ms } = m.reason {
                    w.u32(retry_after_ms)?;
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

    /// Decodes one server message or signals an opaque kind to skip.
    pub fn decode(bytes: &[u8]) -> std::result::Result<Self, DecodeError> {
        decode(bytes, read_server)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn set_sequence(&mut self, seq: u64) {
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
        match decode(bytes, |r, kind| match kind {
            0..=3 | 12 => read_client(r, kind).map(Self::Client),
            _ => read_server(r, kind).map(Self::Server),
        }) {
            Ok(message) => Ok(Some(message)),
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

fn read_client(r: &mut Reader<'_>, tag: u8) -> Result<ClientMessage> {
    Ok(match tag {
        12 => ClientMessage::DesignateRoot {
            client_event_id: r.identifier()?,
            space: r.identifier()?,
            instance: r.optional(Reader::identifier)?,
        },
        0 => ClientMessage::Subscribe(SubscribeMessage {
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
        }),
        1 => ClientMessage::Window(WindowMessage {
            sub_id: r.u32()?,
            request_id: positive(r.u32()?)?,
            window: read_window(r)?,
        }),
        2 => ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: r.u32()? }),
        3 => {
            let event = EventMessage {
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
            };
            distinct(event.dependencies.iter())?;
            if event.arguments.starts_with(&VERSIONED) {
                return Err(CodecError("Invalid argument count"));
            }
            let mut plan = None;
            for (tag, bytes) in r.list(|r| Ok((r.u8()?, r.blob()?)))? {
                if tag == EVENT_PLAN {
                    if plan.is_some() {
                        return Err(CodecError("Duplicate event plan"));
                    }
                    plan = Some(
                        bytes
                            .try_into()
                            .map_err(|_| CodecError("Invalid event plan"))?,
                    );
                }
            }
            ClientMessage::Event(match plan {
                Some(plan) => event.with_plan(plan),
                None => event,
            })
        }
        4..=7 | 10..=11 => return Err(CodecError("Expected a client message")),
        _ => return Err(CodecError("Expected a view message")),
    })
}

fn read_server(r: &mut Reader<'_>, tag: u8) -> Result<ServerMessage> {
    Ok(match tag {
        4 => ServerMessage::First(FirstMessage {
            seq: positive(r.u64()?)?,
            sub_id: r.u32()?,
            request_id: positive(r.u32()?)?,
            positions: read_positions(r)?,
            dictionaries: read_dictionaries(r)?,
            rows: r.blob()?,
            support_rows: r.blob()?,
            changes: r.optional(Reader::blob)?,
        }),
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
                outcomes: r.list(read_outcome)?,
            };
            distinct(frame.deltas.iter().map(|delta| delta.sub_id))?;
            distinct(
                frame
                    .outcomes
                    .iter()
                    .map(|outcome| &outcome.client_event_id),
            )?;
            ServerMessage::Frame(frame)
        }
        6 => ServerMessage::Refusal(RefusalMessage {
            seq: positive(r.u64()?)?,
            sub_id: r.u32()?,
            request_id: positive(r.u32()?)?,
            reason: if r.bool()? {
                Refusal::Busy {
                    retry_after_ms: r.u32()?,
                }
            } else {
                Refusal::Refused
            },
        }),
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

fn read_outcome(r: &mut Reader<'_>) -> Result<EventOutcome> {
    let client_event_id = r.identifier()?;
    let kind = match r.u8()? {
        0 => Outcome::Committed {
            allocations: r.blob()?,
        },
        1 => Outcome::Refused { reason: r.text()? },
        2 => Outcome::Fault,
        3 => Outcome::Busy {
            retry_after_ms: r.u32()?,
        },
        4 => Outcome::PlanChanged,
        _ => return Err(CodecError("Invalid event outcome tag")),
    };
    Ok(EventOutcome {
        client_event_id,
        kind,
    })
}

fn write_outcome(w: &mut Writer, outcome: &EventOutcome) -> Result<()> {
    w.identifier(&outcome.client_event_id)?;
    match &outcome.kind {
        Outcome::Committed { allocations } => {
            w.u8(0)?;
            w.blob(allocations)
        }
        Outcome::Refused { reason } => {
            w.u8(1)?;
            w.text(reason)
        }
        Outcome::Fault => w.u8(2),
        Outcome::Busy { retry_after_ms } => {
            w.u8(3)?;
            w.u32(*retry_after_ms)
        }
        Outcome::PlanChanged => w.u8(4),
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
