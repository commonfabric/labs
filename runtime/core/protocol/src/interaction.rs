//! Key-indexed interactions. CRAB integers are little-endian, while the
//! CLIENT-112, CLIENT-113 and CLIENT-115 transcripts use big-endian counters.

use crate::{
    Error, Result,
    statement::FIELD,
    wire::{Reader, Writer},
};
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_identity as identity;
use commonfabric_core_kernel::trusted::interaction::{
    Digest, EventFields, Evidence, Hash, Review, Stamp,
};

pub use commonfabric_core_kernel::trusted::interaction::{ACT_LIFETIME_MS, Act, SignedAct};

fn read_act(r: &mut Reader<'_>) -> Result<Act> {
    Ok(Act {
        space: r.fixed()?,
        verb: r.u32()?,
        terms: read_blob(r)?,
    })
}

fn write_act(w: &mut Writer, act: &Act) -> Result<()> {
    w.bytes(&act.space)?;
    w.u32(act.verb)?;
    blob(w, &act.terms)
}

pub type Id = [u8; 16];
fn check(ok: bool) -> Result<()> {
    ok.then_some(()).ok_or(Error::Encoding)
}
/// Reads the optional fields at the end of a message and returns the statement
/// of an event, which is empty if there is none.
fn finish(mut r: Reader<'_>) -> Result<Vec<u8>> {
    let mut statement = Vec::new();
    for _ in 0..r.count(65536, 5)? {
        let tag = r.byte()?;
        check(!matches!(tag, 6 | 13))?;
        let size = r.u32()? as usize;
        let field = r.take(size)?;
        if tag == FIELD {
            check(statement.is_empty() && !field.is_empty())?;
            statement = field.to_vec();
        }
    }
    r.finish()?;
    Ok(statement)
}
fn short(r: &mut Reader<'_>) -> Result<u16> {
    Ok(u16::from_le_bytes(r.fixed()?))
}
fn blob(w: &mut Writer, x: &[u8]) -> Result<()> {
    w.len(x.len())?;
    w.bytes(x)
}
fn read_blob(r: &mut Reader<'_>) -> Result<Vec<u8>> {
    let n = r.u32()?;
    Ok(r.take(n as usize)?.to_vec())
}
fn option<const N: usize>(w: &mut Writer, v: Option<[u8; N]>) -> Result<()> {
    w.byte(v.is_some() as u8)?;
    if let Some(x) = v {
        w.bytes(&x)?
    }
    Ok(())
}
fn optional<const N: usize>(r: &mut Reader<'_>) -> Result<Option<[u8; N]>> {
    match r.byte()? {
        0 => Ok(None),
        1 => Ok(Some(r.fixed()?)),
        _ => Err(Error::Encoding),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    pub instance: Digest,
    pub handler: u32,
    pub owning_row: Option<Digest>,
}
impl Target {
    pub fn abi(&self) -> Result<Vec<u8>> {
        self.encode(false)
    }

    // The signed target distinguishes an export (2) from either form of
    // handler target (0 without an owning row, 1 with one).
    fn encode(&self, export: bool) -> Result<Vec<u8>> {
        let mut w = Writer::payload();
        w.bytes(&self.instance)?;
        w.u32(self.handler)?;
        if export {
            check(self.owning_row.is_none())?;
            w.byte(2)?;
        } else {
            option(&mut w, self.owning_row)?;
        }
        Ok(w.finish())
    }
    fn read(r: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            instance: r.fixed()?,
            handler: r.u32()?,
            owning_row: optional(r)?,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Opening {
    pub space_digest: Digest,
    pub plan_hash: Digest,
    pub target: Target,
    pub burst_id: Id,
    pub after_burst_id: Option<Id>,
    pub created_at_ms: u64,
}
impl Opening {
    pub fn initial_head(&self, anchor: Digest, hash: Hash) -> Result<Digest> {
        let mut w = Writer::payload();
        w.bytes(b"cf-burst-init-v2\0")?;
        w.bytes(&anchor)?;
        w.bytes(&self.space_digest)?;
        w.bytes(&self.plan_hash)?;
        w.bytes(&self.burst_id)?;
        option(&mut w, self.after_burst_id)?;
        w.bytes(&self.created_at_ms.to_be_bytes())?;
        w.bytes(&self.target.abi()?)?;
        Ok(hash(&w.finish()))
    }
}

pub fn step_head(head: Digest, seq: u32, step_bytes: &[u8], hash: Hash) -> Digest {
    hash(
        &[
            b"cf-step-v2\0".as_slice(),
            &head,
            &seq.to_be_bytes(),
            &hash(step_bytes),
        ]
        .concat(),
    )
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Micro {
    pub session_slot: u16,
    pub burst_slot: u16,
    pub burst_seq: u16,
    pub opening: Option<Opening>,
    pub step_bytes: Vec<u8>,
    pub mac: Id,
}

impl Micro {
    // A 24-bit byte count and an 8-bit extension count keep the complete
    // continuation envelope at 36 bytes. Each extension retains tag + u32 size.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut w = Writer::message(39);
        check(self.burst_seq != 0 && (self.burst_seq == 1) == self.opening.is_some())?;
        for x in [self.session_slot, self.burst_slot, self.burst_seq] {
            w.bytes(&x.to_le_bytes())?
        }
        if let Some(o) = &self.opening {
            check(o.after_burst_id != Some(o.burst_id))?;
            w.bytes(&o.space_digest)?;
            w.bytes(&o.plan_hash)?;
            w.bytes(&o.target.abi()?)?;
            w.bytes(&o.burst_id)?;
            option(&mut w, o.after_burst_id)?;
            w.u64(o.created_at_ms)?;
        }
        check((1..=0xffffff).contains(&self.step_bytes.len()))?;
        w.bytes(&(self.step_bytes.len() as u32).to_le_bytes()[..3])?;
        w.bytes(&self.step_bytes)?;
        w.bytes(&self.mac)?;
        w.byte(0)?;
        Ok(w.finish_fields())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let (kind, mut r) = Reader::message(bytes)?;
        check(kind == 39)?;
        let session_slot = short(&mut r)?;
        let burst_slot = short(&mut r)?;
        let burst_seq = short(&mut r)?;
        check(burst_seq > 0)?;
        let opening = if burst_seq == 1 {
            let o = Opening {
                space_digest: r.fixed()?,
                plan_hash: r.fixed()?,
                target: Target::read(&mut r)?,
                burst_id: r.fixed()?,
                after_burst_id: optional(&mut r)?,
                created_at_ms: r.u64()?,
            };
            check(o.after_burst_id != Some(o.burst_id))?;
            Some(o)
        } else {
            None
        };
        let [a, b, c] = r.fixed()?;
        let len = u32::from_le_bytes([a, b, c, 0]);
        check(len != 0)?;
        let step_bytes = r.take(len as usize)?.to_vec();
        let mac = r.fixed()?;
        for _ in 0..r.byte()? {
            check(!matches!(r.byte()?, 6 | 13))?;
            let n = r.u32()?;
            r.take(n as usize)?;
        }
        r.finish()?;
        Ok(Self {
            session_slot,
            burst_slot,
            burst_seq,
            opening,
            step_bytes,
            mac,
        })
    }

    /// Authenticates the complete envelope with the MAC field zeroed.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn authenticate(&mut self, key: &Digest) -> Result<()> {
        self.mac = [0; 16];
        self.mac = identity::mac128(key, &self.encode()?);
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn verified(bytes: &[u8], slot: u16, key: &Digest) -> Result<Self> {
        let frame = Self::decode(bytes)?;
        check(frame.session_slot == slot)?;
        let offset = frame.encode()?.len() - 17;
        let mut input = bytes.to_vec();
        input[offset..offset + 16].fill(0);
        let expected = identity::mac128(key, &input);
        check(
            frame
                .mac
                .iter()
                .zip(expected)
                .fold(0, |d, (a, b)| d | (a ^ b))
                == 0,
        )?;
        Ok(frame)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LiveBurst {
    pub burst_slot: u16,
    pub burst_id: Id,
    pub after_burst_id: Option<Id>,
    pub plan_hash: Digest,
    pub created_at_ms: u64,
    pub to_seq: u32,
    pub chain_head: Digest,
}
impl LiveBurst {
    fn write(&self, w: &mut Writer) -> Result<()> {
        check(self.to_seq != 0 && self.after_burst_id != Some(self.burst_id))?;
        w.bytes(&self.burst_slot.to_le_bytes())?;
        w.bytes(&self.burst_id)?;
        option(w, self.after_burst_id)?;
        w.bytes(&self.plan_hash)?;
        w.u64(self.created_at_ms)?;
        w.u32(self.to_seq)?;
        w.bytes(&self.chain_head)
    }
    fn read(r: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            burst_slot: short(r)?,
            burst_id: r.fixed()?,
            after_burst_id: optional(r)?,
            plan_hash: r.fixed()?,
            created_at_ms: r.u64()?,
            to_seq: r.u32()?,
            chain_head: r.fixed()?,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReplayBurst {
    pub burst_id: Id,
    pub after_burst_id: Option<Id>,
    pub target: Target,
    pub plan_hash: Digest,
    pub created_at_ms: u64,
    pub coalesced_argument: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SealedBurst {
    Live(LiveBurst),
    Replay(ReplayBurst),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Authority {
    Ordinary,
    /// A verb selected by export ID even when the caller mounted the instance.
    Export,
    Reviewed(Box<Review>),
    /// A confirmed verb without a membership act. Only recovery can use it here.
    SpaceConfirmation(u8),
    Space(Box<SignedAct>),
    Guest(Vec<u8>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Event {
    pub target: Target,
    pub plan_hash: Digest,
    pub after_burst_id: Option<Id>,
    pub sealed_burst: Option<SealedBurst>,
    pub arguments: Vec<u8>,
    pub dependencies: Vec<u8>,
    pub session_scope_values: Vec<u8>,
    pub authority: Authority,
    /// The encoded [`Statement`](crate::statement::Statement), or empty. The
    /// signature covers it.
    pub statement: Vec<u8>,
}

impl Event {
    /// A space verb has no branch, row, burst, or extra inputs.
    fn space_target(&self) -> bool {
        self.sealed_burst.is_none()
            && self.after_burst_id.is_none()
            && self.target.owning_row.is_none()
            && self.dependencies.is_empty()
            && self.session_scope_values.is_empty()
            && self.statement.is_empty()
    }

    fn ordering(&self, id: &[u8]) -> Result<Vec<u8>> {
        let mut w = Writer::payload();
        check(
            self.after_burst_id.as_ref().is_none_or(|x| x != id)
                && (self.after_burst_id.is_none()
                    || (id.len() == 16 && self.sealed_burst.is_none())),
        )?;
        option(&mut w, self.after_burst_id)?;
        match &self.sealed_burst {
            None => w.byte(0)?,
            Some(SealedBurst::Live(b)) => {
                check(id != b.burst_id)?;
                w.byte(1)?;
                b.write(&mut w)?
            }
            Some(SealedBurst::Replay(b)) => {
                check(id != b.burst_id && b.after_burst_id != Some(b.burst_id))?;
                w.byte(2)?;
                w.bytes(&b.burst_id)?;
                option(&mut w, b.after_burst_id)?;
                w.bytes(&b.target.abi()?)?;
                w.bytes(&b.plan_hash)?;
                w.u64(b.created_at_ms)?;
                blob(&mut w, &b.coalesced_argument)?;
            }
        }
        Ok(w.finish())
    }

    fn data(&self) -> Result<Vec<u8>> {
        let mut w = Writer::payload();
        for x in [
            &self.arguments,
            &self.dependencies,
            &self.session_scope_values,
        ] {
            blob(&mut w, x)?
        }
        Ok(w.finish())
    }

    /// What the signature covers of the values. An event without a statement
    /// has the signature that a server without the feature expects.
    fn signed_data(&self) -> Result<Vec<u8>> {
        let mut data = self.data()?;
        if !self.statement.is_empty() {
            let mut w = Writer::payload();
            blob(&mut w, &self.statement)?;
            data.extend(w.finish());
        }
        Ok(data)
    }

    fn read(r: &mut Reader<'_>) -> Result<Self> {
        let target = Target::read(r)?;
        let plan_hash = r.fixed()?;
        let after_burst_id = optional(r)?;
        let sealed_burst = match r.byte()? {
            0 => None,
            1 => Some(SealedBurst::Live(LiveBurst::read(r)?)),
            2 => Some(SealedBurst::Replay(ReplayBurst {
                burst_id: r.fixed()?,
                after_burst_id: optional(r)?,
                target: Target::read(r)?,
                plan_hash: r.fixed()?,
                created_at_ms: r.u64()?,
                coalesced_argument: read_blob(r)?,
            })),
            _ => return Err(Error::Encoding),
        };
        let arguments = read_blob(r)?;
        let dependencies = read_blob(r)?;
        let session_scope_values = read_blob(r)?;
        let authority = match r.byte()? {
            0 => Authority::Ordinary,
            tag @ (1 | 5) => Authority::Reviewed(Box::new(Review {
                template_hash: r.fixed()?,
                action_node: r.u32()?,
                path: read_blob(r)?,
                instance_handle: read_blob(r)?,
                row_handle: read_blob(r)?,
                rendered_positions: read_blob(r)?,
                render_seq: r.u64()?,
                snapshot_digest: r.fixed()?,
                discloses_digest: r.fixed()?,
                inputs_digest: r.fixed()?,
                acts: if tag == 5 {
                    let count = r.count(65536, 40)?;
                    check(count > 0)?;
                    (0..count).map(|_| read_act(r)).collect::<Result<_>>()?
                } else {
                    Vec::new()
                },
            })),
            2 => Authority::SpaceConfirmation(r.byte()?),
            6 => Authority::Space(Box::new(SignedAct {
                surface: r.byte()?,
                until_ms: r.u64()?,
                act: read_act(r)?,
            })),
            3 => Authority::Guest(read_blob(r)?),
            4 => Authority::Export,
            _ => return Err(Error::Encoding),
        };
        Ok(Self {
            target,
            plan_hash,
            after_burst_id,
            sealed_burst,
            arguments,
            dependencies,
            session_scope_values,
            authority,
            statement: vec![],
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Save {
    pub bundle: Vec<u8>,
    pub compile_options: Vec<u8>,
    pub expected_plan_hash: Option<Digest>,
    pub condition: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    Event(Box<Event>),
    Save(Save),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Invocation {
    pub branch: Option<u64>,
    pub client_event_id: Vec<u8>,
    pub event_seq: u64,
    pub created_at_ms: u64,
    pub action: Action,
}

impl ReplayBurst {
    pub fn recover(self, event_seq: u64) -> Invocation {
        Invocation {
            branch: None,
            client_event_id: self.burst_id.to_vec(),
            event_seq,
            created_at_ms: self.created_at_ms,
            action: Action::Event(Box::new(Event {
                target: self.target,
                plan_hash: self.plan_hash,
                after_burst_id: self.after_burst_id,
                sealed_burst: None,
                arguments: self.coalesced_argument,
                dependencies: vec![],
                session_scope_values: vec![],
                authority: Authority::Ordinary,
                statement: vec![],
            })),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Body {
    Seal { burst: LiveBurst, sealed_at_ms: u64 },
    Invoke(Invocation),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Signed {
    pub request_id: u32,
    pub session_slot: u16,
    /// Full SpaceId for an invocation, compact SPACE-1 digest for a seal.
    pub space: Vec<u8>,
    pub body: Body,
    pub signature: Vec<u8>,
}

impl Signed {
    fn unsigned(&self) -> Result<Writer> {
        let kind = match &self.body {
            Body::Seal { .. } => 40,
            Body::Invoke(i) => match i.action {
                Action::Event(_) => 41,
                Action::Save(_) => 42,
            },
        };
        let mut w = Writer::message(kind);
        w.u32(self.request_id)?;
        w.bytes(&self.session_slot.to_le_bytes())?;
        check(self.space.len() == if kind == 40 { 32 } else { 1952 })?;
        w.bytes(&self.space)?;
        match &self.body {
            Body::Seal {
                burst,
                sealed_at_ms,
            } => {
                burst.write(&mut w)?;
                w.u64(*sealed_at_ms)?
            }
            Body::Invoke(i) => {
                check(i.client_event_id.len() >= 16)?;
                option(&mut w, i.branch.map(u64::to_le_bytes))?;
                blob(&mut w, &i.client_event_id)?;
                w.u64(i.event_seq)?;
                w.u64(i.created_at_ms)?;
                match &i.action {
                    Action::Event(e) => {
                        check(
                            i.branch.is_none()
                                || (e.after_burst_id.is_none() && e.sealed_burst.is_none()),
                        )?;
                        w.bytes(&e.target.abi()?)?;
                        w.bytes(&e.plan_hash)?;
                        w.bytes(&e.ordering(&i.client_event_id)?)?;
                        w.bytes(&e.data()?)?;
                        match &e.authority {
                            Authority::Ordinary => w.byte(0)?,
                            Authority::Export => {
                                check(
                                    e.target.owning_row.is_none()
                                        && e.after_burst_id.is_none()
                                        && e.sealed_burst.is_none(),
                                )?;
                                w.byte(4)?;
                            }
                            Authority::Reviewed(r) => {
                                w.byte(if r.acts.is_empty() { 1 } else { 5 })?;
                                w.bytes(&r.template_hash)?;
                                w.u32(r.action_node)?;
                                for x in [
                                    &r.path,
                                    &r.instance_handle,
                                    &r.row_handle,
                                    &r.rendered_positions,
                                ] {
                                    blob(&mut w, x)?
                                }
                                w.u64(r.render_seq)?;
                                w.bytes(&r.snapshot_digest)?;
                                w.bytes(&r.discloses_digest)?;
                                w.bytes(&r.inputs_digest)?;
                                if !r.acts.is_empty() {
                                    check(r.acts.len() <= 65536)?;
                                    w.len(r.acts.len())?;
                                }
                                for act in &r.acts {
                                    write_act(&mut w, act)?;
                                }
                            }
                            Authority::SpaceConfirmation(surface) => {
                                check(
                                    e.space_target()
                                        && i.branch.is_none()
                                        && (1..=3).contains(surface),
                                )?;
                                w.byte(2)?;
                                w.byte(*surface)?;
                            }
                            Authority::Space(signed) => {
                                check(
                                    e.space_target()
                                        && i.branch.is_none()
                                        && (1..=3).contains(&signed.surface)
                                        && signed.act.verb == e.target.handler,
                                )?;
                                w.byte(6)?;
                                w.byte(signed.surface)?;
                                w.u64(signed.until_ms)?;
                                write_act(&mut w, &signed.act)?;
                            }
                            Authority::Guest(label) => {
                                w.byte(3)?;
                                blob(&mut w, label)?
                            }
                        }
                    }
                    Action::Save(s) => {
                        blob(&mut w, &s.bundle)?;
                        blob(&mut w, &s.compile_options)?;
                        option(&mut w, s.expected_plan_hash)?;
                        blob(&mut w, &s.condition)?;
                    }
                }
            }
        }
        Ok(w)
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        check(self.signature.len() == 3309)?;
        let mut w = self.unsigned()?;
        w.bytes(&self.signature)?;
        if let Body::Invoke(Invocation {
            action: Action::Event(event),
            ..
        }) = &self.body
            && !event.statement.is_empty()
        {
            return w.finish_message_with(FIELD, &event.statement);
        }
        w.finish_message()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let (kind, mut r) = Reader::message(bytes)?;
        let request_id = r.u32()?;
        let session_slot = short(&mut r)?;
        let space = r.take(if kind == 40 { 32 } else { 1952 })?.to_vec();
        let mut body = match kind {
            40 => Body::Seal {
                burst: LiveBurst::read(&mut r)?,
                sealed_at_ms: r.u64()?,
            },
            41 | 42 => {
                let branch = optional(&mut r)?.map(u64::from_le_bytes);
                let client_event_id = read_blob(&mut r)?;
                let event_seq = r.u64()?;
                let created_at_ms = r.u64()?;
                let action = if kind == 41 {
                    Action::Event(Box::new(Event::read(&mut r)?))
                } else {
                    Action::Save(Save {
                        bundle: read_blob(&mut r)?,
                        compile_options: read_blob(&mut r)?,
                        expected_plan_hash: optional(&mut r)?,
                        condition: read_blob(&mut r)?,
                    })
                };
                Body::Invoke(Invocation {
                    branch,
                    client_event_id,
                    event_seq,
                    created_at_ms,
                    action,
                })
            }
            _ => return Err(Error::Encoding),
        };
        let signature = r.take(3309)?.to_vec();
        let statement = finish(r)?;
        if let Body::Invoke(Invocation {
            action: Action::Event(event),
            ..
        }) = &mut body
        {
            event.statement = statement;
        }
        let message = Self {
            request_id,
            session_slot,
            space,
            body,
            signature,
        };
        message.unsigned()?;
        Ok(message)
    }

    /// A standalone seal takes its target from the authenticated burst slot.
    pub fn payload(
        &self,
        anchor: Digest,
        seal_target: Option<&Target>,
        hash: Hash,
    ) -> Result<Vec<u8>> {
        self.unsigned()?;
        match &self.body {
            Body::Seal {
                burst: b,
                sealed_at_ms,
            } => {
                let mut w = Writer::payload();
                w.bytes(b"cf-batch-sig-v2\0")?;
                w.bytes(&anchor)?;
                w.bytes(&self.space)?;
                w.bytes(&b.plan_hash)?;
                w.bytes(&seal_target.ok_or(Error::Encoding)?.abi()?)?;
                w.bytes(&b.burst_id)?;
                option(&mut w, b.after_burst_id)?;
                w.bytes(&b.created_at_ms.to_be_bytes())?;
                w.bytes(&b.to_seq.to_be_bytes())?;
                w.bytes(&b.chain_head)?;
                w.bytes(&sealed_at_ms.to_be_bytes())?;
                Ok(w.finish())
            }
            Body::Invoke(i) => {
                let stamp = Stamp {
                    anchor,
                    space_digest: hash(&[b"cf-space-id-v2\0".as_slice(), &self.space].concat()),
                    client_event_id: &i.client_event_id,
                    event_seq: i.event_seq,
                    created_at_ms: i.created_at_ms,
                };
                let mut w = Writer::payload();
                option(&mut w, i.branch.map(u64::to_le_bytes))?;
                let branch = w.finish();
                match &i.action {
                    Action::Event(e) => {
                        let kind = match &e.authority {
                            Authority::Ordinary | Authority::Export => Evidence::Ordinary,
                            Authority::Reviewed(r) => Evidence::Reviewed(r),
                            Authority::Guest(label) => Evidence::Guest(label),
                            Authority::SpaceConfirmation(surface) => {
                                return stamp
                                    .space_confirmation(
                                        e.target.handler,
                                        hash(&e.arguments),
                                        *surface,
                                    )
                                    .ok_or(Error::Encoding);
                            }
                            Authority::Space(signed) => {
                                return stamp
                                    .space_gesture(signed, hash(&e.arguments))
                                    .ok_or(Error::Encoding);
                            }
                        };
                        Ok(stamp.event(
                            EventFields {
                                branch: &branch,
                                target: &e
                                    .target
                                    .encode(matches!(e.authority, Authority::Export))?,
                                plan_hash: e.plan_hash,
                                ordering_and_seal: &e.ordering(&i.client_event_id)?,
                                data_digest: hash(&e.signed_data()?),
                            },
                            kind,
                        ))
                    }
                    Action::Save(s) => {
                        let mut w = Writer::payload();
                        blob(&mut w, &s.bundle)?;
                        blob(&mut w, &s.compile_options)?;
                        let mut c = Writer::payload();
                        option(&mut c, s.expected_plan_hash)?;
                        blob(&mut c, &s.condition)?;
                        Ok(stamp.save(&branch, hash(&w.finish()), &c.finish()))
                    }
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn verify(
        &self,
        verifier: &commonfabric_core_kernel::trusted::interaction::Verifier,
        key: &identity::PublicKey,
        space_instance: Digest,
        space_plan: Digest,
        seal_target: Option<&Target>,
    ) -> Result<()> {
        if let Body::Invoke(Invocation {
            action: Action::Event(e),
            ..
        }) = &self.body
        {
            let reserved = e.target.instance == space_instance;
            check(!reserved || e.sealed_burst.is_none())?;
            if matches!(e.authority, Authority::SpaceConfirmation(_)) {
                check(
                    reserved
                        && e.plan_hash == space_plan
                        && e.target.handler == crate::admin::SpaceVerbId::Recover as u32,
                )?;
            }
            if let Authority::Space(signed) = &e.authority {
                let id = self
                    .space
                    .as_slice()
                    .try_into()
                    .map_err(|_| Error::Encoding)?;
                check(
                    reserved
                        && e.plan_hash == space_plan
                        && signed.act.space == identity::did_from_public_key(id).digest()
                        && signed.act.verb == e.target.handler,
                )?;
            }
        }
        let payload = self.payload(verifier.anchor, seal_target, identity::sha256)?;
        check(
            verifier.verify(self.session_slot, &payload, &self.signature, |msg, sig| {
                identity::verify_indexed(key, verifier.slot, self.session_slot, msg, sig).is_ok()
            }),
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    ExpiredBurst(Id),
    StaleRender,
    BudgetBatchPair(u64),
    /// The number of a reason that this build does not know. It is only read.
    Unknown(u8),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Failure {
    pub session: u32,
    pub seq: u64,
    pub request_id: u32,
    pub client_event_id: Vec<u8>,
    pub reason: Reason,
}

impl Failure {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut w = Writer::message(43);
        check(self.seq > 0)?;
        w.u64(self.seq)?;
        w.u32(self.request_id)?;
        check(self.client_event_id.len() >= 16)?;
        blob(&mut w, &self.client_event_id)?;
        match self.reason {
            Reason::ExpiredBurst(id) => {
                w.byte(1)?;
                w.bytes(&id)?
            }
            Reason::StaleRender => w.byte(2)?,
            Reason::BudgetBatchPair(bound) => {
                w.byte(3)?;
                w.u64(bound)?
            }
            Reason::Unknown(_) => return Err(Error::Encoding),
        }
        if self.session == 0 {
            return w.finish_message();
        }
        w.u32(1)?;
        w.byte(13)?;
        w.u32(4)?;
        w.u32(self.session)?;
        Ok(w.finish_fields())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let (k, mut r) = Reader::message(bytes)?;
        check(k == 43)?;
        let seq = r.u64()?;
        check(seq > 0)?;
        let request_id = r.u32()?;
        let client_event_id = read_blob(&mut r)?;
        check(client_event_id.len() >= 16)?;
        let reason = match r.byte()? {
            1 => Reason::ExpiredBurst(r.fixed()?),
            2 => Reason::StaleRender,
            3 => Reason::BudgetBatchPair(r.u64()?),
            number => Reason::Unknown(number),
        };
        let mut session = 0;
        for _ in 0..r.count(65536, 5)? {
            let tag = r.byte()?;
            let len = r.u32()?;
            match tag {
                13 => {
                    check(session == 0 && len == 4)?;
                    session = r.u32()?;
                    check(session > 0)?;
                }
                6 => return Err(Error::Encoding),
                _ => {
                    r.take(len as usize)?;
                }
            }
        }
        r.finish()?;
        Ok(Self {
            session,
            seq,
            request_id,
            client_event_id,
            reason,
        })
    }
}

/// CONN-26 extension of an open or welcome. The caller checks the anchor
/// against the handshake and the slot against connection order.
#[derive(Clone, Eq, PartialEq)]
pub struct Session {
    pub session_slot: u16,
    pub session_anchor: Digest,
    pub welcome: Option<Limits>,
}

#[derive(Clone, Eq, PartialEq)]
pub struct Limits {
    pub micro_mac_key: Digest,
    pub seal_age_ms: u32,
    pub max_unsealed_frames: u32,
    pub max_unsealed_bytes: u32,
    pub seal_deadline_ms: u32,
    pub render_validity_ms: u64,
}

#[cfg(feature = "tooling")]
impl Session {
    pub fn attach(&self, control: &[u8]) -> Result<Vec<u8>> {
        let (kind, mut r) = Reader::message(control)?;
        check(kind == if self.welcome.is_some() { 15 } else { 14 })?;
        let count = r.u32()?;
        let mut w = Writer::message(kind);
        w.u32(count.checked_add(1).ok_or(Error::Limit)?)?;
        w.bytes(r.rest())?;
        w.byte(14)?;
        let mut value = Writer::payload();
        value.bytes(&self.session_slot.to_le_bytes())?;
        value.bytes(&self.session_anchor)?;
        if let Some(l) = &self.welcome {
            value.bytes(&l.micro_mac_key)?;
            for x in [
                l.seal_age_ms,
                l.max_unsealed_frames,
                l.max_unsealed_bytes,
                l.seal_deadline_ms,
            ] {
                value.u32(x)?
            }
        }
        if let Some(l) = &self.welcome {
            value.u64(l.render_validity_ms)?;
        }
        blob(&mut w, &value.finish())?;
        let bytes = w.finish_fields();
        Self::decode(&bytes)?;
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        crate::session::Control::decode(bytes).ok_or(Error::Encoding)?;
        let (k, r) = Reader::message(bytes)?;
        check(matches!(k, 14 | 15))?;
        let fields = r.optional_fields::<14>()?;
        let mut v = Reader::payload(fields[13].ok_or(Error::Encoding)?);
        let session_slot = short(&mut v)?;
        let session_anchor = v.fixed()?;
        let welcome = if k == 15 {
            let l = Limits {
                micro_mac_key: v.fixed()?,
                seal_age_ms: v.u32()?,
                max_unsealed_frames: v.u32()?,
                max_unsealed_bytes: v.u32()?,
                seal_deadline_ms: v.u32()?,
                render_validity_ms: v.u64()?,
            };
            check(
                l.seal_age_ms > 0
                    && (1..=65535).contains(&l.max_unsealed_frames)
                    && l.max_unsealed_bytes > 0
                    && l.seal_deadline_ms >= l.seal_age_ms,
            )?;
            Some(l)
        } else {
            None
        };
        v.finish()?;
        Ok(Self {
            session_slot,
            session_anchor,
            welcome,
        })
    }
}
