//! The `cf-peer/1` messages (XSPACE-18). A consumer server reads exports of a
//! space on a source server, on behalf of one viewer.
//!
//! One stream carries one viewer's reads of one space. The consumer sends
//! [`Request`]s, starting with [`Request::Open`], and the source sends
//! [`Reply`]s. No message writes.
//!
//! Each message is one CRAB envelope whose body is a list of tagged fields.
//! Tags ascend and occur once, so a message has one encoding. A reader must
//! understand every tag below [`FIRST_ADVISORY_TAG`], and refuses the message
//! otherwise. It keeps the fields above that in [`Framed::extensions`] and
//! writes them back unchanged.

use crate::{Error, Result, browser::views::field_value, wire};
use commonfabric_core_exec::client::views::Field;
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{PlanHash, PlanTable, RelationId},
};
use commonfabric_core_kernel::{Atom, Label, UNKNOWN_LABEL_BYTES};
use commonfabric_core_protocol::payload::{self, evidence};
use std::collections::{BTreeMap, BTreeSet};
use wire::{Reader, Writer};

/// The protocol a peer connection negotiates.
pub const ALPN: &[u8] = b"cf-peer/1";

/// Limits one encoded [`Reply::Image`], including its envelope.
pub const MAX_IMAGE_BYTES: usize = 256 * 1024;

/// Limits one encoded [`Request`], including its envelope.
pub const MAX_REQUEST_BYTES: usize = 128 * 1024;

/// Limits the spaces a derivation may cross on its way to a source
/// (XSPACE-59).
pub const MAX_VISITED_SPACES: usize = 16;

/// Limits the exports one watch may name.
pub const MAX_WATCHED_EXPORTS: usize = 256;

/// Limits the UTF-8 length of one export name.
pub const MAX_EXPORT_NAME_BYTES: usize = 256;

/// Limits the encoded arguments of one parameterized export.
pub const MAX_ARGUMENT_BYTES: usize = 65_536;

/// The first tag a reader may carry without understanding it.
pub const FIRST_ADVISORY_TAG: u8 = 128;

/// The advisory field of a [`Watch`] with its open levels.
const OPEN_LEVELS: u8 = FIRST_ADVISORY_TAG;

const MAX_FIELDS: usize = 256;
const MAX_AUTHORITY_BYTES: usize = 1024;

const OPEN: u8 = 96;
const WATCH: u8 = 97;
const RENEW: u8 = 98;
const UNWATCH: u8 = 99;
const PLAN: u8 = 100;
const IMAGE: u8 = 112;
const PLAN_DATA: u8 = 113;
const RENEWED: u8 = 114;
const REFUSED: u8 = 115;
const ENDED: u8 = 116;

/// Fields a reader does not know, by tag.
pub type Extensions = BTreeMap<u8, Vec<u8>>;

/// A message with the advisory fields it arrived with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Framed<M> {
    pub message: M,
    pub extensions: Extensions,
}

/// The binding of a routed session to the key that opened it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Binding {
    pub slot: u16,
    pub anchor: [u8; 32],
    pub render_validity_ms: u64,
    pub public_key: Vec<u8>,
}

/// The evidence a router gave the consumer server for the viewer's session.
/// The source verifies all of it again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForwardedSession {
    pub principal: [u8; 32],
    pub binding: Binding,
    /// The client's signature over its `open`, which names the server and
    /// the authority it opened on.
    pub binding_proof: Vec<u8>,
    /// The session's delegation material as the router encoded it.
    pub delegation: Option<Vec<u8>>,
    /// The authority the session opened at.
    pub authority: String,
}

/// A viewer's own short-lived permission for one server to read one space.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignedReadProof {
    pub consumer_server: [u8; 32],
    pub source_authority: String,
    pub source_space: [u8; 32],
    pub not_before_ms: u64,
    pub expires_ms: u64,
    pub nonce: [u8; 16],
    pub public_key: Vec<u8>,
    /// Delegation links from the represented principal to the signer.
    pub chain: Vec<Vec<u8>>,
    pub signature: Vec<u8>,
}

