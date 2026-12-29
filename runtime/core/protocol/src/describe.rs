//! Structural interfaces for clients that hold no executable (READ-4 to READ-8).

pub use crate::resolve::ExportKind;
use crate::{
    Error, Result,
    wire::{Reader, Writer, text},
};
use commonfabric_core_ir::plan::{LineageId, PlanHash, RelationId, WorkCounts};
use std::collections::{BTreeMap, BTreeSet};

pub const DESCRIBE: u8 = 22;
pub const DESCRIBED: u8 = 23;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Describe {
    pub request_id: u32,
    pub space: [u8; 32],
    pub instance: [u8; 32],
}

/// The installation owning a delegated export's identifiers in this space.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExportOrigin {
    pub instance: [u8; 32],
    pub lineage: LineageId,
    pub plan_hash: PlanHash,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Described {
    /// Present even when every inherited declaration is shadowed. A wrapper's
    /// plan hash alone cannot validate this description on a subsequent read.
    pub origins: Option<BTreeMap<String, ExportOrigin>>,
    pub existence: Option<crate::outcome::ObservationLabel>,
    pub seq: u64,
    pub request_id: u32,
    pub lineage: LineageId,
    pub plan_hash: PlanHash,
    /// The server supplies this plan and enforces rules of its own for its
    /// verbs (READ-4). Any pattern can take the lineage of such a plan.
    pub system: bool,
    pub exports: Vec<Export>,
    pub indexes: Vec<DeclaredIndex>,
}

/// The answer to a [`Describe`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Answer {
    Known(Box<Described>),
    /// A description that holds a kind of export or of value that this build
    /// does not know, with the number of the kind.
    Unknown {
        request_id: u32,
        kind: u8,
    },
}