/// What shows a source who the viewer is (XSPACE-17).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ViewerEvidence {
    ForwardedSession(Box<ForwardedSession>),
    SignedReadProof(Box<SignedReadProof>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Open {
    pub space: [u8; 32],
    pub expected_epoch: u64,
    pub viewer_evidence: ViewerEvidence,
    /// The spaces the derivation already crossed, from its first consumer.
    pub visited_path: Vec<[u8; 32]>,
}

/// One position of a source. A generation starts a separate history, and an
/// epoch identifies the server's tenure over the space.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cut {
    pub epoch: u64,
    pub generation: u64,
    pub position: u64,
}

/// The arguments of a parameterized export.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueryArguments {
    /// The content hash of `encoded`. It distinguishes images of one export.
    pub hash: [u8; 32],
    pub encoded: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Watch {
    pub watch_id: u64,
    pub instance: [u8; 32],
    pub export_names: BTreeSet<String>,
    /// The newest image the consumer holds. The source may ignore it, because
    /// an image also depends on the viewer and on deeper sources.
    pub last_cut: Option<Cut>,
    pub arguments: Option<QueryArguments>,
    /// How many levels the derivation has open above the instance (XSPACE-59).
    /// A source that does not know this field counts the spaces it crossed.
    pub open_levels: Option<u8>,
}

/// A message from the consumer to the source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Request {
    Open(Open),
    Watch(Watch),
    Renew { seq: u64 },
    Unwatch { watch_id: u64 },
    Plan { plan_hash: PlanHash },
}

/// The viewer's role in the source as this protocol states it. It has no
/// value for a role that writes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadRole {
    Reader,
}

/// Why a watched export has no field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pending {
    /// The instance reads another space that has not supplied its value yet.
    /// A new image follows once it has.
    Waiting,
    /// The instance has no such export, the viewer may not read it, or its
    /// value cannot leave the source.
    Unavailable,
    /// The instance inherits it from another plan than the image's, or through
    /// inputs whose label the image's audience does not have. A watch of its
    /// own reads it.
    Separate,
}

/// The position of a deeper source that an image reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceCut {
    pub generation: u64,
    pub position: u64,
}

/// What one viewer may read of the watched exports at one cut. Each image
/// replaces the watch's previous one. Labels are canonical (XSPACE-40).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Image {
    pub watch_id: u64,
    pub cut: Cut,
    pub provider_plan_hash: PlanHash,
    pub role: ReadRole,
    pub audience_label: Label,
    pub existence_label: Label,
    pub fields: BTreeMap<String, Field>,
    pub pending: BTreeMap<String, Pending>,
    /// The deeper sources read, by space.
    pub sources: BTreeMap<[u8; 32], SourceCut>,
    /// The most instances that the derivation has open below the watched one.
    pub height: u8,
}

/// Why a source ended a stream it might serve again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EndReason {
    /// Another server is taking over the space.
    Moving,
    /// The space is closed and has to be woken.
    Parking,
    /// The source server is stopping, or cannot read the space now.
    Closing,
    /// The viewer's evidence expired or was revoked.
    EvidenceExpired,
    /// An image exceeded [`MAX_IMAGE_BYTES`], or the stream another limit.
    OverBudget,
    /// The source serves the space at another epoch.
    EpochMismatch { current_epoch: Option<u64> },
}

/// A message from the source to the consumer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reply {
    Image(Box<Image>),
    /// The canonical executable whose content hash is `plan_hash`.
    PlanData {
        plan_hash: PlanHash,
        bytes: Vec<u8>,
    },
    /// Every watch on the stream is current to `cut`. The source sent each
    /// change and revocation up to there first. It does not send an image
    /// again when only the cut moved.
    Renewed {
        seq: u64,
        cut: Cut,
    },
    /// The one refusal (ADDR-15). It does not say whether the space or the
    /// instance exists. Without a watch it ends the stream.
    Refused {
        watch_id: Option<u64>,
    },
    Ended {
        reason: EndReason,
    },
}

/// The messages of one direction.
pub trait Message: Sized {
    #[doc(hidden)]
    fn kind(&self) -> u8;

    #[doc(hidden)]
    fn write(&self, out: &mut Fields) -> Result<()>;

    #[doc(hidden)]
    fn read(kind: u8, fields: &mut Tagged<'_>) -> Result<Self>;

    /// The encoded size allowed for `kind`.
    #[doc(hidden)]
    fn limit(kind: u8) -> usize;
}

impl<M: Message> Framed<M> {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut fields = Fields::default();
        self.message.write(&mut fields)?;
        for (&tag, bytes) in &self.extensions {
            if tag < FIRST_ADVISORY_TAG {
                return Err(Error::Encoding);
            }
            fields.0.insert(tag, bytes.clone());
        }
        let kind = self.message.kind();
        let mut out = Writer::message(kind);
        fields.finish(&mut out)?;
        let bytes = out.finish_fields();
        if bytes.len() > M::limit(kind) {
            return Err(Error::Limit);
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let (kind, body) = Reader::message(bytes)?;
        if bytes.len() > M::limit(kind) {
            return Err(Error::Limit);
        }
        let mut fields = Tagged::read(body)?;
        let message = M::read(kind, &mut fields)?;
        Ok(Self {
            message,
            extensions: fields.advisory()?,
        })
    }
}

impl<M> From<M> for Framed<M> {
    fn from(message: M) -> Self {
        Self {
            message,
            extensions: Extensions::new(),
        }
    }
}

/// The fields of a message being written.
#[doc(hidden)]
#[derive(Default)]
pub struct Fields(BTreeMap<u8, Vec<u8>>);

impl Fields {
    fn put(&mut self, tag: u8, write: impl FnOnce(&mut Writer) -> Result<()>) -> Result<()> {
        let mut out = Writer::payload();
        write(&mut out)?;
        self.0.insert(tag, out.finish());
        Ok(())
    }

    fn put_some<T>(
        &mut self,
        tag: u8,
        value: Option<&T>,
        write: impl FnOnce(&mut Writer, &T) -> Result<()>,
    ) -> Result<()> {
        value.map_or(Ok(()), |value| self.put(tag, |out| write(out, value)))
    }

    fn finish(self, out: &mut Writer) -> Result<()> {
        out.len(self.0.len())?;
        for (tag, bytes) in self.0 {
            out.byte(tag)?;
            payload::blob_out(out, &bytes)?;
        }
        Ok(())
    }
}

/// The fields of a message being read.
#[doc(hidden)]
pub struct Tagged<'a>(BTreeMap<u8, &'a [u8]>);

impl<'a> Tagged<'a> {
    fn read(mut body: Reader<'a>) -> Result<Self> {
        let mut fields = BTreeMap::new();
        for _ in 0..body.count(MAX_FIELDS, 5)? {
            let tag = body.byte()?;
            if fields
                .last_key_value()
                .is_some_and(|(&last, _)| last >= tag)
            {
                return Err(Error::Encoding);
            }
            fields.insert(tag, payload::blob(&mut body)?);
        }
        body.finish()?;
        Ok(Self(fields))
    }

    fn maybe<T>(
        &mut self,
        tag: u8,
        read: impl FnOnce(&mut Reader<'a>) -> Result<T>,
    ) -> Result<Option<T>> {
        let Some(bytes) = self.0.remove(&tag) else {
            return Ok(None);
        };
        let mut input = Reader::payload(bytes);
        let value = read(&mut input)?;
        input.finish()?;
        Ok(Some(value))
    }

    fn take<T>(&mut self, tag: u8, read: impl FnOnce(&mut Reader<'a>) -> Result<T>) -> Result<T> {
        self.maybe(tag, read)?.ok_or(Error::Encoding)
    }

    fn advisory(self) -> Result<Extensions> {
        if self.0.keys().any(|&tag| tag < FIRST_ADVISORY_TAG) {
            return Err(Error::Encoding);
        }
        Ok(self
            .0
            .into_iter()
            .map(|(tag, bytes)| (tag, bytes.to_vec()))
            .collect())
    }

    /// Evidence is signed or verified whole, so it carries no advisory field.
    fn finish(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Encoding)
        }
    }
}