/// An exported query expression and its physical order, without source text
/// or the value of a filter parameter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeclaredIndex {
    pub relation: u32,
    pub index: u32,
    pub query: u32,
    pub expression: String,
    pub keys: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Callable {
    Meets,
    DoesNotMeet,
    AtCommit,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Export {
    pub id: u32,
    pub name: String,
    pub kind: ExportKind,
    pub description: Option<String>,
    pub parameters: Vec<Field>,
    pub rows: Option<Type>,
    pub event: Option<Type>,
    pub result: Option<Type>,
    pub effects: Vec<String>,
    pub requirements: Vec<String>,
    pub work: WorkCounts,
    /// READ-19. Only verbs can require a person's evidence.
    pub needs_person: bool,
    pub callable: Option<Callable>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    pub id: u32,
    pub name: String,
    pub optional: bool,
    pub label: String,
    pub ty: Type,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Type {
    Scalar(String),
    Record(Vec<Field>),
    Union(Vec<Field>),
    Array(Box<Type>),
    Reference(u32),
    /// A local handle or a space-qualified instance satisfying this contract.
    Instance(u32),
    Optional(Box<Type>),
    Opened(Box<Type>),
}

impl Type {
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Scalar(name) if name == "null")
    }

    /// The case `T` of `T | null`, whose values need no case name to identify
    /// them. A case without a value of its own is known only by its name.
    pub fn beside_null(&self) -> Option<&Field> {
        match self {
            Self::Union(cases) => match cases.as_slice() {
                [null, other] | [other, null]
                    if null.ty.is_null()
                        && !matches!(&other.ty, Self::Scalar(name) if name == "null" || name == "unit") =>
                {
                    Some(other)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether `null` is one of the values.
    pub fn admits_null(&self) -> bool {
        match self {
            Self::Union(cases) => cases.iter().any(|case| case.ty.is_null()),
            Self::Optional(inner) => inner.admits_null(),
            _ => self.is_null(),
        }
    }
}

fn envelope(kind: u8, seq: Option<u64>, id: u32, fields: &[Option<&[u8]>]) -> Option<Vec<u8>> {
    if id == 0 || seq == Some(0) {
        return None;
    }
    let mut w = Writer::message(kind);
    if let Some(n) = seq {
        w.u64(n).ok()?;
    }
    w.len(fields.iter().flatten().count() + 1).ok()?;
    for (i, v) in std::iter::once(Some(id.to_le_bytes().as_slice()))
        .chain(fields.iter().copied())
        .enumerate()
    {
        let Some(v) = v else { continue };
        w.byte((i + 1) as u8).ok()?;
        w.len(v.len()).ok()?;
        w.bytes(v).ok()?;
    }
    Some(w.finish_fields())
}

fn request(value: &[u8]) -> Option<u32> {
    let n = u32::from_le_bytes(value.try_into().ok()?);
    (n != 0).then_some(n)
}

impl Describe {
    pub fn encode(&self) -> Option<Vec<u8>> {
        envelope(
            DESCRIBE,
            None,
            self.request_id,
            &[Some(&self.space), Some(&self.instance)],
        )
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (DESCRIBE, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [id, space, instance] = r.fields().ok()?;
        Some(Self {
            request_id: request(id)?,
            space: space.try_into().ok()?,
            instance: instance.try_into().ok()?,
        })
    }
}

fn string(r: &mut Reader) -> Result<String> {
    String::from_utf16(&text(r.text_bytes()?)).map_err(|_| Error::Encoding)
}
fn put(w: &mut Writer, s: &str) -> Result<()> {
    w.text(&s.encode_utf16().collect::<Vec<_>>())
}
fn flag(r: &mut Reader) -> Result<bool> {
    match r.byte()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::Encoding),
    }
}
fn list<T>(r: &mut Reader, mut read: impl FnMut(&mut Reader) -> Result<T>) -> Result<Vec<T>> {
    let mut out = Vec::new();
    for _ in 0..r.count(65536, 1)? {
        out.push(read(r)?);
    }
    Ok(out)
}
fn count(w: &mut Writer, n: usize) -> Result<()> {
    if n > 65536 {
        return Err(Error::Limit);
    }
    w.len(n)
}

fn fields(r: &mut Reader, depth: usize) -> Result<Vec<Field>> {
    let mut seen = BTreeSet::new();
    list(r, |r| {
        let id = r.u32()?;
        if !seen.insert(id) {
            return Err(Error::Encoding);
        }
        Ok(Field {
            id,
            name: string(r)?,
            optional: flag(r)?,
            label: string(r)?,
            ty: Type::read(r, depth)?,
        })
    })
}

fn write_fields(w: &mut Writer, values: &[Field], depth: usize) -> Result<()> {
    count(w, values.len())?;
    let mut seen = BTreeSet::new();
    for f in values {
        if !seen.insert(f.id) {
            return Err(Error::Encoding);
        }
        w.u32(f.id)?;
        put(w, &f.name)?;
        w.byte(f.optional.into())?;
        put(w, &f.label)?;
        f.ty.write(w, depth)?;
    }
    Ok(())
}

impl Type {
    fn read(r: &mut Reader, depth: usize) -> Result<Self> {
        if depth >= 32 {
            return Err(Error::Limit);
        }
        Ok(match r.byte()? {
            0 => Self::Scalar(string(r)?),
            1 => Self::Record(fields(r, depth + 1)?),
            2 => Self::Union(fields(r, depth + 1)?),
            3 => Self::Array(Box::new(Self::read(r, depth + 1)?)),
            4 => Self::Reference(r.u32()?),
            6 => Self::Instance(r.u32()?),
            7 => Self::Opened(Box::new(Self::read(r, depth + 1)?)),
            5 => Self::Optional(Box::new(Self::read(r, depth + 1)?)),
            kind => return Err(Error::UnknownKind(kind)),
        })
    }
    fn write(&self, w: &mut Writer, depth: usize) -> Result<()> {
        if depth >= 32 {
            return Err(Error::Limit);
        }
        match self {
            Self::Scalar(s) => {
                w.byte(0)?;
                put(w, s)
            }
            Self::Record(fs) | Self::Union(fs) => {
                w.byte(if matches!(self, Self::Record(_)) {
                    1
                } else {
                    2
                })?;
                write_fields(w, fs, depth + 1)
            }
            Self::Opened(t) => {
                w.byte(7)?;
                t.write(w, depth + 1)
            }
            Self::Array(t) | Self::Optional(t) => {
                w.byte(if matches!(self, Self::Array(_)) { 3 } else { 5 })?;
                t.write(w, depth + 1)
            }
            Self::Instance(n) => {
                w.byte(6)?;
                w.u32(*n)
            }
            Self::Reference(n) => {
                w.byte(4)?;
                w.u32(*n)
            }
        }
    }
}

impl Export {
    fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(self.id)?;
        put(w, &self.name)?;
        w.byte(self.kind as u8)?;
        w.byte(self.description.is_some().into())?;
        if let Some(d) = &self.description {
            put(w, d)?;
        }
        write_fields(w, &self.parameters, 0)?;
        match (
            self.kind,
            &self.rows,
            &self.event,
            &self.result,
            self.callable,
        ) {
            (ExportKind::Verb, None, Some(event), Some(result), Some(call)) => {
                event.write(w, 0)?;
                result.write(w, 0)?;
                w.byte(call as u8)?;
            }
            (
                ExportKind::View | ExportKind::Query | ExportKind::Output | ExportKind::Title,
                Some(rows),
                None,
                None,
                None,
            ) => rows.write(w, 0)?,
            _ => return Err(Error::Encoding),
        }
        for items in [&self.effects, &self.requirements] {
            count(w, items.len())?;
            for s in items {
                put(w, s)?;
            }
        }
        let work = &self.work;
        w.byte(work.rows_returned.into())?;
        w.byte(work.changes_since_read.into())?;
        count(w, work.relations_scanned.len())?;
        for id in &work.relations_scanned {
            w.u32(id.0)?;
        }
        w.u32(work.reference_hops)?;
        w.u32(work.other_spaces)?;
        w.u32(work.first_result_round_trips)
    }
    fn read(r: &mut Reader) -> Result<Self> {
        let id = r.u32()?;
        let name = string(r)?;
        let kind = match r.byte()? {
            0 => ExportKind::View,
            1 => ExportKind::Query,
            2 => ExportKind::Verb,
            3 => ExportKind::Output,
            4 => ExportKind::Title,
            kind => return Err(Error::UnknownKind(kind)),
        };
        let description = flag(r)?.then(|| string(r)).transpose()?;
        let parameters = fields(r, 0)?;
        let ty = Type::read(r, 0)?;
        let (rows, event, result, callable) = if kind == ExportKind::Verb {
            let result = Type::read(r, 0)?;
            let call = match r.byte()? {
                0 => Callable::Meets,
                1 => Callable::DoesNotMeet,
                2 => Callable::AtCommit,
                kind => return Err(Error::UnknownKind(kind)),
            };
            (None, Some(ty), Some(result), Some(call))
        } else {
            (Some(ty), None, None, None)
        };
        let effects = list(r, string)?;
        let requirements = list(r, string)?;
        let rows_returned = flag(r)?;
        let changes_since_read = flag(r)?;
        let relations = list(r, |r| r.u32().map(RelationId))?;
        if relations.windows(2).any(|p| p[0] >= p[1]) {
            return Err(Error::Encoding);
        }
        Ok(Self {
            id,
            name,
            kind,
            description,
            parameters,
            rows,
            event,
            result,
            needs_person: false,
            callable,
            effects,
            requirements,
            work: WorkCounts {
                rows_returned,
                changes_since_read,
                relations_scanned: relations.into_iter().collect(),
                reference_hops: r.u32()?,
                other_spaces: r.u32()?,
                first_result_round_trips: r.u32()?,
            },
        })
    }
}

impl Described {
    /// Returns the provider when the export's identifiers belong to another instance.
    pub fn origin(&self, name: &str) -> Option<ExportOrigin> {
        self.origins.as_ref()?.get(name).copied()
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = Writer::payload();
        let mut inherited = Writer::payload();
        let mut seen = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut evidence = Vec::new();
        let mut remaining = self.origins.as_ref().map_or(0, BTreeMap::len);
        count(&mut inherited, remaining).ok()?;
        count(&mut w, self.exports.len().checked_sub(remaining)?).ok()?;
        for export in &self.exports {
            let origin = self.origins.as_ref().and_then(|o| o.get(&export.name));
            if !seen.insert((origin.map(|o| o.instance), export.kind as u8, export.id))
                || self.origins.is_some() && !names.insert(&export.name)
                || export.kind != ExportKind::Verb && export.needs_person
            {
                return None;
            }
            // Keep origin-dependent identifiers out of the local list so a
            // reader that skips extensions can only address local exports.
            if let Some(origin) = origin {
                remaining = remaining.checked_sub(1)?;
                inherited.bytes(&origin.instance).ok()?;
                inherited.bytes(&origin.lineage.0).ok()?;
                inherited.bytes(&origin.plan_hash.0).ok()?;
                inherited.byte(export.needs_person.into()).ok()?;
                export.write(&mut inherited).ok()?;
                continue;
            }
            if export.kind == ExportKind::Verb {
                evidence.push(u8::from(export.needs_person));
            }
            export.write(&mut w).ok()?;
        }
        if remaining != 0 || self.exports.len() > 65536 {
            return None;
        }
        let inherited = self.origins.as_ref().map(|_| inherited.finish());
        let body = w.finish();
        let indexes = if self.indexes.is_empty() {
            None
        } else {
            let mut w = Writer::payload();
            count(&mut w, self.indexes.len()).ok()?;
            for read in &self.indexes {
                w.u32(read.relation).ok()?;
                w.u32(read.index).ok()?;
                w.u32(read.query).ok()?;
                put(&mut w, &read.expression).ok()?;
                count(&mut w, read.keys.len()).ok()?;
                for key in &read.keys {
                    put(&mut w, key).ok()?;
                }
            }
            Some(w.finish())
        };
        let encoded = self
            .existence
            .as_ref()
            .map(crate::outcome::encode_label)
            .transpose()
            .ok()?;
        envelope(
            DESCRIBED,
            Some(self.seq),
            self.request_id,
            &[
                Some(&self.lineage.0),
                Some(&self.plan_hash.0),
                Some(&body),
                encoded.as_deref(),
                (!evidence.is_empty()).then_some(&evidence),
                indexes.as_deref(),
                inherited.as_deref(),
                self.system.then_some(&[]),
            ],
        )
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        match Answer::decode(bytes)? {
            Answer::Known(described) => Some(*described),
            Answer::Unknown { .. } => None,
        }
    }
}

impl Answer {
    pub fn request_id(&self) -> u32 {
        match self {
            Self::Known(described) => described.request_id,
            Self::Unknown { request_id, .. } => *request_id,
        }
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (DESCRIBED, mut r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let seq = r.u64().ok()?;
        if seq == 0 {
            return None;
        }
        let [
            Some(id),
            Some(lineage),
            Some(hash),
            Some(body),
            entry,
            evidence,
            indexes,
            inherited,
            system,
        ] = r.optional_fields().ok()?
        else {
            return None;
        };
        if system.is_some_and(|content| !content.is_empty()) {
            return None;
        }
        let request_id = request(id)?;
        let exports = Exports::read(body, evidence, inherited);
        if let Err(Error::UnknownKind(kind)) = exports {
            return Some(Self::Unknown { request_id, kind });
        }
        let Exports { exports, origins } = exports.ok()?;
        let existence = match entry {
            Some(bytes) => Some(crate::outcome::decode_label(bytes)?),
            None => None,
        };
        let indexes = if let Some(bytes) = indexes {
            let mut r = Reader::payload(bytes);
            let reads = list(&mut r, |r| {
                Ok(DeclaredIndex {
                    relation: r.u32()?,
                    index: r.u32()?,
                    query: r.u32()?,
                    expression: string(r)?,
                    keys: list(r, string)?,
                })
            })
            .ok()?;
            r.finish().ok()?;
            reads
        } else {
            vec![]
        };
        Some(Self::Known(Box::new(Described {
            origins,
            seq,
            existence,
            request_id,
            lineage: LineageId(lineage.try_into().ok()?),
            plan_hash: PlanHash(hash.try_into().ok()?),
            system: system.is_some(),
            exports,
            indexes,
        })))
    }
}

/// The exports in a description, with the provider of each inherited one.
struct Exports {
    exports: Vec<Export>,
    origins: Option<BTreeMap<String, ExportOrigin>>,
}

impl Exports {
    fn read(body: &[u8], evidence: Option<&[u8]>, inherited: Option<&[u8]>) -> Result<Self> {
        let mut r = Reader::payload(body);
        let mut seen = BTreeSet::new();
        let mut evidence = evidence.map(Reader::payload);
        let mut exports = list(&mut r, |r| {
            let mut e = Export::read(r)?;
            if e.kind == ExportKind::Verb
                && let Some(flags) = &mut evidence
            {
                e.needs_person = flag(flags)?;
            }
            if !seen.insert((e.kind as u8, e.id)) {
                return Err(Error::Encoding);
            }
            Ok(e)
        })?;
        r.finish()?;
        evidence.map(Reader::finish).transpose()?;
        let origins = if let Some(bytes) = inherited {
            let mut r = Reader::payload(bytes);
            let mut origins = BTreeMap::new();
            let mut identities = BTreeSet::new();
            let local = exports
                .iter()
                .map(|e| e.name.clone())
                .collect::<BTreeSet<_>>();
            let count = r.count(65536, 1)?;
            if local.len() != exports.len() || exports.len() + count > 65536 {
                return Err(Error::Encoding);
            }
            for _ in 0..count {
                let origin = ExportOrigin {
                    instance: r.take(32)?.try_into().map_err(|_| Error::Encoding)?,
                    lineage: LineageId(r.take(32)?.try_into().map_err(|_| Error::Encoding)?),
                    plan_hash: PlanHash(r.take(32)?.try_into().map_err(|_| Error::Encoding)?),
                };
                let needs_person = flag(&mut r)?;
                let mut e = Export::read(&mut r)?;
                if needs_person && e.kind != ExportKind::Verb
                    || local.contains(&e.name)
                    || origins.insert(e.name.clone(), origin).is_some()
                    || !identities.insert((origin.instance, e.kind as u8, e.id))
                {
                    return Err(Error::Encoding);
                }
                e.needs_person = needs_person;
                exports.push(e);
            }
            r.finish()?;
            Some(origins)
        } else {
            None
        };
        Ok(Self { exports, origins })
    }
}

/// Splits the binding block from any trailing browser policies.
fn row_bindings(
    identifiers: &[u8],
    total: usize,
    first: Option<u32>,
) -> Result<(&[u8], Option<&[u8]>)> {
    use crate::payload::{MAX_ITEMS, MIXED_FRAME, ROW_BINDING_BYTES};

    // A flat subscription ID can itself be u32::MAX.
    let flat_size = total.checked_mul(ROW_BINDING_BYTES) == Some(identifiers.len());
    if identifiers.starts_with(&MIXED_FRAME) && !(flat_size && first == Some(u32::MAX)) {
        let mut read = Reader::payload(identifiers);
        read.u32()?;
        let count = read.count(MAX_ITEMS, ROW_BINDING_BYTES)?;
        if count == 0 || count > total {
            return Err(Error::Encoding);
        }
        Ok((read.take(count * ROW_BINDING_BYTES)?, Some(read.rest())))
    } else if flat_size {
        Ok((identifiers, None))
    } else {
        Err(Error::Encoding)
    }
}

/// A seal replaces both the exported delta and its binding on the wire.
#[cfg(not(target_arch = "wasm32"))]
pub fn remove_sealed_rows(
    frame: &mut crate::protocol::FrameMessage,
    sealed: &BTreeSet<u32>,
) -> Result<()> {
    use crate::payload::{MIXED_FRAME, ROW_BINDING_BYTES, RowBinding, count};

    let total = frame.deltas.len();
    let (bindings, policies) = row_bindings(
        &frame.dictionaries.identifiers,
        total,
        frame.deltas.first().map(|d| d.sub_id),
    )?;
    let rows = bindings.len() / ROW_BINDING_BYTES;
    let remaining = rows.checked_sub(sealed.len()).ok_or(Error::Encoding)?;
    let mut table = Writer::payload();
    if policies.is_some() && remaining != 0 {
        table.bytes(&MIXED_FRAME)?;
        count(&mut table, remaining)?;
    }
    let mut kept = 0;
    for (delta, record) in frame.deltas[total - rows..]
        .iter()
        .zip(bindings.as_chunks::<ROW_BINDING_BYTES>().0)
    {
        let (sub, _) = RowBinding::read(&mut Reader::payload(record))?;
        if sub != delta.sub_id {
            return Err(Error::Encoding);
        }
        if !sealed.contains(&sub) {
            table.bytes(record)?;
            kept += 1;
        }
    }
    if kept != remaining {
        return Err(Error::Encoding);
    }
    if let Some(policies) = policies {
        table.bytes(policies)?;
    }
    frame.dictionaries.identifiers = table.finish();
    frame.deltas.retain(|d| !sealed.contains(&d.sub_id));
    Ok(())
}

/// Resolves a row binding in delivery order. A mixed frame places its
/// exported deltas last and its counted binding block before browser policies.
pub fn row_binding(
    identifiers: &[u8],
    subscriptions: impl ExactSizeIterator<Item = u32>,
    sub_id: u32,
) -> Result<Option<crate::payload::RowBinding>> {
    use crate::payload::{ROW_BINDING_BYTES, RowBinding};

    if identifiers.is_empty() {
        return Ok(None);
    }
    let total = subscriptions.len();
    let mut subscriptions = subscriptions.peekable();
    let (bindings, _) = row_bindings(identifiers, total, subscriptions.peek().copied())?;
    let skip = total - bindings.len() / ROW_BINDING_BYTES;
    let mut read = Reader::payload(bindings);
    let mut selected = None;
    for sub in subscriptions.skip(skip) {
        let (id, binding) = RowBinding::read(&mut read)?;
        if id != sub {
            return Err(Error::Encoding);
        }
        if id == sub_id {
            selected = Some(binding);
        }
    }
    read.finish()?;
    selected.ok_or(Error::Encoding).map(Some)
}

/// Verifies the producer's identity and schema before replacing the browser
/// metadata with the row client's smaller interface binding.
pub fn matches_first(
    metadata: &[u8],
    space: &[u8; 32],
    instance: &[u8; 32],
    hash: PlanHash,
    view: u32,
) -> bool {
    let mut r = Reader::payload(metadata);
    blob(&mut r).is_ok()
        && r.text_bytes().is_ok()
        && blob(&mut r).ok() == Some(space.as_slice())
        && blob(&mut r).ok() == Some(instance.as_slice())
        && r.fixed().ok() == Some(hash.0)
        && r.u32().ok() == Some(view)
}

/// Extracts a checked view from a browser delivery. Selection and field labels
/// are renumbered in encounter order, so an omitted field cannot leave a class
/// or a gap in the dictionary. Prediction rows and template slots stay local.
pub fn project_rows(
    bytes: &[u8],
    delta: bool,
    view: u32,
    fields: &BTreeSet<u32>,
    limit: u32,
) -> Option<(Vec<u8>, bool)> {
    project(bytes, delta, view, fields, limit).ok()
}

fn blob<'a>(r: &mut Reader<'a>) -> Result<&'a [u8]> {
    let len = r.u32()? as usize;
    r.take(len)
}

fn skip_value(r: &mut Reader, depth: u8) -> Result<()> {
    if depth >= 32 {
        return Err(Error::Limit);
    }
    match r.byte()? {
        0 => {}
        1 => {
            flag(r)?;
        }
        2 | 3 => {
            r.take(8)?;
        }
        4 => {
            r.text_bytes()?;
        }
        5 | 13 => {
            blob(r)?;
        }
        14 => {
            r.take(72)?;
            blob(r)?;
        }
        6 => {
            r.take(32)?;
        }
        7 => {
            r.u32()?;
        }
        8 => {
            r.take(12)?;
        }
        9 => {
            for _ in 0..r.count(65536, 5)? {
                r.u32()?;
                skip_value(r, depth + 1)?;
            }
        }
        10 => {
            for _ in 0..r.count(65536, 1)? {
                if flag(r)? {
                    skip_value(r, depth + 1)?;
                }
            }
        }
        11 => {
            r.u32()?;
            if flag(r)? {
                skip_value(r, depth + 1)?;
            }
        }
        12 => {
            let n = r.count(65536, 4)?;
            r.take(n * 4)?;
        }
        _ => return Err(Error::Encoding),
    }
    Ok(())
}

/// Skips what a field of a view has: a value, or the reason that it has none.
fn skip_field_value(r: &mut Reader) -> Result<()> {
    match r.byte()? {
        0 | 1 => {
            if flag(r)? {
                skip_value(r, 0)?;
            }
        }
        2 => {
            r.byte()?;
        }
        _ => return Err(Error::Encoding),
    }
    Ok(())
}

fn skip_row(r: &mut Reader) -> Result<()> {
    r.take(48)?;
    for _ in 0..2 {
        if flag(r)? {
            r.take(8)?;
        }
    }
    for _ in 0..r.count(65536, 9)? {
        r.take(8)?;
        if flag(r)? {
            skip_value(r, 0)?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Classes<'a> {
    input: Vec<&'a [u8]>,
    output: std::collections::BTreeMap<usize, u32>,
}

impl<'a> Classes<'a> {
    fn copy(&mut self, r: &mut Reader<'a>, w: &mut Writer, keep: bool) -> Result<()> {
        let id = r.u32()? as usize;
        if id == self.input.len() {
            self.input.push(blob(r)?);
        }
        let value = self.input.get(id).ok_or(Error::Encoding)?;
        if keep {
            let next = self.output.len() as u32;
            let new = *self.output.entry(id).or_insert(next);
            w.u32(new)?;
            if new == next {
                w.len(value.len())?;
                w.bytes(value)?;
            }
        }
        Ok(())
    }
}

fn project(
    bytes: &[u8],
    delta: bool,
    view: u32,
    fields: &BTreeSet<u32>,
    limit: u32,
) -> Result<(Vec<u8>, bool)> {
    let mut r = Reader::payload(bytes);
    let mut edits = Writer::payload();
    let mut n = 0;
    let mut more = false;
    let mut classes = Classes::default();
    let mut excluded = BTreeSet::new();
    if !bytes.is_empty() {
        let items = r.count(65536, 1)?;
        if delta {
            if items == 0 || r.byte()? != 3 {
                return Ok((vec![], false));
            }
        } else {
            for _ in 0..items {
                skip_row(&mut r)?;
            }
        }
        for _ in 0..r.count(65536, 12)? {
            let slot = (r.u32()?, r.u32()?);
            let selected = slot == (view, 0);
            for _ in 0..r.count(65536, 1)? {
                let tag = r.byte()?;
                if tag == 3 {
                    if selected {
                        edits.byte(tag)?;
                        n += 1;
                    }
                    classes.copy(&mut r, &mut edits, selected)?;
                    continue;
                }
                let id = r.fixed::<32>()?;
                if tag <= 1 {
                    let at = if tag == 1 { Some(r.u32()?) } else { None };
                    if selected {
                        if !delta && at.is_some_and(|i| i >= limit) {
                            more = true;
                            excluded.insert(id);
                            continue;
                        }
                        edits.byte(tag)?;
                        edits.bytes(&id)?;
                        if let Some(i) = at {
                            edits.u32(i)?;
                        }
                        n += 1;
                    }
                    continue;
                }
                if tag == 4 {
                    r.u32()?;
                } else if tag != 2 {
                    return Err(Error::Encoding);
                }
                let keep = selected && tag == 2 && !excluded.contains(&id);
                let mut update = Writer::payload();
                let row_label = flag(&mut r)?;
                if row_label {
                    classes.copy(&mut r, &mut update, keep)?;
                }
                let mut columns = Writer::payload();
                let mut size = 0;
                for _ in 0..r.count(65536, 5)? {
                    let fid = r.u32()?;
                    let send = keep && fields.contains(&fid);
                    let present = flag(&mut r)?;
                    if send {
                        size += 1;
                        columns.u32(fid)?;
                        columns.byte(present.into())?;
                    }
                    if present {
                        let start = r.remaining();
                        skip_field_value(&mut r)?;
                        let labels = r.count(65536, 4)?;
                        if send {
                            columns.bytes(&start[..start.len() - r.remaining().len()])?;
                        }
                        for _ in 0..labels {
                            classes.copy(&mut r, &mut columns, send)?;
                        }
                        let refs = r.count(65536, 36)?;
                        let data = r.take(refs * 36)?;
                        if send {
                            columns.len(refs)?;
                            columns.bytes(data)?;
                        }
                    }
                }
                if keep && (size != 0 || row_label) {
                    edits.byte(2)?;
                    edits.bytes(&id)?;
                    edits.byte(row_label.into())?;
                    edits.bytes(&update.finish())?;
                    edits.len(size)?;
                    edits.bytes(&columns.finish())?;
                    n += 1;
                }
            }
        }
    }
    if !delta {
        r.finish()?;
    }
    if delta && n == 0 {
        return Ok((vec![], false));
    }
    let mut w = Writer::payload();
    w.u32(delta.into())?;
    if delta {
        w.byte(3)?;
    }
    w.u32(1)?;
    w.u32(view)?;
    w.u32(0)?;
    count(&mut w, n)?;
    w.bytes(&edits.finish())?;
    Ok((w.finish(), more))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    #[test]
    fn null_is_found_beside_a_value_and_behind_absence() {
        let case = |id: u32, name: &str, ty: &str| Field {
            id,
            name: name.into(),
            optional: false,
            label: String::new(),
            ty: Type::Scalar(ty.into()),
        };
        let nullable = Type::Union(vec![case(0, "0", "null"), case(1, "1", "string")]);
        assert_eq!(nullable.beside_null().map(|case| case.id), Some(1));
        let optional = Type::Optional(Box::new(Type::Optional(Box::new(nullable))));
        assert!(optional.admits_null());
        let text = Type::Scalar("string".into());
        assert!(!Type::Optional(Box::new(text)).admits_null());

        // The name of the second case is its only value.
        let named = Type::Union(vec![case(0, "0", "null"), case(1, "open", "unit")]);
        assert!(named.admits_null());
        assert_eq!(named.beside_null(), None);
    }

    #[test]
    fn a_projected_view_keeps_the_reason_of_a_field_without_a_value() {
        use crate::payload::{Edit, Field, decode_projection_as, evidence};
        use commonfabric_core_ir::plan::UnavailableReason;

        const VIEW: u32 = 7;
        let label = commonfabric_core_kernel::Label::default();
        let mut w = Writer::payload();
        // No stored rows, and one window with one row of two fields.
        for n in [0, 1, VIEW, 0, 1] {
            w.u32(n).unwrap();
        }
        w.byte(2).unwrap();
        w.bytes(&[9; 32]).unwrap();
        w.byte(0).unwrap();
        w.u32(2).unwrap();
        let columns = [[2, 1].as_slice(), [0, 1, 1, 1].as_slice()];
        for (field, content) in (0..).zip(columns) {
            w.u32(field).unwrap();
            w.byte(1).unwrap();
            w.bytes(content).unwrap();
            w.u32(1).unwrap();
            w.u32(0).unwrap();
            if field == 0 {
                evidence::encode(&mut w, &label).unwrap();
            }
            w.u32(0).unwrap();
        }
        let (rows, more) = project_rows(&w.finish(), false, VIEW, &[0, 1].into(), 1).unwrap();
        assert!(!more);
        let changes = decode_projection_as::<Field>(&rows, false).unwrap();
        let [Edit::Update { fields, .. }] = changes.values().next().unwrap().as_slice() else {
            panic!("Expected one row")
        };
        let reasons: Vec<_> = fields.values().flatten().map(|f| f.reason).collect();
        assert_eq!(reasons, [Some(UnavailableReason::Syncing), None]);
        // The server and the client also read which rows the view names.
        let named = crate::resolve::released_rows(&rows, false).unwrap();
        assert_eq!(named, [[9; 32]]);
    }

    #[test]
    fn instance_contract_round_trip() {
        let ty = Type::Array(Box::new(Type::Optional(Box::new(Type::Instance(83)))));
        let mut writer = Writer::payload();
        ty.write(&mut writer, 0).unwrap();
        let bytes = writer.finish();
        let mut reader = Reader::payload(&bytes);
        assert_eq!(Type::read(&mut reader, 0).unwrap(), ty);
        reader.finish().unwrap();
    }

    #[test]
    fn instance_spread_keeps_origin_and_person_evidence_together() {
        let local = Export {
            name: "local".into(),
            id: 1,
            kind: ExportKind::Output,
            description: None,
            parameters: Vec::new(),
            rows: Some(Type::Record(Vec::new())),
            event: None,
            result: None,
            effects: Vec::new(),
            requirements: Vec::new(),
            work: WorkCounts {
                rows_returned: true,
                changes_since_read: false,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 1,
            },
            needs_person: false,
            callable: None,
        };
        let origin = ExportOrigin {
            instance: [2; 32],
            lineage: LineageId([3; 32]),
            plan_hash: PlanHash([4; 32]),
        };
        let verb = Export {
            name: "apply".into(),
            kind: ExportKind::Verb,
            rows: None,
            event: local.rows.clone(),
            result: local.rows.clone(),
            callable: Some(Callable::Meets),
            needs_person: true,
            ..local.clone()
        };
        let mut description = Described {
            origins: Some([("apply".into(), origin), ("title".into(), origin)].into()),
            existence: None,
            seq: 1,
            request_id: 3,
            lineage: LineageId([5; 32]),
            plan_hash: PlanHash([6; 32]),
            system: true,
            exports: vec![
                verb,
                local.clone(),
                Export {
                    name: "title".into(),
                    ..local
                },
            ],
            indexes: Vec::new(),
        };
        let bytes = description.encode().unwrap();
        // The wire puts local declarations first so older readers can consume them.
        description.exports.swap(0, 1);
        assert_eq!(Described::decode(&bytes), Some(description));
        let mut collision = bytes;
        let encoded = |name| {
            let mut writer = Writer::payload();
            put(&mut writer, name).unwrap();
            writer.finish()
        };
        let title = encoded("title");
        let start = collision
            .windows(title.len())
            .position(|s| s == title)
            .unwrap();
        collision[start..start + title.len()].copy_from_slice(&encoded("local"));
        assert!(Described::decode(&collision).is_none());
    }

    #[test]
    fn shared_interfaces() {
        let file: Value =
            serde_json::from_str(include_str!("../../abi/vectors/messages.json")).unwrap();
        for group in ["accepted", "skipped", "refused"] {
            for v in file["reads"][group].as_array().unwrap() {
                let bytes = v["hex"]
                    .as_str()
                    .unwrap()
                    .as_bytes()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
                    .collect::<Vec<_>>();
                if bytes[5] == 0 {
                    continue;
                }
                let encoded = match bytes[5] {
                    DESCRIBE => Describe::decode(&bytes).map(|m| {
                        assert_eq!(
                            m,
                            Describe {
                                request_id: 9,
                                space: [0x11; 32],
                                instance: [0x22; 32]
                            }
                        );
                        m.encode().unwrap()
                    }),
                    DESCRIBED => Described::decode(&bytes).map(|m| {
                        assert_eq!(
                            (m.seq, m.request_id, m.lineage.0, m.plan_hash.0),
                            (3, 9, [0x33; 32], [0x44; 32])
                        );
                        assert_eq!(m.exports.len(), 2);
                        assert_eq!(m.exports[0].rows, m.exports[1].event);
                        assert_eq!(m.exports[1].callable, Some(Callable::Meets));
                        assert_eq!(m.exports[1].description.as_deref(), Some("Create"));
                        m.encode().unwrap()
                    }),
                    _ => panic!(),
                };
                if group == "refused" {
                    assert!(encoded.is_none(), "{v}");
                } else {
                    assert_eq!(
                        encoded
                            .unwrap()
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<String>(),
                        v.get("canonical").unwrap_or(&v["hex"]).as_str().unwrap()
                    );
                }
            }
        }
    }
}