fn fixed<const N: usize>(input: &mut Reader<'_>) -> Result<[u8; N]> {
    input.fixed()
}

fn number(input: &mut Reader<'_>) -> Result<u64> {
    input.u64()
}

fn rest(input: &mut Reader<'_>) -> Result<Vec<u8>> {
    Ok(input.take(input.remaining().len())?.to_vec())
}

fn text(input: &mut Reader<'_>, max: usize) -> Result<String> {
    let len = input.count(max, 1)?;
    let text = std::str::from_utf8(input.take(len)?).map_err(|_| Error::Encoding)?;
    if text.is_empty() {
        return Err(Error::Encoding);
    }
    Ok(text.to_owned())
}

fn text_out(out: &mut Writer, text: &str, max: usize) -> Result<()> {
    if text.is_empty() {
        return Err(Error::Encoding);
    }
    if text.len() > max {
        return Err(Error::Limit);
    }
    payload::blob_out(out, text.as_bytes())
}

/// Reads entries whose keys strictly ascend, so each table has one encoding.
fn ascending<K: Ord, V>(
    input: &mut Reader<'_>,
    max: usize,
    mut entry: impl FnMut(&mut Reader<'_>) -> Result<(K, V)>,
) -> Result<BTreeMap<K, V>> {
    let mut entries = BTreeMap::new();
    for _ in 0..input.count(max, 1)? {
        let (key, value) = entry(input)?;
        if entries
            .last_key_value()
            .is_some_and(|(last, _)| *last >= key)
        {
            return Err(Error::Encoding);
        }
        entries.insert(key, value);
    }
    Ok(entries)
}

fn export_name(input: &mut Reader<'_>) -> Result<String> {
    text(input, MAX_EXPORT_NAME_BYTES)
}

fn count_out(out: &mut Writer, count: usize, max: usize) -> Result<()> {
    if count > max {
        return Err(Error::Limit);
    }
    out.len(count)
}

fn cut(input: &mut Reader<'_>) -> Result<Cut> {
    Ok(Cut {
        epoch: input.u64()?,
        generation: input.u64()?,
        position: input.u64()?,
    })
}

fn cut_out(out: &mut Writer, cut: &Cut) -> Result<()> {
    out.u64(cut.epoch)?;
    out.u64(cut.generation)?;
    out.u64(cut.position)
}

/// The label that takes the place of one beyond a limit. It admits nobody, so
/// the value that has it is withheld, and the rest of the message is read.
pub fn beyond_limit() -> Label {
    Label {
        confidentiality: vec![vec![Atom::Redacted {
            digest: content_hash(b"label beyond a limit"),
        }]],
        integrity: vec![],
    }
}

/// Reads a label, whose length precedes it. So the message can be read on after
/// one that has too many bytes or too many of unknown atoms.
fn label(input: &mut Reader<'_>) -> Result<Label> {
    match evidence::decode::<Label>(input) {
        Ok(label) if label.unknown_bytes() > UNKNOWN_LABEL_BYTES => Ok(beyond_limit()),
        Err(Error::Limit) => Ok(beyond_limit()),
        result => result,
    }
}

fn label_out(out: &mut Writer, label: &Label) -> Result<()> {
    if label.unknown_bytes() <= UNKNOWN_LABEL_BYTES {
        match evidence::encode(out, label) {
            Err(Error::Limit) => {}
            result => return result,
        }
    }
    evidence::encode(out, &beyond_limit())
}

fn field(input: &mut Reader<'_>) -> Result<Field> {
    let (wrapped, reason, value) = payload::field_value(input)?;
    let labels = payload::list(input, label)?;
    if reason.is_some() && labels.len() != 1 {
        return Err(Error::Encoding);
    }
    Ok(Field {
        wrapped,
        reason,
        value,
        labels,
        references: ascending(input, payload::MAX_ITEMS, |input| {
            Ok((input.fixed()?, RelationId(input.u32()?)))
        })?
        .into_iter()
        .collect::<PlanTable<_, _>>(),
    })
}

fn field_out(out: &mut Writer, field: &Field) -> Result<()> {
    field_value(out, field)?;
    payload::count(out, field.labels.len())?;
    for label in &field.labels {
        label_out(out, label)?;
    }
    let references: BTreeMap<_, _> = field.references.iter().collect();
    payload::count(out, references.len())?;
    for (id, relation) in references {
        out.bytes(id)?;
        out.u32(relation.0)?;
    }
    Ok(())
}

impl Open {
    /// Checks the hop limit and that the path neither repeats a space nor
    /// returns to the requested one (XSPACE-59).
    fn check_path(&self) -> Result<()> {
        if self.visited_path.len() > MAX_VISITED_SPACES {
            return Err(Error::Limit);
        }
        let mut seen = BTreeSet::from([self.space]);
        if self.visited_path.iter().all(|space| seen.insert(*space)) {
            Ok(())
        } else {
            Err(Error::Encoding)
        }
    }
}

impl QueryArguments {
    /// Names `encoded` by its content hash.
    pub fn new(encoded: Vec<u8>) -> Self {
        Self {
            hash: content_hash(&encoded),
            encoded,
        }
    }

    fn check(&self) -> Result<()> {
        if self.encoded.len() > MAX_ARGUMENT_BYTES {
            Err(Error::Limit)
        } else if content_hash(&self.encoded) != self.hash {
            Err(Error::Digest)
        } else {
            Ok(())
        }
    }
}

impl ForwardedSession {
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        let mut fields = Tagged::read(Reader::payload(input.take(input.remaining().len())?))?;
        let session = Self {
            principal: fields.take(1, fixed)?,
            binding: fields.take(2, |input| {
                Ok(Binding {
                    slot: u16::from_le_bytes(input.fixed()?),
                    anchor: input.fixed()?,
                    render_validity_ms: input.u64()?,
                    public_key: rest(input)?,
                })
            })?,
            binding_proof: fields.take(3, rest)?,
            delegation: fields.maybe(4, rest)?,
            authority: fields.take(5, |input| text(input, MAX_AUTHORITY_BYTES))?,
        };
        fields.finish()?;
        Ok(session)
    }

    fn write(&self, out: &mut Writer) -> Result<()> {
        let mut fields = Fields::default();
        fields.put(1, |out| out.bytes(&self.principal))?;
        fields.put(2, |out| {
            out.bytes(&self.binding.slot.to_le_bytes())?;
            out.bytes(&self.binding.anchor)?;
            out.u64(self.binding.render_validity_ms)?;
            out.bytes(&self.binding.public_key)
        })?;
        fields.put(3, |out| out.bytes(&self.binding_proof))?;
        fields.put_some(4, self.delegation.as_ref(), |out, bytes| out.bytes(bytes))?;
        fields.put(5, |out| text_out(out, &self.authority, MAX_AUTHORITY_BYTES))?;
        fields.finish(out)
    }
}

impl SignedReadProof {
    fn read(input: &mut Reader<'_>) -> Result<Self> {
        let mut fields = Tagged::read(Reader::payload(input.take(input.remaining().len())?))?;
        let proof = Self {
            consumer_server: fields.take(1, fixed)?,
            source_authority: fields.take(2, |input| text(input, MAX_AUTHORITY_BYTES))?,
            source_space: fields.take(3, fixed)?,
            not_before_ms: fields.take(4, number)?,
            expires_ms: fields.take(5, number)?,
            nonce: fields.take(6, fixed)?,
            public_key: fields.take(7, rest)?,
            chain: fields.take(8, |input| {
                payload::list(input, |input| Ok(payload::blob(input)?.to_vec()))
            })?,
            signature: fields.take(9, rest)?,
        };
        fields.finish()?;
        Ok(proof)
    }

    fn write(&self, out: &mut Writer) -> Result<()> {
        let mut fields = Fields::default();
        fields.put(1, |out| out.bytes(&self.consumer_server))?;
        fields.put(2, |out| {
            text_out(out, &self.source_authority, MAX_AUTHORITY_BYTES)
        })?;
        fields.put(3, |out| out.bytes(&self.source_space))?;
        fields.put(4, |out| out.u64(self.not_before_ms))?;
        fields.put(5, |out| out.u64(self.expires_ms))?;
        fields.put(6, |out| out.bytes(&self.nonce))?;
        fields.put(7, |out| out.bytes(&self.public_key))?;
        fields.put(8, |out| {
            payload::count(out, self.chain.len())?;
            self.chain
                .iter()
                .try_for_each(|link| payload::blob_out(out, link))
        })?;
        fields.put(9, |out| out.bytes(&self.signature))?;
        fields.finish(out)
    }
}

impl Message for Request {
    fn kind(&self) -> u8 {
        match self {
            Self::Open(_) => OPEN,
            Self::Watch(_) => WATCH,
            Self::Renew { .. } => RENEW,
            Self::Unwatch { .. } => UNWATCH,
            Self::Plan { .. } => PLAN,
        }
    }

    fn limit(_kind: u8) -> usize {
        MAX_REQUEST_BYTES
    }

    fn write(&self, out: &mut Fields) -> Result<()> {
        match self {
            Self::Open(open) => {
                open.check_path()?;
                out.put(1, |out| out.bytes(&open.space))?;
                out.put(2, |out| out.u64(open.expected_epoch))?;
                out.put(3, |out| {
                    out.len(open.visited_path.len())?;
                    open.visited_path
                        .iter()
                        .try_for_each(|space| out.bytes(space))
                })?;
                match &open.viewer_evidence {
                    ViewerEvidence::ForwardedSession(v) => out.put(4, |out| v.write(out)),
                    ViewerEvidence::SignedReadProof(v) => out.put(5, |out| v.write(out)),
                }
            }
            Self::Watch(watch) => {
                if watch.export_names.is_empty() {
                    return Err(Error::Encoding);
                }
                out.put(1, |out| out.u64(watch.watch_id))?;
                out.put(2, |out| out.bytes(&watch.instance))?;
                out.put(3, |out| {
                    count_out(out, watch.export_names.len(), MAX_WATCHED_EXPORTS)?;
                    watch
                        .export_names
                        .iter()
                        .try_for_each(|name| text_out(out, name, MAX_EXPORT_NAME_BYTES))
                })?;
                out.put_some(4, watch.last_cut.as_ref(), cut_out)?;
                out.put_some(5, watch.arguments.as_ref(), |out, arguments| {
                    arguments.check()?;
                    out.bytes(&arguments.hash)?;
                    out.bytes(&arguments.encoded)
                })?;
                out.put_some(OPEN_LEVELS, watch.open_levels.as_ref(), |out, levels| {
                    out.byte(*levels)
                })
            }
            Self::Renew { seq } => out.put(1, |out| out.u64(*seq)),
            Self::Unwatch { watch_id } => out.put(1, |out| out.u64(*watch_id)),
            Self::Plan { plan_hash } => out.put(1, |out| out.bytes(&plan_hash.0)),
        }
    }

    fn read(kind: u8, fields: &mut Tagged<'_>) -> Result<Self> {
        Ok(match kind {
            OPEN => {
                let forwarded = fields.maybe(4, ForwardedSession::read)?;
                let signed = fields.maybe(5, SignedReadProof::read)?;
                let open = Open {
                    space: fields.take(1, fixed)?,
                    expected_epoch: fields.take(2, number)?,
                    visited_path: fields.take(3, |input| {
                        (0..input.count(MAX_VISITED_SPACES, 32)?)
                            .map(|_| input.fixed())
                            .collect()
                    })?,
                    viewer_evidence: match (forwarded, signed) {
                        (Some(v), None) => ViewerEvidence::ForwardedSession(Box::new(v)),
                        (None, Some(v)) => ViewerEvidence::SignedReadProof(Box::new(v)),
                        _ => return Err(Error::Encoding),
                    },
                };
                open.check_path()?;
                Self::Open(open)
            }
            WATCH => Self::Watch(Watch {
                watch_id: fields.take(1, number)?,
                instance: fields.take(2, fixed)?,
                export_names: fields.take(3, |input| {
                    let names = ascending(input, MAX_WATCHED_EXPORTS, |input| {
                        Ok((export_name(input)?, ()))
                    })?;
                    if names.is_empty() {
                        return Err(Error::Encoding);
                    }
                    Ok(names.into_keys().collect())
                })?,
                last_cut: fields.maybe(4, cut)?,
                arguments: fields.maybe(5, |input| {
                    let arguments = QueryArguments {
                        hash: input.fixed()?,
                        encoded: rest(input)?,
                    };
                    arguments.check()?;
                    Ok(arguments)
                })?,
                open_levels: fields.maybe(OPEN_LEVELS, Reader::byte)?,
            }),
            RENEW => Self::Renew {
                seq: fields.take(1, number)?,
            },
            UNWATCH => Self::Unwatch {
                watch_id: fields.take(1, number)?,
            },
            PLAN => Self::Plan {
                plan_hash: PlanHash(fields.take(1, fixed)?),
            },
            _ => return Err(Error::Encoding),
        })
    }
}

impl Image {
    fn check(&self) -> Result<()> {
        if usize::from(self.height) > MAX_VISITED_SPACES
            || self.fields.len() + self.pending.len() > MAX_WATCHED_EXPORTS
        {
            return Err(Error::Limit);
        }
        if self
            .fields
            .keys()
            .any(|name| self.pending.contains_key(name))
        {
            return Err(Error::Encoding);
        }
        Ok(())
    }

    fn write(&self, out: &mut Fields) -> Result<()> {
        self.check()?;
        out.put(1, |out| out.u64(self.watch_id))?;
        out.put(2, |out| cut_out(out, &self.cut))?;
        out.put(3, |out| out.bytes(&self.provider_plan_hash.0))?;
        out.put(4, |out| {
            out.byte(match self.role {
                ReadRole::Reader => 1,
            })
        })?;
        out.put(5, |out| label_out(out, &self.audience_label))?;
        out.put(6, |out| label_out(out, &self.existence_label))?;
        out.put(7, |out| {
            out.len(self.fields.len())?;
            self.fields.iter().try_for_each(|(name, field)| {
                text_out(out, name, MAX_EXPORT_NAME_BYTES)?;
                field_out(out, field)
            })
        })?;
        out.put(8, |out| {
            out.len(self.pending.len())?;
            self.pending.iter().try_for_each(|(name, reason)| {
                text_out(out, name, MAX_EXPORT_NAME_BYTES)?;
                out.byte(match reason {
                    Pending::Waiting => 0,
                    Pending::Unavailable => 1,
                    Pending::Separate => 2,
                })
            })
        })?;
        out.put(9, |out| {
            payload::count(out, self.sources.len())?;
            self.sources.iter().try_for_each(|(space, source)| {
                out.bytes(space)?;
                out.u64(source.generation)?;
                out.u64(source.position)
            })
        })?;
        out.put(10, |out| out.byte(self.height))
    }

    fn read(fields: &mut Tagged<'_>) -> Result<Self> {
        let image = Self {
            watch_id: fields.take(1, number)?,
            cut: fields.take(2, cut)?,
            provider_plan_hash: PlanHash(fields.take(3, fixed)?),
            role: fields.take(4, |input| match input.byte()? {
                1 => Ok(ReadRole::Reader),
                _ => Err(Error::Encoding),
            })?,
            audience_label: fields.take(5, label)?,
            existence_label: fields.take(6, label)?,
            fields: fields.take(7, |input| {
                ascending(input, MAX_WATCHED_EXPORTS, |input| {
                    Ok((export_name(input)?, field(input)?))
                })
            })?,
            pending: fields.take(8, |input| {
                ascending(input, MAX_WATCHED_EXPORTS, |input| {
                    let name = export_name(input)?;
                    let reason = match input.byte()? {
                        0 => Pending::Waiting,
                        1 => Pending::Unavailable,
                        2 => Pending::Separate,
                        _ => return Err(Error::Encoding),
                    };
                    Ok((name, reason))
                })
            })?,
            sources: fields.take(9, |input| {
                ascending(input, payload::MAX_ITEMS, |input| {
                    Ok((
                        input.fixed()?,
                        SourceCut {
                            generation: input.u64()?,
                            position: input.u64()?,
                        },
                    ))
                })
            })?,
            height: fields.take(10, Reader::byte)?,
        };
        image.check()?;
        Ok(image)
    }
}

fn check_plan(hash: &PlanHash, bytes: &[u8]) -> Result<()> {
    if content_hash(bytes) == hash.0 {
        Ok(())
    } else {
        Err(Error::Digest)
    }
}

impl Message for Reply {
    fn kind(&self) -> u8 {
        match self {
            Self::Image(_) => IMAGE,
            Self::PlanData { .. } => PLAN_DATA,
            Self::Renewed { .. } => RENEWED,
            Self::Refused { .. } => REFUSED,
            Self::Ended { .. } => ENDED,
        }
    }

    fn limit(kind: u8) -> usize {
        match kind {
            PLAN_DATA => crate::MAX_FRAME_BYTES,
            _ => MAX_IMAGE_BYTES,
        }
    }

    fn write(&self, out: &mut Fields) -> Result<()> {
        match self {
            Self::Image(image) => image.write(out),
            Self::PlanData { plan_hash, bytes } => {
                check_plan(plan_hash, bytes)?;
                out.put(1, |out| out.bytes(&plan_hash.0))?;
                out.put(2, |out| out.bytes(bytes))
            }
            Self::Renewed { seq, cut } => {
                out.put(1, |out| out.u64(*seq))?;
                out.put(2, |out| cut_out(out, cut))
            }
            Self::Refused { watch_id } => {
                out.put_some(1, watch_id.as_ref(), |out, watch_id| out.u64(*watch_id))
            }
            Self::Ended { reason } => {
                let (reason, epoch) = match reason {
                    EndReason::Moving => (0, None),
                    EndReason::Parking => (1, None),
                    EndReason::Closing => (2, None),
                    EndReason::EvidenceExpired => (3, None),
                    EndReason::OverBudget => (4, None),
                    EndReason::EpochMismatch { current_epoch } => (5, *current_epoch),
                };
                out.put(1, |out| out.byte(reason))?;
                out.put_some(2, epoch.as_ref(), |out, epoch| out.u64(*epoch))
            }
        }
    }

    fn read(kind: u8, fields: &mut Tagged<'_>) -> Result<Self> {
        Ok(match kind {
            IMAGE => Self::Image(Box::new(Image::read(fields)?)),
            PLAN_DATA => {
                let plan_hash = PlanHash(fields.take(1, fixed)?);
                let bytes = fields.take(2, rest)?;
                check_plan(&plan_hash, &bytes)?;
                Self::PlanData { plan_hash, bytes }
            }
            RENEWED => Self::Renewed {
                seq: fields.take(1, number)?,
                cut: fields.take(2, cut)?,
            },
            REFUSED => Self::Refused {
                watch_id: fields.maybe(1, number)?,
            },
            ENDED => {
                let reason = fields.take(1, Reader::byte)?;
                let current_epoch = fields.maybe(2, number)?;
                Self::Ended {
                    reason: match (reason, current_epoch) {
                        (0, None) => EndReason::Moving,
                        (1, None) => EndReason::Parking,
                        (2, None) => EndReason::Closing,
                        (3, None) => EndReason::EvidenceExpired,
                        (4, None) => EndReason::OverBudget,
                        (5, current_epoch) => EndReason::EpochMismatch { current_epoch },
                        _ => return Err(Error::Encoding),
                    },
                }
            }
            _ => return Err(Error::Encoding),
        })
    }
}
